use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::core::deps::analyzer::SkillAnalysis;
use std::fs;
use std::io::Write;
use std::path::Path;

use crate::core::spec::SkillFrontmatter;

/// Commit value recorded for file:// sources, which have no git history.
pub(crate) const FILE_URL_COMMIT: &str = "file:";

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Manifest {
    skills: HashMap<String, SkillEntry>,
    /// Persisted dependency analysis keyed by skill name. Local availability,
    /// versions and readiness are deliberately kept out of persistent storage.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub(crate) analysis: HashMap<String, SkillAnalysis>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SkillEntry {
    pub(crate) source: String,
    pub(crate) path: String,
    pub(crate) updated: String,
    pub(crate) version: String,
    pub(crate) description: String,
    pub(crate) commit: String,
    pub(crate) branch: String,
    pub(crate) remote: String,
    /// True when this entry was installed by explicitly selecting a subset of
    /// a multi-skill repository. Update must never auto-adopt the skills the
    /// user declined for such a source. Absent in pre-0.10.0 manifests → false.
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) partial: bool,
}

/// Serde predicate keeping `partial: false` out of the manifest file.
fn is_false(value: &bool) -> bool {
    !*value
}

impl SkillEntry {
    pub fn new(
        source: &str,
        path: &str,
        frontmatter: &SkillFrontmatter,
        commit: &str,
        remote: &str,
    ) -> Self {
        let now = chrono::Utc::now().to_rfc3339();
        Self {
            source: source.to_string(),
            path: path.to_string(),
            updated: now,
            version: frontmatter.version.clone().unwrap_or_default(),
            description: frontmatter.description.clone(),
            commit: commit.to_string(),
            branch: crate::DEFAULT_BRANCH.to_string(),
            remote: remote.to_string(),
            partial: false,
        }
    }

    pub fn update(&mut self, commit: &str, version: &str, branch: &str, description: &str) {
        self.commit = commit.to_string();
        self.version = version.to_string();
        self.branch = branch.to_string();
        self.description = description.to_string();
        self.updated = chrono::Utc::now().to_rfc3339();
    }

    pub fn set_branch(&mut self, branch: &str) {
        self.branch = branch.to_string();
    }

    /// Mark this entry as installed from an explicit subset of a multi-skill
    /// repository (see [`SkillEntry::partial`]).
    pub fn set_partial(&mut self, partial: bool) {
        self.partial = partial;
    }

    /// True when the user selected only part of the source repository's skills.
    pub fn is_partial(&self) -> bool {
        self.partial
    }

    /// Whether this entry belongs to the same source group: same canonical
    /// source label or same remote URL. Placeholder values written by
    /// `rebuild_from_directory` never match, so a rebuilt entry cannot pull
    /// unrelated skills into a partial group.
    pub fn belongs_to_source(&self, source: &str, remote: &str) -> bool {
        let known = |value: &str| !value.is_empty() && value != "unknown";
        (known(source) && self.source == source) || (known(remote) && self.remote == remote)
    }

    /// The source used to (re)install this skill: the remote URL when the
    /// remote starts with the FILE_URL_COMMIT marker (a `file://` install),
    /// the tracked source otherwise.
    pub fn install_source(&self) -> String {
        if self.remote.starts_with(FILE_URL_COMMIT) {
            self.remote.clone()
        } else {
            self.source.clone()
        }
    }

    /// True when this skill was installed from a file:// SKILL.md URL,
    /// identified by the FILE_URL_COMMIT marker in the commit field.
    /// (file:// URLs may also host plain git repos; their entries carry a
    /// real commit hash and are not file skills.)
    pub fn is_file_url(&self) -> bool {
        self.commit.starts_with(FILE_URL_COMMIT)
    }
}

impl Default for Manifest {
    fn default() -> Self {
        Self::new()
    }
}

