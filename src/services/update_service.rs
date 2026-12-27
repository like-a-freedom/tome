//! Application service for updating installed skills.
//!
//! The service owns update orchestration while command modules remain responsible
//! for argument handling and presentation.

use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::core::{
    manifest::{Manifest, SkillEntry},
    repo_detect, spec,
};
use crate::fs;

/// Progress phases emitted while an update source is processed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressPhase {
    Downloading,
    Cloning,
    Checkout,
    Inspecting,
    Checking,
    Copying,
    Saving,
}

/// Aggregate outcome emitted when an update source finishes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RepoOutcome {
    pub updated: usize,
    pub current: usize,
    pub failed: usize,
    pub removed: usize,
}

impl RepoOutcome {
    pub fn new(updated: usize, current: usize, failed: usize, removed: usize) -> Self {
        Self {
            updated,
            current,
            failed,
            removed,
        }
    }
}

/// Reports update progress without coupling the service to a presentation implementation.
pub trait UpdateReporter {
    fn start(&mut self, total_skills: usize, total_sources: usize);
    fn repo_started(
        &mut self,
        source_idx: usize,
        source_count: usize,
        label: &str,
        skill_count: usize,
    );
    fn phase(&mut self, phase: ProgressPhase);
    fn skill_checked(&mut self);
    fn clone_progress(&mut self, percent: u8);
    fn checkout_progress(&mut self, percent: u8);
    fn sync_found(&mut self, count: usize);
    fn repo_finished(&mut self, label: &str, outcome: RepoOutcome);
}

/// Source kind used for verbose update output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateSource {
    Git,
    File,
}

/// Metadata for an updated or skipped skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub name: String,
    pub source: UpdateSource,
    pub old_commit: String,
    pub new_commit: String,
    pub version: String,
}

/// Failure details for verbose output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFailure {
    pub name: String,
    pub reason: String,
}

/// Result of one update run.
#[derive(Debug, Default)]
pub struct UpdateResult {
    pub updated: Vec<UpdateInfo>,
    pub skipped: Vec<UpdateInfo>,
    pub failures: Vec<UpdateFailure>,
    pub removed: Vec<String>,
    pub stale: Vec<String>,
}

impl UpdateResult {
    /// Return whether no skill was processed.
    pub fn is_empty(&self) -> bool {
        self.total() == 0
    }

    /// Return the number of processed skills.
    pub fn total(&self) -> usize {
        self.updated.len() + self.skipped.len() + self.failures.len() + self.removed.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FileUpdateResult {
    Updated(UpdateInfo),
    Skipped(UpdateInfo),
    Failed(String),
}

#[derive(Debug, Clone, Copy)]
struct SourcePosition {
    index: usize,
    total: usize,
}

/// Git source identity shared by all skills in one update group.
struct GitGroupContext<'a> {
    repo_path: &'a Path,
    remote: &'a str,
    commit: &'a str,
    branch: &'a str,
}

/// A single git source group to process during an update run.
struct GitGroupRequest<'a> {
    remote: &'a str,
    skill_names: &'a [String],
    sparse: bool,
    sync_new: bool,
    live: bool,
    position: SourcePosition,
}

