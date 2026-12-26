use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::process::Command as ProcessCommand;

use anyhow::{Context, Result, bail};

use crate::core::deps::analyzer::{SkillAnalysis, analyze, is_fresh};
use crate::core::deps::install::{
    Consent, InstallPlan, InstallRequest, Manager, build_plan, build_retry_plan, may_install,
};
use crate::core::deps::probe::{CommandCheck, Prober, Readiness};
use crate::core::deps::{Conflict, Requirement, intersect_requirements};
use crate::core::manifest::Manifest;
use crate::services::ServiceConfig;

/// Reason recorded when an install was not attempted for lack of consent.
pub const CONSENT_REQUIRED: &str = "consent required";

pub const DOCTOR_OK: i32 = 0;
pub const DOCTOR_VIOLATION: i32 = 2;

#[derive(Debug, Clone)]
pub struct InstallCandidate {
    pub command: String,
    pub plan: InstallPlan,
    pub retry_plan: Option<InstallPlan>,
    pub declared: bool,
    pub source: String,
    pub evidence: String,
}

#[derive(Debug, Clone)]
pub struct SkillReport {
    pub name: String,
    pub readiness: Readiness,
    pub checks: Vec<CommandCheck>,
    pub conflicts: Vec<Conflict>,
    pub hints: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DoctorReport {
    pub skills: Vec<SkillReport>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequirementChange {
    pub command: String,
    pub kind: ChangeKind,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

/// Compare stored requirement sets before and after a skill update.
pub fn requirement_diff(
    old: Option<&SkillAnalysis>,
    new: &SkillAnalysis,
) -> Vec<RequirementChange> {
    fn constraints(analysis: &SkillAnalysis) -> BTreeMap<String, Vec<String>> {
        let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for requirement in &analysis.requirements {
            result
                .entry(requirement.command.clone())
                .or_default()
                .extend(requirement.constraints.iter().map(ToString::to_string));
        }
        result
    }

    let before = old.map(constraints).unwrap_or_default();
    let after = constraints(new);
    let mut changes = Vec::new();
    for command in before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let old_constraints = before.get(command).cloned().unwrap_or_default();
        let new_constraints = after.get(command).cloned().unwrap_or_default();
        let kind = match (before.get(command), after.get(command)) {
            (None, Some(_)) => Some(ChangeKind::Added),
            (Some(_), None) => Some(ChangeKind::Removed),
            (Some(_), Some(_)) if old_constraints != new_constraints => Some(ChangeKind::Changed),
            _ => None,
        };
        if let Some(kind) = kind {
            changes.push(RequirementChange {
                command: command.clone(),
                kind,
                before: old_constraints,
                after: new_constraints,
            });
        }
    }
    changes
}

#[derive(Debug, Clone)]
pub struct FixOutcome {
    pub command: String,
    pub installed: bool,
    pub reason: Option<String>,
}

pub fn exit_code(report: &DoctorReport) -> i32 {
    let violation = report.skills.iter().any(|skill| {
        matches!(
            skill.readiness,
            Readiness::Missing | Readiness::Incompatible | Readiness::Conflict
        )
    });
    if violation {
        DOCTOR_VIOLATION
    } else {
        DOCTOR_OK
    }
}

fn readiness_rank(readiness: Readiness) -> u8 {
    match readiness {
        Readiness::None => 0,
        Readiness::Ready => 1,
        Readiness::Unknown => 2,
        Readiness::Missing => 3,
        Readiness::Incompatible => 4,
        Readiness::Conflict => 5,
    }
}

pub fn aggregate_readiness(checks: &[CommandCheck]) -> Readiness {
    let mut result = Readiness::None;
    for check in checks {
        if readiness_rank(check.readiness) > readiness_rank(result) {
            result = check.readiness;
        }
    }
    result
}

fn requirement_source(skill: &str, requirement: &Requirement) -> String {
    format!("{skill} ({}): {requirement}", requirement.provenance())
}

fn annotated_requirements(manifest: &Manifest) -> Vec<(Requirement, String)> {
    let mut annotated = Vec::new();
    for (skill, analysis) in manifest.analysis_entries() {
        for requirement in &analysis.requirements {
            annotated.push((requirement.clone(), requirement_source(skill, requirement)));
        }
    }
    annotated
}

fn global_conflicts(manifest: &Manifest) -> Vec<Conflict> {
    let annotated = annotated_requirements(manifest);
    let requirements = annotated
        .iter()
        .map(|(requirement, _)| requirement.clone())
        .collect::<Vec<_>>();
    let (_, mut conflicts) = intersect_requirements(&requirements);
    for conflict in &mut conflicts {
        conflict.requirements = annotated
            .iter()
            .filter(|(requirement, _)| requirement.command == conflict.command)
            .map(|(_, source)| source.clone())
            .collect();
    }
    conflicts
}

fn combined_requirement(analysis: &SkillAnalysis, command: &str) -> Requirement {
    let matching = analysis
        .requirements
        .iter()
        .filter(|requirement| requirement.command == command)
        .collect::<Vec<_>>();
    Requirement {
        command: command.to_string(),
        constraints: matching
            .iter()
            .flat_map(|requirement| requirement.constraints.iter().cloned())
            .collect(),
        declared: matching.iter().any(|requirement| requirement.declared),
    }
}

/// Combines persisted analysis with live, per-invocation environment checks.
#[derive(Clone)]
pub struct DependencyService {
    config: ServiceConfig,
}

impl DependencyService {
    pub fn with_manifest_path(skills_dir: PathBuf, manifest_path: PathBuf) -> Self {
        Self {
            config: ServiceConfig::new(skills_dir, manifest_path),
        }
    }

    pub fn load_manifest(&self) -> Result<Manifest> {
        Manifest::load(&self.config.manifest_path)
    }

    /// Analyze skills on first use and refresh when the contents or the
    /// analyzer version changed. Installations are never cloned or repeated.
    pub fn refresh(&self, manifest: &mut Manifest) -> Result<()> {
        let mut names = manifest.skill_names();
        names.sort();
        for name in names {
            let path = self.config.skills_dir.join(&name).join("SKILL.md");
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let stale = manifest
                .analysis(&name)
                .is_none_or(|analysis| !is_fresh(analysis, &content));
            if stale {
                let analysis = analyze(&content)
                    .with_context(|| format!("Failed to analyze dependencies of {name}"))?;
                manifest.set_analysis(&name, analysis);
            }
        }
        Ok(())
    }

    pub fn refresh_and_save(&self, manifest: &mut Manifest) -> Result<()> {
        self.refresh(manifest)?;
        manifest.save(&self.config.manifest_path)
    }

    pub fn load_refreshed(&self) -> Result<Manifest> {
        let mut manifest = self.load_manifest()?;
        self.refresh_and_save(&mut manifest)?;
        Ok(manifest)
    }

    /// Open a per-invocation session that shares one `Prober` cache across
    /// diagnostics and package-manager operations.
    pub fn open(&self) -> Result<DependencySession> {
        let manifest = self.load_refreshed()?;
        Ok(DependencySession {
            service: self.clone(),
            manifest,
            prober: Prober::new(),
        })
    }

    pub fn report_with(
        &self,
        prober: &mut Prober,
        manifest: &Manifest,
        name: Option<&str>,
    ) -> Result<DoctorReport> {
        let conflicts = global_conflicts(manifest);
        let mut skills = Vec::new();
        for (skill, analysis) in manifest.analysis_entries() {
            if name.is_some_and(|wanted| wanted != skill) {
                continue;
            }
            let (skill_requirements, _) = intersect_requirements(&analysis.requirements);
            let mut commands = Vec::new();
            for requirement in &analysis.requirements {
                if !commands.contains(&requirement.command.as_str()) {
                    commands.push(requirement.command.as_str());
                }
            }
            let mut checks = Vec::new();
            for command in &commands {
                let requirement = skill_requirements
                    .iter()
                    .find(|requirement| requirement.command.as_str() == *command)
                    .cloned()
                    .unwrap_or_else(|| combined_requirement(analysis, command));
                checks.push(prober.check(&requirement, &conflicts)?);
            }
            let has_conflict = conflicts
                .iter()
                .any(|conflict| commands.contains(&conflict.command.as_str()));
            let readiness = if has_conflict {
                Readiness::Conflict
            } else {
                aggregate_readiness(&checks)
            };
            let skill_conflicts = conflicts
                .iter()
                .filter(|conflict| commands.contains(&conflict.command.as_str()))
                .cloned()
                .collect();
            skills.push(SkillReport {
                name: skill.to_string(),
                readiness,
                checks,
                conflicts: skill_conflicts,
                hints: analysis.hints.clone(),
            });
        }
        skills.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(DoctorReport { skills })
    }

    pub fn install_candidates(
        &self,
        manifest: &Manifest,
        prober: &mut Prober,
        names: Option<&[String]>,
    ) -> Result<Vec<InstallCandidate>> {
        let conflicts = global_conflicts(manifest);
        let conflicted = conflicts
            .iter()
            .map(|conflict| conflict.command.as_str())
            .collect::<HashSet<_>>();
        let mut candidates = Vec::new();
        for (skill, analysis) in manifest.analysis_entries() {
            if names.is_some_and(|wanted| !wanted.iter().any(|name| name == skill)) {
                continue;
            }
            let source = manifest
                .get_skill(skill)
                .map(|entry| entry.install_source())
                .unwrap_or_else(|| "unknown".to_string());
            let available = Manager::ALL
                .iter()
                .map(|manager| -> Result<(Manager, bool)> {
                    let observation = prober.observe(manager.executable()).with_context(|| {
                        format!("Failed to probe package manager {}", manager.executable())
                    })?;
                    Ok((*manager, observation.found))
                })
                .collect::<Result<HashMap<_, _>>>()?;
            let (merged, _) = intersect_requirements(&analysis.requirements);

            for mapping in &analysis.installs {
                if conflicted.contains(mapping.command.as_str()) {
                    continue;
                }
                let Some(requirement) = merged
                    .iter()
                    .find(|requirement| requirement.command == mapping.command)
                else {
                    continue;
                };
                let check = prober.check(requirement, &conflicts)?;
                if !matches!(
                    check.readiness,
                    Readiness::Missing | Readiness::Incompatible
                ) {
                    continue;
                }
                let is_available =
                    |manager: Manager| available.get(&manager).copied().unwrap_or(false);
                let Some(plan) = build_plan(&mapping.package, is_available)? else {
                    continue;
                };
                let retry_plan = build_retry_plan(&mapping.package, plan.manager, is_available)?;
                candidates.push(InstallCandidate {
                    command: mapping.command.clone(),
                    plan,
                    retry_plan,
                    declared: mapping.declared,
                    source: source.clone(),
                    evidence: mapping.evidence.clone(),
                });
            }
        }
        Ok(candidates)
    }

    pub fn fix_with<F>(
        &self,
        candidates: &[InstallCandidate],
        consent: Consent,
        trusted_source: &str,
        prober: &mut Prober,
        mut installer: F,
    ) -> Result<Vec<FixOutcome>>
    where
        F: FnMut(&InstallCandidate) -> Result<()>,
    {
        let mut outcomes = Vec::new();
        for candidate in candidates {
            let request = InstallRequest {
                plan: candidate.plan.clone(),
                declared: candidate.declared,
                source: candidate.source.clone(),
                retry: false,
            };
            if !may_install(&request, consent, trusted_source) {
                outcomes.push(FixOutcome {
                    command: candidate.command.clone(),
                    installed: false,
                    reason: Some(CONSENT_REQUIRED.to_string()),
                });
                continue;
            }
            match installer(candidate) {
                Ok(()) => {
                    prober.invalidate(&candidate.command);
                    outcomes.push(FixOutcome {
                        command: candidate.command.clone(),
                        installed: true,
                        reason: None,
                    });
                }
                Err(error) => outcomes.push(FixOutcome {
                    command: candidate.command.clone(),
                    installed: false,
                    reason: Some(format!("{error:#}")),
                }),
            }
        }
        Ok(outcomes)
    }

    pub fn execute_install(candidate: &InstallCandidate) -> Result<()> {
        let command = candidate.plan.display_command();
        let status = ProcessCommand::new(candidate.plan.manager.executable())
            .args(&candidate.plan.args)
            .status()
            .with_context(|| format!("Failed to run {command}"))?;
        if !status.success() {
            bail!("Installation command failed: {command}");
        }
        Ok(())
    }
}

/// Per-invocation dependency workflow: refreshed manifest plus one prober
/// cache shared by diagnostics and installation operations.
pub struct DependencySession {
    service: DependencyService,
    manifest: Manifest,
    prober: Prober,
}

impl DependencySession {
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Reload and refresh the manifest while retaining the prober cache.
    pub fn reload(&mut self) -> Result<()> {
        self.manifest = self.service.load_refreshed()?;
        Ok(())
    }

    pub fn report(&mut self, name: Option<&str>) -> Result<DoctorReport> {
        self.service
            .report_with(&mut self.prober, &self.manifest, name)
    }

    pub fn install_candidates(
        &mut self,
        names: Option<&[String]>,
    ) -> Result<Vec<InstallCandidate>> {
        self.service
            .install_candidates(&self.manifest, &mut self.prober, names)
    }

    pub fn fix_interactive<C, R>(
        &mut self,
        candidates: Vec<InstallCandidate>,
        confirm: C,
        on_outcome: R,
    ) -> Result<Vec<FixOutcome>>
    where
        C: FnMut(&InstallCandidate) -> Result<bool>,
        R: FnMut(&FixOutcome),
    {
        self.fix_interactive_with(
            candidates,
            confirm,
            on_outcome,
            DependencyService::execute_install,
        )
    }

    fn fix_interactive_with<C, R, F>(
        &mut self,
        candidates: Vec<InstallCandidate>,
        mut confirm: C,
        mut on_outcome: R,
        mut install: F,
    ) -> Result<Vec<FixOutcome>>
    where
        C: FnMut(&InstallCandidate) -> Result<bool>,
        R: FnMut(&FixOutcome),
        F: FnMut(&InstallCandidate) -> Result<()>,
    {
        let mut approved = Vec::new();
        for candidate in candidates {
            if confirm(&candidate)? {
                approved.push(candidate);
            }
        }
        if approved.is_empty() {
            return Ok(Vec::new());
        }
        let service = self.service.clone();
        let outcomes = service.fix_with(
            &approved,
            Consent::Interactive,
            "",
            &mut self.prober,
            &mut install,
        )?;
        let mut all = Vec::new();
        for (candidate, outcome) in approved.iter().zip(outcomes) {
            on_outcome(&outcome);
            all.push(outcome.clone());
            if outcome.installed {
                continue;
            }
            let Some(retry_plan) = candidate.retry_plan.clone() else {
                continue;
            };
            let retry = InstallCandidate {
                plan: retry_plan,
                ..candidate.clone()
            };
            if confirm(&retry)? {
                let retry_outcomes = service.fix_with(
                    &[retry],
                    Consent::Interactive,
                    "",
                    &mut self.prober,
                    &mut install,
                )?;
                for outcome in retry_outcomes {
                    on_outcome(&outcome);
                    all.push(outcome);
                }
            }
        }
        Ok(all)
    }

    pub fn fix_trusted<A>(
        &mut self,
        candidates: &[InstallCandidate],
        trusted_source: &str,
        mut announce: A,
    ) -> Result<Vec<FixOutcome>>
    where
        A: FnMut(&InstallCandidate),
    {
        for candidate in candidates {
            if candidate.declared && candidate.source == trusted_source {
                announce(candidate);
            }
        }
        self.service.fix_with(
            candidates,
            Consent::TrustedSource,
            trusted_source,
            &mut self.prober,
            DependencyService::execute_install,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::SkillEntry;
    use crate::core::spec::SkillFrontmatter;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use tempfile::TempDir;

    const DECLARED: &str = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    absent-tool >=2\n---\n";

    fn skill_in(temp: &TempDir, name: &str, content: &str) {
        let dir = temp.path().join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), content).unwrap();
    }

    fn executable_in(dir: &Path, name: &str) {
        let path = dir.join(name);
        fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&path, permissions).unwrap();
    }

    fn manifest_with(name: &str) -> Manifest {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            name,
            SkillEntry::new(
                "owner/repo",
                name,
                &SkillFrontmatter {
                    name: name.to_string(),
                    description: "demo".to_string(),
                    version: None,
                },
                "c",
                "r",
            ),
        );
        manifest
    }