impl Manifest {
    pub fn new() -> Self {
        Self {
            skills: HashMap::new(),
            analysis: HashMap::new(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::new());
        }
        let content = fs::read_to_string(path).context("Failed to read manifest")?;
        let manifest: Manifest =
            serde_json::from_str(&content).context("Failed to parse manifest")?;
        for name in manifest.skills.keys() {
            crate::core::spec::validate_skill_name(name)
                .with_context(|| format!("Invalid skill name in manifest: {name}"))?;
        }
        Ok(manifest)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let content = serde_json::to_string_pretty(self).context("Failed to serialize manifest")?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut staged =
            tempfile::NamedTempFile::new_in(parent).context("Failed to stage manifest")?;
        staged
            .write_all(content.as_bytes())
            .context("Failed to write manifest")?;
        staged
            .as_file()
            .sync_all()
            .context("Failed to sync manifest")?;
        staged.persist(path).context("Failed to replace manifest")?;
        Ok(())
    }

    pub fn add_skill(&mut self, name: &str, entry: SkillEntry) {
        self.skills.insert(name.to_string(), entry);
    }

    pub fn set_analysis(&mut self, name: &str, analysis: SkillAnalysis) {
        self.analysis.insert(name.to_string(), analysis);
    }

    pub fn analysis(&self, name: &str) -> Option<&SkillAnalysis> {
        self.analysis.get(name)
    }

    /// Dependency analyses for tracked skills, ordered by skill name.
    pub fn analysis_entries(&self) -> Vec<(&str, &SkillAnalysis)> {
        let mut names = self.skills.keys().collect::<Vec<_>>();
        names.sort();
        names
            .into_iter()
            .filter_map(|name| {
                self.analysis
                    .get(name)
                    .map(|analysis| (name.as_str(), analysis))
            })
            .collect()
    }

    pub fn remove_skill(&mut self, name: &str) -> Option<SkillEntry> {
        let removed = self.skills.remove(name);
        self.analysis.remove(name);
        removed
    }

    pub fn is_tracked(&self, name: &str) -> bool {
        self.skills.contains_key(name)
    }

    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    pub fn skill_names(&self) -> Vec<String> {
        self.skills.keys().cloned().collect()
    }

    pub fn get_skill(&self, name: &str) -> Option<&SkillEntry> {
        self.skills.get(name)
    }

    pub fn all_skills(&self) -> Vec<(&str, &SkillEntry)> {
        self.skills.iter().map(|(k, v)| (k.as_str(), v)).collect()
    }