#[derive(Clone, Copy)]
enum UpdateScope<'a> {
    All,
    Target(&'a str),
    Selected(&'a [String]),
}

/// Application service for updating skills from their recorded sources.
pub struct UpdateService {
    config: crate::services::ServiceConfig,
}

impl UpdateService {
    /// Create a service with an explicit manifest path.
    pub fn with_manifest_path(skills_dir: PathBuf, manifest_path: PathBuf) -> Self {
        Self {
            config: crate::services::ServiceConfig::new(skills_dir, manifest_path),
        }
    }

    /// Update all skills or the skills matching `specific_name`.
    ///
    /// Git skills sharing one remote are cloned once. File URL skills are
    /// downloaded individually. The manifest is saved once after all sources
    /// have been processed, so an update cannot persist a partially mutated
    /// entry between skills in the same run.
    pub fn run(
        &self,
        specific_name: Option<&str>,
        sparse: bool,
        live: bool,
        reporter: &mut impl UpdateReporter,
    ) -> Result<UpdateResult> {
        self.run_scope(
            specific_name.map_or(UpdateScope::All, UpdateScope::Target),
            sparse,
            live,
            reporter,
        )
    }

    fn run_scope(
        &self,
        scope: UpdateScope<'_>,
        sparse: bool,
        live: bool,
        reporter: &mut impl UpdateReporter,
    ) -> Result<UpdateResult> {
        let manifest_path = &self.config.manifest_path;
        let mut manifest = Manifest::load(manifest_path)?;
        let mut names = match scope {
            UpdateScope::All => self.selected_names(&manifest, None)?,
            UpdateScope::Target(name) => self.selected_names(&manifest, Some(name))?,
            UpdateScope::Selected(names) => {
                for name in names {
                    if !manifest.is_tracked(name) {
                        anyhow::bail!("Skill '{}' not found in manifest.", name);
                    }
                }
                names.to_vec()
            }
        };
        names.sort();
        names.dedup();
        let mut result = UpdateResult {
            stale: manifest.find_stale(&self.config.skills_dir),
            ..UpdateResult::default()
        };

        if names.is_empty() {
            return Ok(result);
        }

        let mut transaction = fs::SkillTransaction::new(&self.config.skills_dir)?;
        let total_skills = names.len();
        let (file_names, git_names): (Vec<String>, Vec<String>) =
            names.into_iter().partition(|name| {
                manifest
                    .get_skill(name)
                    .is_some_and(|entry| entry.is_file_url())
            });

        let mut groups: HashMap<String, Vec<String>> = HashMap::new();
        for name in git_names {
            if let Some(entry) = manifest.get_skill(&name) {
                groups.entry(entry.remote.clone()).or_default().push(name);
            }
        }

        let mut group_list: Vec<(String, Vec<String>)> = groups.into_iter().collect();
        group_list.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
        let source_count = file_names.len() + group_list.len();
        reporter.start(total_skills, source_count);

        for (index, name) in file_names.iter().enumerate() {
            match self.update_file_skill(
                &mut manifest,
                &mut transaction,
                name,
                SourcePosition {
                    index: index + 1,
                    total: source_count,
                },
                reporter,
            ) {
                FileUpdateResult::Updated(info) => result.updated.push(info),
                FileUpdateResult::Skipped(info) => result.skipped.push(info),
                FileUpdateResult::Failed(reason) => {
                    result.failures.push(UpdateFailure {
                        name: name.clone(),
                        reason,
                    });
                }
            }
        }

        for (index, (remote, skill_names)) in group_list.iter().enumerate() {
            // Auto-adopting newly appearing skills is disabled for groups where
            // the user installed only an explicitly selected subset: the skills
            // missing from the manifest were declined, not "newly appeared".
            // `tome add` clears the flag once a repository is fully tracked.
            let group_sync_new = matches!(scope, UpdateScope::All)
                && skill_names.iter().all(|name| {
                    !manifest
                        .get_skill(name)
                        .is_some_and(|entry| entry.is_partial())
                });
            let group_result = self.update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote,
                    skill_names,
                    sparse,
                    sync_new: group_sync_new,
                    live,
                    position: SourcePosition {
                        index: file_names.len() + index + 1,
                        total: source_count,
                    },
                },
                reporter,
            )?;
            result.updated.extend(group_result.updated);
            result.skipped.extend(group_result.skipped);
            result.failures.extend(group_result.failures);
            result.removed.extend(group_result.removed);
        }

        result.stale = manifest.find_stale(&self.config.skills_dir);
        reporter.phase(ProgressPhase::Saving);
        transaction.commit_with(|| manifest.save(manifest_path))?;
        Ok(result)
    }

    pub fn run_selected(
        &self,
        names: &[String],
        sparse: bool,
        live: bool,
        reporter: &mut impl UpdateReporter,
    ) -> Result<UpdateResult> {
        self.run_scope(UpdateScope::Selected(names), sparse, live, reporter)
    }

    fn selected_names(
        &self,
        manifest: &Manifest,
        specific_name: Option<&str>,
    ) -> Result<Vec<String>> {
        match specific_name {
            Some(name) => {
                let names = manifest.resolve_names(name);
                if names.is_empty() {
                    anyhow::bail!("Skill '{}' not found in manifest.", name);
                }
                Ok(names)
            }
            None => Ok(manifest.skill_names()),
        }
    }

    fn update_file_skill(
        &self,
        manifest: &mut Manifest,
        transaction: &mut fs::SkillTransaction,
        name: &str,
        position: SourcePosition,
        reporter: &mut impl UpdateReporter,
    ) -> FileUpdateResult {
        let (url, old_commit, version) = match manifest.get_skill(name) {
            Some(entry) => (
                entry.remote.clone(),
                entry.commit.clone(),
                entry.version.clone(),
            ),
            None => return FileUpdateResult::Failed("skill missing from manifest".to_string()),
        };
        reporter.repo_started(position.index, position.total, name, 1);
        reporter.phase(ProgressPhase::Downloading);

        let downloaded = match crate::core::install::download_skill_file(&url) {
            Ok(downloaded) => downloaded,
            Err(error) => {
                reporter.skill_checked();
                reporter.repo_finished(name, RepoOutcome::new(0, 0, 1, 0));
                return FileUpdateResult::Failed(format!("download failed: {error}"));
            }
        };

        let skill_dir = self.config.skills_dir.join(name);
        let existing_path = skill_dir.join("SKILL.md");
        if existing_path.exists()
            && std::fs::read(&existing_path).is_ok_and(|existing| existing == downloaded.content)
        {
            reporter.skill_checked();
            reporter.repo_finished(name, RepoOutcome::new(0, 1, 0, 0));
            return FileUpdateResult::Skipped(UpdateInfo {
                name: name.to_string(),
                source: UpdateSource::File,
                old_commit: old_commit.clone(),
                new_commit: old_commit,
                version,
            });
        }

        let frontmatter = match spec::validate_skill(&downloaded.path) {
            Ok(frontmatter) => frontmatter,
            Err(error) => {
                reporter.skill_checked();
                reporter.repo_finished(name, RepoOutcome::new(0, 0, 1, 0));
                return FileUpdateResult::Failed(format!("invalid SKILL.md: {error}"));
            }
        };

        if frontmatter.name != name {
            reporter.skill_checked();
            reporter.repo_finished(name, RepoOutcome::new(0, 0, 1, 0));
            return FileUpdateResult::Failed(format!(
                "skill name changed from '{name}' to '{}'",
                frontmatter.name
            ));
        }

        reporter.phase(ProgressPhase::Copying);
        if let Err(error) = transaction.replace(&downloaded.path, &skill_dir) {
            reporter.skill_checked();
            reporter.repo_finished(name, RepoOutcome::new(0, 0, 1, 0));
            return FileUpdateResult::Failed(format!("copy failed: {error}"));
        }
        let version = frontmatter.version.unwrap_or_default();
        manifest.update_skill(
            name,
            crate::core::manifest::FILE_URL_COMMIT,
            &version,
            "",
            frontmatter.description,
        );
        reporter.skill_checked();
        reporter.repo_finished(name, RepoOutcome::new(1, 0, 0, 0));

        FileUpdateResult::Updated(UpdateInfo {
            name: name.to_string(),
            source: UpdateSource::File,
            old_commit,
            new_commit: crate::core::manifest::FILE_URL_COMMIT.to_string(),
            version,
        })
    }

    fn update_git_group(
        &self,
        manifest: &mut Manifest,
        transaction: &mut fs::SkillTransaction,
        request: GitGroupRequest<'_>,
        reporter: &mut impl UpdateReporter,
    ) -> Result<UpdateResult> {
        let GitGroupRequest {
            remote,
            skill_names,
            sparse,
            sync_new,
            live,
            position,
        } = request;
        let mut result = UpdateResult::default();
        let label = crate::core::parse_source::repo_label(remote).to_string();
        reporter.repo_started(position.index, position.total, &label, skill_names.len());
        reporter.phase(ProgressPhase::Cloning);
        let temp_dir = fs::create_temp_dir()?;

        let clone_result = if live {
            let mut checkout_started = false;
            crate::core::git::clone_repo_or_sparse_tracked(
                remote,
                temp_dir.path(),
                sparse,
                &mut |phase, percent| match phase {
                    crate::core::git::TransferPhase::Clone => {
                        if checkout_started {
                            reporter.phase(ProgressPhase::Cloning);
                            checkout_started = false;
                        }
                        reporter.clone_progress(percent);
                    }
                    crate::core::git::TransferPhase::Checkout => {
                        if !checkout_started {
                            reporter.phase(ProgressPhase::Checkout);
                            checkout_started = true;
                        }
                        reporter.checkout_progress(percent);
                    }
                },
            )
        } else {
            crate::core::git::clone_repo_or_sparse(
                remote,
                temp_dir.path(),
                sparse,
                crate::core::git::GitOutput::Progress,
            )
        };

        if let Err(error) = clone_result {
            for name in skill_names {
                record_failure(&mut result, name, format!("clone failed: {error}"));
                reporter.skill_checked();
            }
            reporter.repo_finished(&label, RepoOutcome::new(0, 0, skill_names.len(), 0));
            return Ok(result);
        }

        reporter.phase(ProgressPhase::Inspecting);
        let repo_path = temp_dir.path();
        let new_commit = match crate::core::git::get_commit_hash(repo_path) {
            Ok(commit) => commit,
            Err(error) => {
                for name in skill_names {
                    record_failure(&mut result, name, format!("commit lookup failed: {error}"));
                    reporter.skill_checked();
                }
                reporter.repo_finished(&label, RepoOutcome::new(0, 0, skill_names.len(), 0));
                return Ok(result);
            }
        };
        let branch = crate::core::git::get_branch(repo_path)
            .unwrap_or_else(|_| crate::DEFAULT_BRANCH.to_string());

        for name in skill_names {
            reporter.phase(ProgressPhase::Checking);
            let entry = match manifest.get_skill(name) {
                Some(entry) => entry.clone(),
                None => {
                    reporter.skill_checked();
                    continue;
                }
            };
            let source_path = match source_path(repo_path, &entry.path, name) {
                Ok(path) => path,
                Err(error) => {
                    record_failure(&mut result, name, format!("invalid skill path: {error}"));
                    reporter.skill_checked();
                    continue;
                }
            };
            let local_path = self.config.skills_dir.join(name);

            if !fs::skill_path_exists(&source_path.join("SKILL.md"))? {
                if let Err(error) = transaction.remove(&local_path) {
                    record_failure(&mut result, name, format!("remove failed: {error}"));
                    reporter.skill_checked();
                    continue;
                }
                manifest.remove_skill(name);
                result.removed.push(name.clone());
                reporter.skill_checked();
                continue;
            }

            let frontmatter = match spec::validate_skill(&source_path) {
                Ok(frontmatter) => frontmatter,
                Err(error) => {
                    record_failure(&mut result, name, format!("invalid SKILL.md: {error}"));
                    reporter.skill_checked();
                    continue;
                }
            };

            if frontmatter.name != *name {
                record_failure(
                    &mut result,
                    name,
                    format!("skill name changed from '{name}' to '{}'", frontmatter.name),
                );
                reporter.skill_checked();
                continue;
            }

            let local_skill_missing = !local_path.join("SKILL.md").exists();
            if crate::core::commit::matches(&entry.commit, &new_commit) && !local_skill_missing {
                result.skipped.push(UpdateInfo {
                    name: name.clone(),
                    source: UpdateSource::Git,
                    old_commit: entry.commit.clone(),
                    new_commit: new_commit.clone(),
                    version: entry.version.clone(),
                });
                reporter.skill_checked();
                continue;
            }

            reporter.phase(ProgressPhase::Copying);
            if let Err(error) = transaction.replace(&source_path, &local_path) {
                record_failure(&mut result, name, format!("copy failed: {error}"));
                reporter.skill_checked();
                continue;
            }

            let version = frontmatter.version.unwrap_or_default();
            manifest.update_skill(
                name,
                &new_commit,
                &version,
                &branch,
                frontmatter.description,
            );
            result.updated.push(UpdateInfo {
                name: name.clone(),
                source: UpdateSource::Git,
                old_commit: entry.commit,
                new_commit: new_commit.clone(),
                version,
            });
            reporter.skill_checked();
        }

        if sync_new {
            self.sync_new_repo_skills(
                manifest,
                transaction,
                GitGroupContext {
                    repo_path,
                    remote,
                    commit: &new_commit,
                    branch: &branch,
                },
                &mut result,
                reporter,
            );
        }

        reporter.repo_finished(
            &label,
            RepoOutcome::new(
                result.updated.len(),
                result.skipped.len(),
                result.failures.len(),
                result.removed.len(),
            ),
        );
        Ok(result)
    }

    /// Install skills that appeared in a tracked repository since the last
    /// update. Update only reconciles tracked entries, so a repo gaining a new
    /// skill would otherwise stay out of sync until `tome add` runs again.
    ///
    /// New skills are installed with the same remote, commit, and branch as the
    /// rest of the group. A local directory with the same name that is not
    /// tracked is left untouched to avoid overwriting manually-placed skills.
    fn sync_new_repo_skills(
        &self,
        manifest: &mut Manifest,
        transaction: &mut fs::SkillTransaction,
        context: GitGroupContext<'_>,
        result: &mut UpdateResult,
        reporter: &mut impl UpdateReporter,
    ) {
        let Ok(detected) = repo_detect::resolve_skills(context.repo_path) else {
            return;
        };
        let label = crate::core::parse_source::repo_label(context.remote);

        let mut new_skills: Vec<_> = Vec::new();
        for skill in detected {
            if manifest.is_tracked(&skill.name) {
                continue;
            }
            match fs::skill_path_exists(&self.config.skills_dir.join(&skill.name)) {
                Ok(true) => continue,
                Ok(false) => new_skills.push(skill),
                Err(error) => {
                    record_failure(result, &skill.name, format!("inspect failed: {error}"))
                }
            }
        }
        if new_skills.is_empty() {
            return;
        }

        reporter.phase(ProgressPhase::Copying);
        reporter.sync_found(new_skills.len());

        for skill in new_skills {
            let frontmatter = match spec::validate_skill(&skill.path) {
                Ok(frontmatter) => frontmatter,
                Err(error) => {
                    record_failure(result, &skill.name, format!("invalid SKILL.md: {error}"));
                    reporter.skill_checked();
                    continue;
                }
            };

            let dest = self.config.skills_dir.join(&skill.name);
            if let Err(error) = transaction.replace(&skill.path, &dest) {
                record_failure(result, &skill.name, format!("copy failed: {error}"));
                reporter.skill_checked();
                continue;
            }

            let relative_path = skill
                .path
                .strip_prefix(context.repo_path)
                .map_or_default(|path| path.to_string_lossy().into_owned());
            let version: String = frontmatter.version.to_owned().unwrap_or_default();
            let mut entry = SkillEntry::new(
                label,
                &relative_path,
                &frontmatter,
                context.commit,
                context.remote,
            );
            entry.set_branch(context.branch);
            manifest.add_skill(&skill.name, entry);

            result.updated.push(UpdateInfo {
                name: skill.name.clone(),
                source: UpdateSource::Git,
                old_commit: String::new(),
                new_commit: context.commit.to_string(),
                version,
            });
            reporter.skill_checked();
        }
    }
}