    fn service(temp: &TempDir) -> DependencyService {
        DependencyService::with_manifest_path(
            temp.path().to_path_buf(),
            temp.path().join(".skills.json"),
        )
    }

    #[test]
    fn refresh_stores_analysis_for_a_skill() {
        let temp = TempDir::new().unwrap();
        skill_in(&temp, "demo", DECLARED);
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        assert!(manifest.analysis("demo").is_some());
    }

    #[test]
    fn refresh_reanalyzes_when_content_changes() {
        let temp = TempDir::new().unwrap();
        skill_in(&temp, "demo", DECLARED);
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let first = manifest.analysis("demo").unwrap().content_hash.clone();
        skill_in(
            &temp,
            "demo",
            "---\nname: demo\ndescription: changed\n---\n",
        );
        service.refresh(&mut manifest).unwrap();
        assert_ne!(manifest.analysis("demo").unwrap().content_hash, first);
    }

    #[test]
    fn report_marks_a_missing_command_as_a_violation() {
        let temp = TempDir::new().unwrap();
        skill_in(&temp, "demo", DECLARED);
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![]);
        let report = service.report_with(&mut prober, &manifest, None).unwrap();
        assert_eq!(report.skills[0].readiness, Readiness::Missing);
        assert_eq!(exit_code(&report), DOCTOR_VIOLATION);
    }

    #[test]
    fn report_returns_zero_when_version_is_unverifiable() {
        let temp = TempDir::new().unwrap();
        skill_in(&temp, "demo", DECLARED);
        executable_in(temp.path(), "absent-tool");
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let report = service.report_with(&mut prober, &manifest, None).unwrap();
        assert_eq!(report.skills[0].readiness, Readiness::Unknown);
        assert_eq!(exit_code(&report), DOCTOR_OK);
    }

    #[test]
    fn report_names_both_skills_in_a_conflict() {
        let temp = TempDir::new().unwrap();
        skill_in(
            &temp,
            "one",
            "---\nname: one\ndescription: d\nmetadata:\n  tome.requires: |\n    absent-tool >=22\n---\n",
        );
        skill_in(
            &temp,
            "two",
            "---\nname: two\ndescription: d\nmetadata:\n  tome.requires: |\n    absent-tool <20\n---\n",
        );
        let mut manifest = manifest_with("one");
        manifest.add_skill(
            "two",
            SkillEntry::new(
                "owner/repo",
                "two",
                &SkillFrontmatter {
                    name: "two".to_string(),
                    description: "d".to_string(),
                    version: None,
                },
                "c",
                "r",
            ),
        );
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![]);
        let report = service.report_with(&mut prober, &manifest, None).unwrap();
        assert_eq!(exit_code(&report), DOCTOR_VIOLATION);
        let sources = report.skills[0].conflicts[0].requirements.join(" ");
        assert!(sources.contains("one"), "sources: {sources}");
        assert!(sources.contains("two"), "sources: {sources}");
        assert!(sources.contains(">=22"), "sources: {sources}");
        assert!(sources.contains("<20"), "sources: {sources}");
    }

    #[test]
    fn report_detects_a_single_skill_conflict_with_constraints() {
        let temp = TempDir::new().unwrap();
        skill_in(
            &temp,
            "demo",
            "---\nname: demo\ndescription: d\nmetadata:\n  tome.requires: |\n    node >=22\n    node <20\n---\n",
        );
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![]);
        let report = service.report_with(&mut prober, &manifest, None).unwrap();
        assert_eq!(report.skills[0].readiness, Readiness::Conflict);
        assert_eq!(exit_code(&report), DOCTOR_VIOLATION);
        let sources = report.skills[0].conflicts[0].requirements.join(" ");
        assert!(sources.contains("demo"), "sources: {sources}");
        assert!(sources.contains("declared"), "sources: {sources}");
        assert!(sources.contains("node >=22"), "sources: {sources}");
        assert!(sources.contains("node <20"), "sources: {sources}");
    }

    #[test]
    fn install_candidates_mark_provenance() {
        let temp = TempDir::new().unwrap();
        skill_in(
            &temp,
            "declared",
            "---\nname: declared\ndescription: d\nmetadata:\n  tome.requires: |\n    absent-tool\n  tome.install.absent-tool: npm:some-package\n---\n",
        );
        skill_in(
            &temp,
            "inferred",
            "## Setup\n\n```bash\ncommand -v other-tool || npm install -g other-package\n```\n",
        );
        executable_in(temp.path(), "bun");
        executable_in(temp.path(), "npm");
        let mut manifest = manifest_with("declared");
        manifest.add_skill(
            "inferred",
            SkillEntry::new(
                "owner/repo",
                "inferred",
                &SkillFrontmatter {
                    name: "inferred".to_string(),
                    description: "d".to_string(),
                    version: None,
                },
                "c",
                "r",
            ),
        );
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let candidates = service
            .install_candidates(&manifest, &mut prober, None)
            .unwrap();
        let declared = candidates
            .iter()
            .find(|c| c.command == "absent-tool")
            .unwrap();
        assert!(declared.declared);
        assert_eq!(
            declared.retry_plan.as_ref().map(|plan| plan.manager),
            Some(Manager::Npm)
        );
        let inferred = candidates
            .iter()
            .find(|c| c.command == "other-tool")
            .unwrap();
        assert!(!inferred.declared);
    }

    #[test]
    fn install_candidates_block_conflicted_commands() {
        let temp = TempDir::new().unwrap();
        skill_in(
            &temp,
            "demo",
            "---\nname: demo\ndescription: d\nmetadata:\n  tome.requires: |\n    node >=22\n    node <20\n  tome.install.node: npm:some-package\n---\n",
        );
        executable_in(temp.path(), "bun");
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let candidates = service
            .install_candidates(&manifest, &mut prober, None)
            .unwrap();
        assert!(candidates.is_empty());
    }

    #[test]
    fn install_candidates_do_not_offer_unknown_readiness() {
        let temp = TempDir::new().unwrap();
        skill_in(
            &temp,
            "demo",
            "---\nname: demo\ndescription: d\nmetadata:\n  tome.requires: |\n    mystery-tool >=1\n  tome.install.mystery-tool: npm:some-package\n---\n",
        );
        executable_in(temp.path(), "mystery-tool");
        executable_in(temp.path(), "bun");
        let mut manifest = manifest_with("demo");
        let service = service(&temp);
        service.refresh(&mut manifest).unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let candidates = service
            .install_candidates(&manifest, &mut prober, None)
            .unwrap();
        assert!(candidates.is_empty());
    }

    #[test]
    fn fix_requires_matching_trust_for_declared_install() {
        let candidate = InstallCandidate {
            command: "absent-tool".to_string(),
            plan: InstallPlan {
                manager: crate::core::deps::install::Manager::Bun,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["add".into(), "-g".into(), "some-package".into()],
            },
            retry_plan: None,
            declared: true,
            source: "owner/repo".to_string(),
            evidence: "metadata".to_string(),
        };
        let temp = TempDir::new().unwrap();
        let service = service(&temp);
        let mut prober = Prober::with_paths(vec![]);
        let mut calls = 0;
        let installer = |_: &InstallCandidate| {
            calls += 1;
            Ok(())
        };
        let outcomes = service
            .fix_with(
                std::slice::from_ref(&candidate),
                Consent::TrustedSource,
                "other/repo",
                &mut prober,
                installer,
            )
            .unwrap();
        assert!(!outcomes[0].installed);
        assert_eq!(calls, 0);

        let mut calls = 0;
        let installer = |_: &InstallCandidate| {
            calls += 1;
            Ok(())
        };
        let outcomes = service
            .fix_with(
                &[candidate],
                Consent::TrustedSource,
                "owner/repo",
                &mut prober,
                installer,
            )
            .unwrap();
        assert!(outcomes[0].installed);
        assert_eq!(calls, 1);
    }

    #[test]
    fn fix_refuses_inferred_install_without_interactive_consent() {
        let candidate = InstallCandidate {
            command: "other-tool".to_string(),
            plan: InstallPlan {
                manager: crate::core::deps::install::Manager::Bun,
                ecosystem: "npm".to_string(),
                package: "other-package".to_string(),
                args: vec!["add".into(), "-g".into(), "other-package".into()],
            },
            retry_plan: None,
            declared: false,
            source: "owner/repo".to_string(),
            evidence: "Setup".to_string(),
        };
        let temp = TempDir::new().unwrap();
        let service = service(&temp);
        let mut prober = Prober::with_paths(vec![]);
        let mut calls = 0;
        let installer = |_: &InstallCandidate| {
            calls += 1;
            Ok(())
        };
        let outcomes = service
            .fix_with(
                &[candidate],
                Consent::TrustedSource,
                "owner/repo",
                &mut prober,
                installer,
            )
            .unwrap();
        assert!(!outcomes[0].installed);
        assert_eq!(calls, 0);
    }

    #[test]
    fn requirement_diff_reports_added_changed_and_removed() {
        let old = crate::core::deps::analyzer::analyze(
            "---\nname: d\ndescription: d\nmetadata:\n  tome.requires: |\n    node >=20\n    git\n---\n",
        )
        .unwrap();
        let new = crate::core::deps::analyzer::analyze(
            "---\nname: d\ndescription: d\nmetadata:\n  tome.requires: |\n    node >=22\n    ffmpeg\n---\n",
        )
        .unwrap();
        assert_eq!(
            requirement_diff(Some(&old), &new),
            vec![
                RequirementChange {
                    command: "ffmpeg".to_string(),
                    kind: ChangeKind::Added,
                    before: Vec::new(),
                    after: Vec::new(),
                },
                RequirementChange {
                    command: "git".to_string(),
                    kind: ChangeKind::Removed,
                    before: Vec::new(),
                    after: Vec::new(),
                },
                RequirementChange {
                    command: "node".to_string(),
                    kind: ChangeKind::Changed,
                    before: vec![">=20".to_string()],
                    after: vec![">=22".to_string()],
                },
            ]
        );
    }

    #[test]
    fn interactive_fix_requests_separate_consent_for_retry() {
        let temp = TempDir::new().unwrap();
        let service = service(&temp);
        let mut session = DependencySession {
            service,
            manifest: Manifest::new(),
            prober: Prober::with_paths(vec![]),
        };
        let manager = crate::core::deps::install::Manager::Bun;
        let retry_manager = crate::core::deps::install::Manager::Npm;
        let candidate = InstallCandidate {
            command: "absent-tool".to_string(),
            plan: InstallPlan {
                manager,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["add".into(), "-g".into(), "some-package".into()],
            },
            retry_plan: Some(InstallPlan {
                manager: retry_manager,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["install".into(), "-g".into(), "some-package".into()],
            }),
            declared: true,
            source: "owner/repo".to_string(),
            evidence: "metadata".to_string(),
        };
        let mut prompts = Vec::new();
        let mut reported = Vec::new();
        let outcomes = session
            .fix_interactive_with(
                vec![candidate],
                |prompt| {
                    prompts.push(prompt.plan.manager);
                    Ok(true)
                },
                |outcome| reported.push(outcome.clone()),
                |attempt| {
                    if attempt.plan.manager == manager {
                        bail!("bun failed")
                    }
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(prompts, vec![manager, retry_manager]);
        assert_eq!(outcomes.len(), 2);
        assert!(!outcomes[0].installed);
        assert!(
            outcomes[0]
                .reason
                .as_deref()
                .unwrap_or("")
                .contains("bun failed")
        );
        assert!(outcomes[1].installed);
        assert_eq!(reported.len(), 2);
    }

    #[test]
    fn fix_never_retries_a_failed_manager() {
        let candidate = InstallCandidate {
            command: "absent-tool".to_string(),
            plan: InstallPlan {
                manager: crate::core::deps::install::Manager::Bun,
                ecosystem: "npm".to_string(),
                package: "some-package".to_string(),
                args: vec!["add".into(), "-g".into(), "some-package".into()],
            },
            retry_plan: None,
            declared: true,
            source: "owner/repo".to_string(),
            evidence: "metadata".to_string(),
        };
        let temp = TempDir::new().unwrap();
        let service = service(&temp);
        let mut prober = Prober::with_paths(vec![]);
        let mut calls = 0;
        let installer = |_: &InstallCandidate| {
            calls += 1;
            bail!("manager failed")
        };
        let outcomes = service
            .fix_with(
                &[candidate],
                Consent::Interactive,
                "owner/repo",
                &mut prober,
                installer,
            )
            .unwrap();
        assert_eq!(calls, 1, "failed manager must not be retried");
        assert!(!outcomes[0].installed);
    }
}