    /// Resolve a user-provided identifier to manifest skill names.
    ///
    /// Accepts a raw skill name (direct key match), an `owner/repo` label,
    /// or a full URL. Returns all matching skill names (multiple for multi-skill repos).
    pub fn resolve_names(&self, input: &str) -> Vec<String> {
        if self.is_tracked(input) {
            return vec![input.to_string()];
        }

        let label = if crate::core::parse_source::is_url(input) {
            crate::core::parse_source::repo_label(input).to_string()
        } else {
            input.to_string()
        };

        self.skills
            .iter()
            .filter(|(_, entry)| {
                entry.source == label || entry.remote == input || entry.install_source() == input
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    pub fn update_skill(
        &mut self,
        name: &str,
        commit: &str,
        version: &str,
        branch: &str,
        description: String,
    ) {
        if let Some(entry) = self.skills.get_mut(name) {
            entry.update(commit, version, branch, &description);
        }
    }

    /// Clear the partial flag for every entry of `source` when the tracked
    /// skills cover the whole repository.
    ///
    /// A selection that ends up tracking every skill in the repository means
    /// nothing was declined, so new-skill adoption must resume even when an
    /// earlier install marked entries partial. Returns `true` when any entry
    /// changed, so callers can skip an unneeded manifest write.
    pub fn complete_partial_selection(
        &mut self,
        source: &str,
        remote: &str,
        repo_skills: &[String],
    ) -> bool {
        let fully_tracked = !repo_skills.is_empty()
            && repo_skills.iter().all(|name| {
                self.skills
                    .get(name)
                    .is_some_and(|entry| entry.belongs_to_source(source, remote))
            });
        if !fully_tracked {
            return false;
        }

        let mut changed = false;
        for entry in self.skills.values_mut() {
            if entry.partial && entry.belongs_to_source(source, remote) {
                entry.partial = false;
                changed = true;
            }
        }
        changed
    }

    /// Record an explicit user removal: remaining entries of each affected
    /// source become partial, so update cannot re-adopt the removed skills as
    /// "newly appeared". Removing part of a repository is a decline, exactly
    /// like installing a subset. `tome add` clears the flag once the repository
    /// is fully tracked again (see [`Self::complete_partial_selection`]).
    pub fn mark_partial_after_removal(&mut self, removed: &[(String, String)]) {
        for entry in self.skills.values_mut() {
            if removed
                .iter()
                .any(|(source, remote)| entry.belongs_to_source(source, remote))
            {
                entry.partial = true;
            }
        }
    }

    pub fn rebuild_from_directory(skills_dir: &Path) -> Result<Self> {
        let mut manifest = Self::new();

        for skill in crate::core::scan::scan_skills_dir(skills_dir)? {
            crate::core::spec::validate_skill_name(&skill.frontmatter.name)?;
            crate::core::spec::validate_skill_name(&skill.dir_name)?;

            manifest.add_skill(
                &skill.dir_name,
                SkillEntry::new("unknown", "", &skill.frontmatter, "unknown", "unknown"),
            );
        }

        Ok(manifest)
    }

    pub fn find_stale(&self, skills_dir: &Path) -> Vec<String> {
        let mut stale = Vec::new();

        for name in self.skills.keys() {
            let skill_dir = skills_dir.join(name);
            if !skill_dir.exists() {
                stale.push(name.clone());
            }
        }

        stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_legacy_manifest_without_analysis_loads() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");
        fs::write(&path, r#"{"skills":{}}"#).unwrap();
        let manifest = Manifest::load(&path).unwrap();
        assert!(manifest.analysis.is_empty());
    }

    #[test]
    fn test_analysis_round_trips_through_save_and_load() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");
        let analysis = crate::core::deps::analyzer::analyze(
            "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    node >=22\n---\n",
        )
        .unwrap();
        let expected_hash = analysis.content_hash.clone();
        let mut manifest = Manifest::new();
        manifest.set_analysis("demo", analysis);
        manifest.save(&path).unwrap();

        let loaded = Manifest::load(&path).unwrap();
        let stored = loaded.analysis("demo").unwrap();
        assert_eq!(stored.content_hash, expected_hash);
        assert_eq!(stored.requirements[0].command, "node");
    }

    #[test]
    fn test_analysis_absent_from_json_when_empty() {
        let manifest = Manifest::new();
        let json = serde_json::to_string(&manifest).unwrap();
        assert!(!json.contains("analysis"));
    }

    #[test]
    fn test_analysis_entries_are_sorted_by_skill_name() {
        let analysis =
            crate::core::deps::analyzer::analyze("---\nname: demo\ndescription: demo\n---\n")
                .unwrap();
        let mut manifest = Manifest::new();
        for name in ["zeta", "alpha"] {
            manifest.add_skill(
                name,
                SkillEntry::new(
                    "owner/repo",
                    name,
                    &crate::testutil::make_fm(name),
                    "c",
                    "r",
                ),
            );
            manifest.set_analysis(name, analysis.clone());
        }
        let names = manifest
            .analysis_entries()
            .into_iter()
            .map(|(name, _)| name.to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["alpha", "zeta"]);
    }

    #[test]
    fn test_removing_skill_drops_its_analysis() {
        let analysis =
            crate::core::deps::analyzer::analyze("---\nname: demo\ndescription: demo\n---\n")
                .unwrap();
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "demo",
            SkillEntry::new(
                "owner/repo",
                "demo",
                &crate::testutil::make_fm("demo"),
                "c",
                "r",
            ),
        );
        manifest.set_analysis("demo", analysis);
        assert!(manifest.analysis("demo").is_some());
        manifest.remove_skill("demo");
        assert!(manifest.analysis("demo").is_none());
    }

    #[test]
    fn test_load_empty_manifest() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");
        let manifest = Manifest::load(&path).unwrap();
        assert!(manifest.is_empty());
    }

    #[test]
    fn test_load_rejects_unsafe_skill_name() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "../escape",
            SkillEntry {
                source: "owner/repo".into(),
                path: "".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "main".into(),
                remote: "remote".into(),
                partial: false,
            },
        );
        manifest.save(&path).unwrap();