fn record_failure(result: &mut UpdateResult, name: &str, reason: String) {
    result.failures.push(UpdateFailure {
        name: name.to_string(),
        reason,
    });
}

fn source_path(clone_dir: &Path, entry_path: &str, skill_name: &str) -> Result<PathBuf> {
    let resolve = || -> Result<PathBuf> {
        if !entry_path.is_empty() {
            return crate::fs::resolve_path_within(clone_dir, entry_path);
        }
        // Legacy entries recorded without a path: on a multi-skill repo
        // sole_skill_dir falls back to the repo root, which would make the
        // skill look deleted upstream. Resolve by name instead.
        if let Some(dir) = repo_detect::skill_dir_named(clone_dir, skill_name)? {
            return Ok(dir);
        }
        repo_detect::sole_skill_dir(clone_dir)
    };
    let candidate = resolve()?;
    if !fs::skill_path_exists(&candidate.join("SKILL.md"))? {
        crate::core::git::materialize_tracked_skill(clone_dir, &candidate)?;
        // Sparse materialization can reveal symlinks, so validate containment
        // again before reading, copying, or treating a missing source as deleted.
        return resolve();
    }
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::git;
    use crate::core::manifest::{Manifest, SkillEntry};

    use crate::testutil;
    use std::fs;
    use tempfile::TempDir;

    fn make_entry(name: &str, commit: &str, remote: &str) -> SkillEntry {
        let frontmatter = testutil::make_fm(name);
        SkillEntry::new(&format!("owner/{name}"), "", &frontmatter, commit, remote)
    }

    fn updated_names(result: &UpdateResult) -> Vec<&str> {
        result
            .updated
            .iter()
            .map(|info| info.name.as_str())
            .collect()
    }

    #[derive(Default)]
    struct RecordingReporter {
        phases: Vec<ProgressPhase>,
        sync_counts: Vec<usize>,
        source_starts: Vec<usize>,
    }

    impl UpdateReporter for RecordingReporter {
        fn start(&mut self, _total_skills: usize, total_sources: usize) {
            self.source_starts.push(total_sources);
        }

        fn repo_started(
            &mut self,
            _source_idx: usize,
            _source_count: usize,
            _label: &str,
            _skill_count: usize,
        ) {
        }

        fn phase(&mut self, phase: ProgressPhase) {
            self.phases.push(phase);
        }

        fn skill_checked(&mut self) {}

        fn clone_progress(&mut self, _percent: u8) {}

        fn checkout_progress(&mut self, _percent: u8) {}

        fn sync_found(&mut self, count: usize) {
            self.sync_counts.push(count);
        }

        fn repo_finished(&mut self, _label: &str, _outcome: RepoOutcome) {}
    }

    #[test]
    fn update_reports_saving_before_persisting() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        let local = skills_dir.join("file-skill");
        fs::create_dir_all(&local).unwrap();
        let content = "---\nname: file-skill\ndescription: unchanged\n---\n";
        fs::write(local.join("SKILL.md"), content).unwrap();
        let source = temp.path().join("source-SKILL.md");
        fs::write(&source, content).unwrap();
        let source_url = format!("file://{}", source.display());
        let manifest_path = skills_dir.join(".skills.json");
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "file-skill",
            SkillEntry::new(
                "source",
                "",
                &testutil::make_fm("file-skill"),
                crate::core::manifest::FILE_URL_COMMIT,
                &source_url,
            ),
        );
        manifest.save(&manifest_path).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir, manifest_path);
        let mut reporter = RecordingReporter::default();
        service.run(None, false, false, &mut reporter).unwrap();

        assert!(reporter.phases.contains(&ProgressPhase::Downloading));
        assert_eq!(reporter.phases.last(), Some(&ProgressPhase::Saving));
    }

    #[test]
    fn update_group_copies_new_repository_content_and_updates_manifest() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let remote = testutil::create_git_repo_with_skill(
            &temp,
            "---\nname: changed\ndescription: new\n---\nnew body\n",
        );
        let clone = TempDir::new().unwrap();
        git::clone_repo_quiet(&remote, clone.path()).unwrap();
        let commit = git::get_commit_hash(clone.path()).unwrap();

        let local = skills_dir.join("changed");
        fs::create_dir_all(&local).unwrap();
        fs::write(
            local.join("SKILL.md"),
            "---\nname: changed\ndescription: old\n---\nold body\n",
        )
        .unwrap();

        let mut manifest = Manifest::new();
        manifest.add_skill("changed", make_entry("changed", "0000000", &remote));

        let service =
            UpdateService::with_manifest_path(skills_dir.clone(), skills_dir.join(".skills.json"));
        let mut transaction = crate::fs::SkillTransaction::new(&skills_dir).unwrap();
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service
            .update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote: &remote,
                    skill_names: &["changed".to_string()],
                    sparse: false,
                    live: false,
                    sync_new: true,
                    position: SourcePosition { index: 1, total: 1 },
                },
                &mut reporter,
            )
            .unwrap();
        transaction.commit().unwrap();

        assert_eq!(updated_names(&result), vec!["changed"]);
        assert_eq!(
            fs::read_to_string(local.join("SKILL.md")).unwrap(),
            "---\nname: changed\ndescription: new\n---\nnew body\n"
        );
        assert_eq!(manifest.get_skill("changed").unwrap().commit, commit);
    }

    #[test]
    fn update_group_restores_missing_local_entries() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let remote = testutil::create_git_repo_with_skill(
            &temp,
            "---\nname: present\ndescription: present\n---\n",
        );
        let mut manifest = Manifest::new();
        manifest.add_skill("present", make_entry("present", "0000000", &remote));

        let service =
            UpdateService::with_manifest_path(skills_dir.clone(), skills_dir.join(".skills.json"));
        let mut transaction = crate::fs::SkillTransaction::new(&skills_dir).unwrap();
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service
            .update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote: &remote,
                    skill_names: &["present".to_string()],
                    sparse: false,
                    live: false,
                    sync_new: true,
                    position: SourcePosition { index: 1, total: 1 },
                },
                &mut reporter,
            )
            .unwrap();
        transaction.commit().unwrap();

        assert_eq!(updated_names(&result), vec!["present"]);
        assert!(manifest.is_tracked("present"));
        assert!(skills_dir.join("present/SKILL.md").exists());
    }

    #[test]
    fn sync_new_reports_copying_phase_and_found_count() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let remote = testutil::create_git_repo_with_skill(
            &temp,
            "---\nname: present\ndescription: new\n---\n",
        );

        let mut manifest = Manifest::new();
        let service =
            UpdateService::with_manifest_path(skills_dir.clone(), skills_dir.join(".skills.json"));
        let mut transaction = crate::fs::SkillTransaction::new(&skills_dir).unwrap();
        let mut reporter = RecordingReporter::default();
        service
            .update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote: &remote,
                    skill_names: &[],
                    sparse: false,
                    live: false,
                    sync_new: true,
                    position: SourcePosition { index: 1, total: 1 },
                },
                &mut reporter,
            )
            .unwrap();
        transaction.commit().unwrap();

        assert!(reporter.phases.contains(&ProgressPhase::Copying));
        assert_eq!(reporter.sync_counts, vec![1]);
        assert!(manifest.is_tracked("present"));
        assert!(skills_dir.join("present/SKILL.md").exists());
    }

    #[test]
    fn sync_records_failure_for_invalid_skill_name_and_continues() {
        let temp = TempDir::new().unwrap();
        let repo_dir = temp.path().join("repo");
        let good_dir = repo_dir.join("skills/good");
        fs::create_dir_all(&good_dir).unwrap();
        fs::write(
            good_dir.join("SKILL.md"),
            "---\nname: good\ndescription: new\n---\n",
        )
        .unwrap();
        let bad_dir = repo_dir.join("skills/bad");
        fs::create_dir_all(&bad_dir).unwrap();
        fs::write(
            bad_dir.join("SKILL.md"),
            "---\nname: bad/name\ndescription: invalid\n---\n",
        )
        .unwrap();
        testutil::init_git_repo(&repo_dir);
        let remote = format!("file://{}", repo_dir.display());

        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let mut manifest = Manifest::new();

        let service =
            UpdateService::with_manifest_path(skills_dir.clone(), skills_dir.join(".skills.json"));
        let mut transaction = crate::fs::SkillTransaction::new(&skills_dir).unwrap();
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service
            .update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote: &remote,
                    skill_names: &[],
                    sparse: false,
                    live: false,
                    sync_new: true,
                    position: SourcePosition { index: 1, total: 1 },
                },
                &mut reporter,
            )
            .unwrap();
        transaction.commit().unwrap();

        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].name, "bad/name");
        assert!(result.failures[0].reason.contains("invalid SKILL.md"));
        assert!(manifest.is_tracked("good"));
        assert!(skills_dir.join("good/SKILL.md").exists());
        assert!(!manifest.is_tracked("bad/name"));
        assert!(!skills_dir.join("bad/name").exists());
    }

    /// Fixture: a git repo with two skills (`chosen`, `extra`) plus a manifest
    /// tracking only `chosen` from that remote.
    fn two_skill_repo_with_tracked_chosen(
        temp: &TempDir,
        skills_dir: &Path,
        partial: bool,
    ) -> (String, Manifest) {
        let repo_dir = testutil::create_multi_skill_repo(temp, &["chosen", "extra"]);
        let remote = format!("file://{}", repo_dir.display());

        let local = skills_dir.join("chosen");
        fs::create_dir_all(&local).unwrap();
        fs::write(
            local.join("SKILL.md"),
            "---\nname: chosen\ndescription: chosen\n---\n",
        )
        .unwrap();

        let mut manifest = Manifest::new();
        let mut entry = make_entry("chosen", "0000000", &remote);
        entry.path = "skills/chosen".into();
        entry.set_partial(partial);
        manifest.add_skill("chosen", entry);
        (remote, manifest)
    }

    #[test]
    fn update_all_does_not_adopt_skills_from_partially_selected_group() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let (_remote, manifest) = two_skill_repo_with_tracked_chosen(&temp, &skills_dir, true);
        let manifest_path = skills_dir.join(".skills.json");
        manifest.save(&manifest_path).unwrap();

        // Give the tracked skill a new version so the update has work to do.
        let repo_dir = temp.path().join("repo");
        fs::write(
            repo_dir.join("skills/chosen/SKILL.md"),
            "---\nname: chosen\ndescription: chosen\nversion: 2.0.0\n---\n",
        )
        .unwrap();
        testutil::init_git_repo(&repo_dir);

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path.clone());
        let mut reporter = RecordingReporter::default();
        service.run(None, false, false, &mut reporter).unwrap();

        let loaded = Manifest::load(&manifest_path).unwrap();
        assert!(
            !loaded.is_tracked("extra"),
            "a partially selected group must not adopt unselected skills"
        );
        assert!(!skills_dir.join("extra").exists());
        assert!(loaded.is_tracked("chosen"));
        assert_eq!(
            loaded.get_skill("chosen").unwrap().version,
            "2.0.0",
            "tracked skills still update inside a partial group"
        );
        assert!(
            loaded.get_skill("chosen").unwrap().is_partial(),
            "updating must preserve the partial flag"
        );
    }

    #[test]
    fn update_all_does_not_readopt_skills_removed_by_user() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let repo_dir = testutil::create_multi_skill_repo(&temp, &["chosen", "extra"]);
        let remote = format!("file://{}", repo_dir.display());
        let mut manifest = Manifest::new();
        for name in ["chosen", "extra"] {
            let local = skills_dir.join(name);
            fs::create_dir_all(&local).unwrap();
            fs::write(
                local.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: {name}\n---\n"),
            )
            .unwrap();
            let mut entry = make_entry(name, "0000000", &remote);
            entry.path = format!("skills/{name}");
            manifest.add_skill(name, entry);
        }
        let manifest_path = skills_dir.join(".skills.json");
        manifest.save(&manifest_path).unwrap();

        // The user removes one skill of a fully tracked repository
        // (tome remove or the list inventory batch delete).
        let remover = crate::services::SkillService::with_manifest_path(
            skills_dir.clone(),
            manifest_path.clone(),
        );
        remover.remove_selected(&["extra".to_string()]).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path.clone());
        let mut reporter = RecordingReporter::default();
        service.run(None, false, false, &mut reporter).unwrap();

        let loaded = Manifest::load(&manifest_path).unwrap();
        assert!(
            !loaded.is_tracked("extra"),
            "a user-removed skill must not be re-adopted by update"
        );
        assert!(!skills_dir.join("extra").exists());
        assert!(loaded.is_tracked("chosen"));
    }

    #[test]
    fn update_all_skips_new_skills_for_mixed_partial_group() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();

        let repo_dir = testutil::create_multi_skill_repo(&temp, &["chosen", "extra", "fresh"]);
        let remote = format!("file://{}", repo_dir.display());

        let mut manifest = Manifest::new();
        for (name, partial) in [("chosen", false), ("extra", true)] {
            let local = skills_dir.join(name);
            fs::create_dir_all(&local).unwrap();
            fs::write(
                local.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: {name}\n---\n"),
            )
            .unwrap();
            let mut entry = make_entry(name, "0000000", &remote);
            entry.path = format!("skills/{name}");
            entry.set_partial(partial);
            manifest.add_skill(name, entry);
        }
        let manifest_path = skills_dir.join(".skills.json");
        manifest.save(&manifest_path).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path.clone());
        let mut reporter = RecordingReporter::default();
        service.run(None, false, false, &mut reporter).unwrap();

        let loaded = Manifest::load(&manifest_path).unwrap();
        assert!(
            !loaded.is_tracked("fresh"),
            "one partial entry disables adoption for the whole source group"
        );
        assert!(loaded.get_skill("extra").unwrap().is_partial());
    }

    #[test]
    fn update_all_still_adopts_new_skills_for_fully_tracked_group() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let (_remote, manifest) = two_skill_repo_with_tracked_chosen(&temp, &skills_dir, false);
        let manifest_path = skills_dir.join(".skills.json");
        manifest.save(&manifest_path).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path.clone());
        let mut reporter = RecordingReporter::default();
        service.run(None, false, false, &mut reporter).unwrap();

        let loaded = Manifest::load(&manifest_path).unwrap();
        assert!(
            loaded.is_tracked("extra"),
            "fully tracked groups keep adopting newly appearing skills"
        );
        assert!(skills_dir.join("extra/SKILL.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn sync_records_copy_failure_and_leaves_no_partial_dir() {
        use std::os::unix::fs::PermissionsExt;

        let temp = TempDir::new().unwrap();
        let repo_dir = temp.path().join("repo");
        let good_dir = repo_dir.join("skills/good");
        fs::create_dir_all(&good_dir).unwrap();
        fs::write(
            good_dir.join("SKILL.md"),
            "---\nname: good\ndescription: new\n---\n",
        )
        .unwrap();
        testutil::init_git_repo(&repo_dir);
        let remote = format!("file://{}", repo_dir.display());

        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let mut permissions = fs::metadata(&skills_dir).unwrap().permissions();
        permissions.set_mode(0o555);
        fs::set_permissions(&skills_dir, permissions).unwrap();

        if fs::create_dir(skills_dir.join("__probe__")).is_ok() {
            restore_permissions(&skills_dir);
            return;
        }

        let mut manifest = Manifest::new();
        let service =
            UpdateService::with_manifest_path(skills_dir.clone(), skills_dir.join(".skills.json"));
        let mut transaction = crate::fs::SkillTransaction::new(&skills_dir).unwrap();
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service
            .update_git_group(
                &mut manifest,
                &mut transaction,
                GitGroupRequest {
                    remote: &remote,
                    skill_names: &[],
                    sparse: false,
                    live: false,
                    sync_new: true,
                    position: SourcePosition { index: 1, total: 1 },
                },
                &mut reporter,
            )
            .unwrap();
        transaction.commit().unwrap();

        restore_permissions(&skills_dir);

        assert_eq!(result.failures.len(), 1);
        assert_eq!(result.failures[0].name, "good");
        assert!(result.failures[0].reason.contains("copy failed"));
        assert!(!manifest.is_tracked("good"));
        assert!(!skills_dir.join("good").exists());
    }

    fn restore_permissions(dir: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(dir).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(dir, permissions).unwrap();
    }

    #[test]
    fn update_run_restores_missing_local_skill() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let remote = testutil::create_git_repo_with_skill(
            &temp,
            "---\nname: restored\ndescription: restored\n---\nbody\n",
        );
        let current_commit = git::get_commit_hash(&temp.path().join("repo")).unwrap();
        let mut manifest = Manifest::new();
        manifest.add_skill("restored", make_entry("restored", &current_commit, &remote));
        let manifest_path = temp.path().join("custom-manifest.json");
        manifest.save(&manifest_path).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path);
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service.run(None, true, false, &mut reporter).unwrap();

        assert_eq!(updated_names(&result), vec!["restored"]);
        assert!(result.failures.is_empty());
        assert!(skills_dir.join("restored/SKILL.md").exists());
    }

    #[test]
    fn update_run_removes_skill_missing_from_source() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join("deleted")).unwrap();
        fs::write(
            skills_dir.join("deleted/SKILL.md"),
            "---\nname: deleted\ndescription: old\n---\n",
        )
        .unwrap();
        let remote = testutil::create_git_repo_with_skill(
            &temp,
            "---\nname: deleted\ndescription: old\n---\n",
        );
        let remote_path = temp.path().join("repo");
        fs::remove_file(remote_path.join("SKILL.md")).unwrap();
        std::process::Command::new("git")
            .args(["add", "-A"])
            .current_dir(&remote_path)
            .output()
            .unwrap();
        std::process::Command::new("git")
            .args(["commit", "-m", "remove skill"])
            .current_dir(&remote_path)
            .output()
            .unwrap();

        let mut manifest = Manifest::new();
        manifest.add_skill("deleted", make_entry("deleted", "0000000", &remote));
        let manifest_path = skills_dir.join(".skills.json");
        manifest.save(&manifest_path).unwrap();

        let service = UpdateService::with_manifest_path(skills_dir.clone(), manifest_path.clone());
        let mut reporter = crate::progress::UpdateProgress::new(false);
        let result = service.run(None, true, false, &mut reporter).unwrap();
        let loaded = Manifest::load(&manifest_path).unwrap();

        assert_eq!(result.removed, vec!["deleted"]);
        assert!(!skills_dir.join("deleted").exists());
        assert!(!loaded.is_tracked("deleted"));
    }
    #[test]
    fn scalable_selected_update_keeps_exact_scope_and_one_repository_group() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        let skills_dir = temp.path().join("installed");
        let remote = format!("file://{}", repo.display());
        let mut manifest = Manifest::new();
        for name in ["alpha", "beta", "untouched", "new-skill"] {
            let source = repo.join(name);
            fs::create_dir_all(&source).unwrap();
            fs::write(
                source.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: new\n---\nnew body\n"),
            )
            .unwrap();
            if name != "new-skill" {
                let local = skills_dir.join(name);
                fs::create_dir_all(&local).unwrap();
                fs::write(local.join("SKILL.md"), "old body").unwrap();
                manifest.add_skill(
                    name,
                    SkillEntry::new("owner/repo", name, &testutil::make_fm(name), "old", &remote),
                );
            }
        }
        testutil::init_git_repo(&repo);
        let path = skills_dir.join(".skills.json");
        manifest.save(&path).unwrap();
        let service = UpdateService::with_manifest_path(skills_dir.clone(), path.clone());
        let mut reporter = RecordingReporter::default();
        let result = service
            .run_selected(
                &["beta".into(), "alpha".into(), "alpha".into()],
                false,
                false,
                &mut reporter,
            )
            .unwrap();
        let mut names = updated_names(&result);
        names.sort();
        assert_eq!(names, vec!["alpha", "beta"]);
        assert_eq!(reporter.source_starts, vec![1]);
        assert_eq!(
            fs::read_to_string(skills_dir.join("untouched/SKILL.md")).unwrap(),
            "old body"
        );
        assert!(!skills_dir.join("new-skill").exists());
        let before = fs::read(&path).unwrap();
        assert!(
            service
                .run_selected(
                    &["alpha".into(), "unknown".into()],
                    false,
                    false,
                    &mut reporter
                )
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(
            service
                .run_selected(&[], false, false, &mut reporter)
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn update_rolls_back_replacement_when_manifest_save_fails() {
        let temp = TempDir::new().unwrap();
        let skills = temp.path().join("skills");
        let local = skills.join("first");
        fs::create_dir_all(local.join("state")).unwrap();
        fs::write(local.join("SKILL.md"), "original").unwrap();
        let source = temp.path().join("source-SKILL.md");
        fs::write(&source, "---\nname: first\ndescription: replacement\n---\n").unwrap();
        let path = local.join("state/.skills.json");
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "first",
            make_entry(
                "first",
                crate::core::manifest::FILE_URL_COMMIT,
                &format!("file://{}", source.display()),
            ),
        );
        manifest.save(&path).unwrap();
        let before = fs::read(&path).unwrap();
        let service = UpdateService::with_manifest_path(skills, path.clone());
        assert!(
            service
                .run(None, false, false, &mut RecordingReporter::default())
                .is_err()
        );
        assert_eq!(
            fs::read_to_string(local.join("SKILL.md")).unwrap(),
            "original"
        );
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn update_rejects_changed_skill_identity_for_git_and_file_sources() {
        for git_source in [true, false] {
            let temp = TempDir::new().unwrap();
            let skills = temp.path().join("skills");
            let local = skills.join("original");
            fs::create_dir_all(&local).unwrap();
            fs::write(local.join("SKILL.md"), "original content").unwrap();
            fs::write(local.join("helper.txt"), "keep helper").unwrap();
            let replacement = "---\nname: renamed\ndescription: replacement\n---\n";
            let remote = if git_source {
                testutil::create_git_repo_with_skill(&temp, replacement)
            } else {
                let source = temp.path().join("source-SKILL.md");
                fs::write(&source, replacement).unwrap();
                format!("file://{}", source.display())
            };
            let commit = if git_source {
                "0000000"
            } else {
                crate::core::manifest::FILE_URL_COMMIT
            };
            let path = skills.join(".skills.json");
            let mut manifest = Manifest::new();
            manifest.add_skill("original", make_entry("original", commit, &remote));
            manifest.save(&path).unwrap();
            let service = UpdateService::with_manifest_path(skills.clone(), path.clone());
            let result = service
                .run(
                    Some("original"),
                    false,
                    false,
                    &mut RecordingReporter::default(),
                )
                .unwrap();
            assert!(
                result.updated.is_empty(),
                "identity change accepted, git={git_source}"
            );
            assert_eq!(result.failures.len(), 1);
            assert!(result.failures[0].reason.contains("name"));
            assert_eq!(
                fs::read_to_string(local.join("SKILL.md")).unwrap(),
                "original content"
            );
            assert_eq!(
                fs::read_to_string(local.join("helper.txt")).unwrap(),
                "keep helper"
            );
            assert_eq!(
                Manifest::load(&path)
                    .unwrap()
                    .get_skill("original")
                    .unwrap()
                    .commit,
                commit
            );
            assert!(!skills.join("renamed").exists());
        }
    }

    #[test]
    fn test_source_path_resolves_legacy_empty_path_by_name() {
        // Legacy manifest entries recorded without a path: on a multi-skill
        // plugin-layout repo the source must resolve by skill name, not via
        // sole_skill_dir's repo-root fallback (which reads as "deleted").
        let temp = TempDir::new().unwrap();
        for name in &["skill-a", "skill-b"] {
            let dir = temp.path().join("plugins/obsidian/skills").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: test\n---\n"),
            )
            .unwrap();
        }
        testutil::init_git_repo(temp.path());

        let resolved = source_path(temp.path(), "", "skill-b").unwrap();
        assert!(
            resolved.ends_with("plugins/obsidian/skills/skill-b"),
            "{:?}",
            resolved
        );

        // A recorded path still wins over name resolution.
        let resolved =
            source_path(temp.path(), "plugins/obsidian/skills/skill-a", "skill-b").unwrap();
        assert!(
            resolved.ends_with("plugins/obsidian/skills/skill-a"),
            "{:?}",
            resolved
        );

        // An unknown name keeps the sole_skill_dir fallback (repo root here).
        let resolved = source_path(temp.path(), "", "missing").unwrap();
        assert_eq!(resolved, temp.path().canonicalize().unwrap());
    }
}