        assert!(Manifest::load(&path).is_err());
    }

    #[test]
    fn test_save_and_load_roundtrip() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");

        let mut manifest = Manifest::new();
        let entry = SkillEntry {
            source: "test/repo".into(),
            path: "skills/test-skill".into(),
            updated: "2026-01-01T00:00:00Z".into(),
            version: "1.0.0".into(),
            description: "Test skill".into(),
            commit: "abc1234".into(),
            branch: "main".into(),
            remote: "https://github.com/test/repo.git".into(),
            partial: false,
        };
        manifest.add_skill("test-skill", entry);

        manifest.save(&path).unwrap();
        assert!(path.exists());

        let loaded = Manifest::load(&path).unwrap();
        assert_eq!(loaded.skill_names().len(), 1);
        let loaded_entry = loaded.get_skill("test-skill").unwrap();
        assert_eq!(loaded_entry.source, "test/repo");
        assert_eq!(loaded_entry.commit, "abc1234");
        assert!(!loaded_entry.is_partial());
    }

    #[test]
    fn legacy_entry_without_partial_field_loads_as_false() {
        let json = r#"{
            "skills": {
                "legacy": {
                    "source": "owner/repo",
                    "path": "",
                    "updated": "2026-01-01T00:00:00Z",
                    "version": "",
                    "description": "predates the partial flag",
                    "commit": "abc1234",
                    "branch": "main",
                    "remote": "https://github.com/owner/repo.git"
                }
            }
        }"#;
        let manifest: Manifest = serde_json::from_str(json).unwrap();
        assert!(!manifest.get_skill("legacy").unwrap().is_partial());
    }

    #[test]
    fn partial_flag_roundtrips_through_save_and_load() {
        let temp = TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");

        let mut manifest = Manifest::new();
        let mut entry = SkillEntry::new(
            "owner/repo",
            "",
            &crate::testutil::make_fm("chosen"),
            "abc1234",
            "https://github.com/owner/repo.git",
        );
        entry.set_partial(true);
        manifest.add_skill("chosen", entry);
        manifest.save(&path).unwrap();

        let loaded = Manifest::load(&path).unwrap();
        assert!(loaded.get_skill("chosen").unwrap().is_partial());
    }

    #[test]
    fn partial_false_is_not_serialized() {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "full",
            SkillEntry::new(
                "owner/repo",
                "",
                &crate::testutil::make_fm("full"),
                "abc1234",
                "https://github.com/owner/repo.git",
            ),
        );

        let json = serde_json::to_string(&manifest).unwrap();
        assert!(
            !json.contains("partial"),
            "false flags must not churn every existing manifest: {json}"
        );
    }

    fn partial_entry(name: &str, source: &str, remote: &str) -> SkillEntry {
        let mut entry = SkillEntry::new(
            source,
            "",
            &crate::testutil::make_fm(name),
            "abc1234",
            remote,
        );
        entry.set_partial(true);
        entry
    }

    #[test]
    fn complete_partial_selection_clears_flags_when_repo_fully_tracked() {
        let remote = "https://github.com/owner/repo.git";
        let mut manifest = Manifest::new();
        manifest.add_skill("first", partial_entry("first", "owner/repo", remote));
        manifest.add_skill(
            "second",
            SkillEntry::new(
                "owner/repo",
                "",
                &crate::testutil::make_fm("second"),
                "abc1234",
                remote,
            ),
        );
        manifest.add_skill(
            "elsewhere",
            partial_entry(
                "elsewhere",
                "other/repo",
                "https://github.com/other/repo.git",
            ),
        );

        let changed = manifest.complete_partial_selection(
            "owner/repo",
            remote,
            &["first".to_string(), "second".to_string()],
        );

        assert!(changed);
        assert!(!manifest.get_skill("first").unwrap().is_partial());
        assert!(
            manifest.get_skill("elsewhere").unwrap().is_partial(),
            "entries from other sources must keep their flag"
        );
    }

    #[test]
    fn complete_partial_selection_keeps_flags_for_incomplete_repo() {
        let remote = "https://github.com/owner/repo.git";
        let mut manifest = Manifest::new();
        manifest.add_skill("first", partial_entry("first", "owner/repo", remote));

        let changed = manifest.complete_partial_selection(
            "owner/repo",
            remote,
            &["first".to_string(), "second".to_string()],
        );

        assert!(
            !changed,
            "an untracked repository skill means the selection is still partial"
        );
        assert!(manifest.get_skill("first").unwrap().is_partial());
    }

    #[test]
    fn complete_partial_selection_ignores_unknown_repo() {
        let mut manifest = Manifest::new();
        manifest.add_skill("first", partial_entry("first", "owner/repo", "remote"));

        assert!(!manifest.complete_partial_selection("owner/repo", "remote", &[]));
        assert!(manifest.get_skill("first").unwrap().is_partial());
    }

    #[test]
    fn mark_partial_after_removal_scopes_to_the_removed_source() {
        let remote = "https://github.com/owner/repo.git";
        let mut manifest = Manifest::new();
        for (name, source, remote) in [
            ("first", "owner/repo", remote),
            ("second", "owner/repo", remote),
            (
                "elsewhere",
                "other/repo",
                "https://github.com/other/repo.git",
            ),
        ] {
            manifest.add_skill(
                name,
                SkillEntry::new(
                    source,
                    "",
                    &crate::testutil::make_fm(name),
                    "abc1234",
                    remote,
                ),
            );
        }
        manifest.remove_skill("first");

        manifest.mark_partial_after_removal(&[("owner/repo".into(), remote.into())]);

        assert!(manifest.get_skill("second").unwrap().is_partial());
        assert!(
            !manifest.get_skill("elsewhere").unwrap().is_partial(),
            "other sources must not be marked"
        );
    }

    #[test]
    fn belongs_to_source_ignores_rebuild_placeholders() {
        let entry = SkillEntry::new(
            "unknown",
            "",
            &crate::testutil::make_fm("rebuilt"),
            "unknown",
            "unknown",
        );
        assert!(!entry.belongs_to_source("unknown", "unknown"));
    }

    #[test]
    fn test_is_tracked() {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "tracked",
            SkillEntry {
                source: "s".into(),
                path: "p".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "b".into(),
                remote: "r".into(),
                partial: false,
            },
        );
        assert!(manifest.is_tracked("tracked"));
        assert!(!manifest.is_tracked("untracked"));
    }

    #[test]
    fn test_remove_skill() {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "to-remove",
            SkillEntry {
                source: "s".into(),
                path: "p".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "b".into(),
                remote: "r".into(),
                partial: false,
            },
        );
        let removed = manifest.remove_skill("to-remove");
        assert!(removed.is_some());
        assert!(manifest.is_empty());
    }

    #[test]
    fn test_find_stale_detects_missing_dirs() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");

        // Create one real skill
        let real_skill = skills_dir.join("real-skill");
        fs::create_dir_all(&real_skill).unwrap();
        let real_md = real_skill.join("SKILL.md");
        fs::write(&real_md, "---\nname: Real Skill\ndescription: Real\n---\n").unwrap();

        // Manifest references two skills: "real-skill" and "ghost-skill"
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "real-skill",
            SkillEntry {
                source: "s".into(),
                path: "p".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "b".into(),
                remote: "r".into(),
                partial: false,
            },
        );
        manifest.add_skill(
            "ghost-skill",
            SkillEntry {
                source: "s".into(),
                path: "p".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "b".into(),
                remote: "r".into(),
                partial: false,
            },
        );

        let removed = manifest.find_stale(&skills_dir);
        assert_eq!(removed, vec!["ghost-skill"]);
        assert!(manifest.is_tracked("real-skill"));
        assert!(
            manifest.is_tracked("ghost-skill"),
            "Stale entry preserved to avoid data loss"
        );
    }

    #[test]
    fn test_find_stale_preserves_entries() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();

        // Manifest references a skill whose directory doesn't exist
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "orphan",
            SkillEntry {
                source: "owner/repo".into(),
                path: "skills/orphan".into(),
                updated: "u".into(),
                version: "1.0.0".into(),
                description: "Important skill".into(),
                commit: "abc123".into(),
                branch: "main".into(),
                remote: "https://github.com/owner/repo".into(),
                partial: false,
            },
        );

        let removed = manifest.find_stale(&skills_dir);
        // Should report the stale entry but NOT remove it
        assert_eq!(removed, vec!["orphan"]);
        assert!(
            manifest.is_tracked("orphan"),
            "Stale entry should be preserved to avoid data loss"
        );
    }

    #[test]
    fn test_rebuild_from_directory() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");

        for name in &["skill-a", "skill-b"] {
            let dir = skills_dir.join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("SKILL.md"),
                format!(
                    "---\nname: {}\ndescription: Some desc\n---\n# {}\n",
                    name, name
                ),
            )
            .unwrap();
        }

        // Add a non-skill directory
        fs::create_dir_all(skills_dir.join(".hidden")).unwrap();
        fs::create_dir_all(skills_dir.join("not-a-skill")).unwrap();

        let manifest = Manifest::rebuild_from_directory(&skills_dir).unwrap();
        assert_eq!(manifest.skill_names().len(), 2);
        assert!(manifest.is_tracked("skill-a"));
        assert!(manifest.is_tracked("skill-b"));
        assert!(!manifest.is_tracked("not-a-skill"));

        let entry = manifest.get_skill("skill-a").unwrap();
        assert_eq!(entry.source, "unknown");
        assert_eq!(entry.description, "Some desc");
    }

    #[test]
    fn test_rebuild_empty_directory() {
        let temp = TempDir::new().unwrap();
        let dir = temp.path().join("empty");
        fs::create_dir(&dir).unwrap();
        let manifest = Manifest::rebuild_from_directory(&dir).unwrap();
        assert!(manifest.is_empty());
    }

    #[test]
    fn test_skill_entry_new() {
        let fm = SkillFrontmatter {
            name: "Test".into(),
            description: "Desc".into(),
            version: Some("2.0.0".into()),
        };
        let entry = SkillEntry::new(
            "test/repo",
            "skills/test",
            &fm,
            "abcdef7",
            "https://github.com/test/repo.git",
        );
        assert_eq!(entry.source, "test/repo");
        assert_eq!(entry.path, "skills/test");
        assert_eq!(entry.version, "2.0.0");
        assert_eq!(entry.commit, "abcdef7");
        assert_eq!(entry.branch, "main");
        assert_eq!(entry.remote, "https://github.com/test/repo.git");
        // updated should be a recent timestamp
        assert!(!entry.updated.is_empty());
    }

    #[test]
    fn test_install_source_git_repo() {
        let entry = SkillEntry {
            source: "owner/repo".into(),
            path: "skills/test".into(),
            updated: "u".into(),
            version: "v".into(),
            description: "d".into(),
            commit: "c".into(),
            branch: "main".into(),
            remote: "https://github.com/owner/repo.git".into(),
            partial: false,
        };
        assert_eq!(entry.install_source(), "owner/repo");
    }

    #[test]
    fn test_install_source_file_url() {
        let entry = SkillEntry {
            source: "".into(),
            path: "skills/test".into(),
            updated: "u".into(),
            version: "v".into(),
            description: "d".into(),
            commit: "c".into(),
            branch: "main".into(),
            remote: "file:///Users/test/SKILL.md".into(),
            partial: false,
        };
        assert_eq!(entry.install_source(), "file:///Users/test/SKILL.md");
    }

    #[test]
    fn test_install_source_empty_source_uses_remote() {
        let entry = SkillEntry {
            source: "".into(),
            path: "skills/test".into(),
            updated: "u".into(),
            version: "v".into(),
            description: "d".into(),
            commit: "c".into(),
            branch: "main".into(),
            remote: "https://github.com/owner/repo".into(),
            partial: false,
        };
        assert_eq!(entry.install_source(), "");
    }

    #[test]
    fn test_skill_entry_new_no_version() {
        let fm = SkillFrontmatter {
            name: "NoVersion".into(),
            description: "Skill without version field".into(),
            version: None,
        };
        let entry = SkillEntry::new("test/repo", "skills/test", &fm, "abcdef7", "url");
        assert!(
            entry.version.is_empty(),
            "Version should be empty when frontmatter has no version, got: {:?}",
            entry.version
        );
        assert_eq!(entry.description, "Skill without version field");
    }

    #[test]
    fn test_skill_entry_update() {
        let fm = SkillFrontmatter {
            name: "Test".into(),
            description: "Desc".into(),
            version: Some("1.0.0".into()),
        };
        let mut entry = SkillEntry::new("r", "p", &fm, "oldhash", "url");
        let old_updated = entry.updated.clone();

        // Sleep to ensure timestamp changes
        std::thread::sleep(std::time::Duration::from_millis(10));

        entry.update("newhash", "2.0.0", "dev", "New description");
        assert_eq!(entry.commit, "newhash");
        assert_eq!(entry.version, "2.0.0");
        assert_eq!(entry.branch, "dev");
        assert_eq!(entry.description, "New description");
        assert!(entry.updated > old_updated);
    }

    fn make_manifest_with_source(source: &str, name: &str) -> Manifest {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            name,
            SkillEntry {
                source: source.into(),
                path: "p".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: "c".into(),
                branch: "b".into(),
                remote: "https://github.com/".to_string() + source + ".git",
                partial: false,
            },
        );
        manifest
    }

    #[test]
    fn test_resolve_names_direct_match() {
        let manifest = make_manifest_with_source("owner/repo", "my-skill");
        assert_eq!(manifest.resolve_names("my-skill"), vec!["my-skill"]);
    }

    #[test]
    fn test_resolve_names_by_source_label() {
        let manifest = make_manifest_with_source("leonardomso/rust-skills", "git-commit");
        assert_eq!(
            manifest.resolve_names("leonardomso/rust-skills"),
            vec!["git-commit"]
        );
    }

    #[test]
    fn test_resolve_names_by_url() {
        let manifest = make_manifest_with_source("leonardomso/rust-skills", "git-commit");
        assert_eq!(
            manifest.resolve_names("https://github.com/leonardomso/rust-skills"),
            vec!["git-commit"]
        );
    }

    #[test]
    fn test_resolve_names_by_file_url() {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "file-skill",
            SkillEntry {
                source: "example.com".into(),
                path: "".into(),
                updated: "u".into(),
                version: "v".into(),
                description: "d".into(),
                commit: FILE_URL_COMMIT.into(),
                branch: "".into(),
                remote: "file:///tmp/SKILL.md".into(),
                partial: false,
            },
        );

        assert_eq!(
            manifest.resolve_names("file:///tmp/SKILL.md"),
            vec!["file-skill"]
        );
    }

    #[test]
    fn test_resolve_names_multi_skill_repo() {
        let mut manifest = Manifest::new();
        for name in &["git-commit", "code-review"] {
            manifest.add_skill(
                name,
                SkillEntry {
                    source: "leonardomso/rust-skills".into(),
                    path: "".into(),
                    updated: "u".into(),
                    version: "v".into(),
                    description: "d".into(),
                    commit: "c".into(),
                    branch: "b".into(),
                    remote: "https://github.com/leonardomso/rust-skills.git".into(),
                    partial: false,
                },
            );
        }
        let mut names = manifest.resolve_names("leonardomso/rust-skills");
        names.sort();
        assert_eq!(names, vec!["code-review", "git-commit"]);
    }

    #[test]
    fn test_resolve_names_no_match() {
        let manifest = make_manifest_with_source("owner/repo", "my-skill");
        assert!(manifest.resolve_names("unknown-skill").is_empty());
        assert!(manifest.resolve_names("other/repo").is_empty());
    }
    #[test]
    fn save_replaces_manifest_without_truncating_previous_inode() {
        let temp = tempfile::TempDir::new().unwrap();
        let path = temp.path().join(".skills.json");
        let snapshot = temp.path().join("snapshot.json");
        Manifest::new().save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        std::fs::hard_link(&path, &snapshot).unwrap();
        let mut changed = Manifest::new();
        changed.add_skill(
            "new",
            SkillEntry::new(
                "source",
                "",
                &crate::testutil::make_fm("new"),
                "abc",
                "remote",
            ),
        );
        changed.save(&path).unwrap();
        assert_eq!(std::fs::read(snapshot).unwrap(), before);
        assert!(Manifest::load(&path).unwrap().is_tracked("new"));
    }
}
