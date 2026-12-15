use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::process::Command as ProcessCommand;

use anyhow::{Context, Result, bail};

use crate::core::deps::analyzer::{SkillAnalysis, analyze, is_fresh};
use crate::core::deps::install::{
    Consent, InstallPlan, InstallRequest, Manager, build_plan, may_install,
};
use crate::core::deps::probe::{CommandCheck, Prober, Readiness};
use crate::core::deps::{Conflict, intersect_requirements};
use crate::core::manifest::Manifest;

pub const DOCTOR_OK: i32 = 0;
pub const DOCTOR_ERROR: i32 = 1;
pub const DOCTOR_VIOLATION: i32 = 2;

#[derive(Debug, Clone)]
pub struct InstallCandidate {
    pub command: String,
    pub plan: InstallPlan,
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
}

/// Compare stored requirement sets before and after a skill update.
pub fn requirement_diff(
    old: Option<&SkillAnalysis>,
    new: &SkillAnalysis,
) -> Vec<RequirementChange> {
    fn constraints(analysis: &SkillAnalysis) -> BTreeMap<String, Vec<String>> {
        analysis
            .requirements
            .iter()
            .map(|requirement| {
                (
                    requirement.command.clone(),
                    requirement
                        .constraints
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>(),
                )
            })
            .collect()
    }

    let before = old.map(constraints).unwrap_or_default();
    let after = constraints(new);
    let mut changes = Vec::new();
    for command in before
        .keys()
        .chain(after.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let kind = match (before.get(command), after.get(command)) {
            (None, Some(_)) => Some(ChangeKind::Added),
            (Some(_), None) => Some(ChangeKind::Removed),
            (Some(left), Some(right)) if left != right => Some(ChangeKind::Changed),
            _ => None,
        };
        if let Some(kind) = kind {
            changes.push(RequirementChange {
                command: command.clone(),
                kind,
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

/// Combines persisted analysis with live, per-invocation environment checks.
pub struct DependencyService {
    skills_dir: PathBuf,
    manifest_path: PathBuf,
}

impl DependencyService {
    pub fn with_manifest_path(skills_dir: PathBuf, manifest_path: PathBuf) -> Self {
        Self {
            skills_dir,
            manifest_path,
        }
    }

    pub fn load_manifest(&self) -> Result<Manifest> {
        Manifest::load(&self.manifest_path)
    }

    /// Analyze skills on first use and refresh when the contents or the
    /// analyzer version changed. Installations are never cloned or repeated.
    pub fn refresh(&self, manifest: &mut Manifest) -> Result<()> {
        for name in manifest.skill_names() {
            let path = self.skills_dir.join(&name).join("SKILL.md");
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

    pub fn report(&self, manifest: &Manifest) -> Result<DoctorReport> {
        let mut prober = Prober::new();
        self.report_with(&mut prober, manifest, None)
    }

    pub fn report_with(
        &self,
        prober: &mut Prober,
        manifest: &Manifest,
        name: Option<&str>,
    ) -> Result<DoctorReport> {
        let selected = |skill: &String| name.is_none_or(|wanted| wanted == skill);

        let mut annotated = Vec::new();
        for (skill, analysis) in &manifest.analysis {
            if !selected(skill) {
                continue;
            }
            for requirement in &analysis.requirements {
                annotated.push((
                    requirement.clone(),
                    format!("{skill}: declared or inferred"),
                ));
            }
        }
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

        let mut skills = Vec::new();
        for (skill, analysis) in &manifest.analysis {
            if !selected(skill) {
                continue;
            }
            let mut checks = Vec::new();
            for requirement in &analysis.requirements {
                checks.push(prober.check(requirement, &conflicts)?);
            }
            let readiness = if conflicts
                .iter()
                .any(|conflict| checks.iter().any(|check| check.command == conflict.command))
            {
                Readiness::Conflict
            } else {
                aggregate_readiness(&checks)
            };
            let conflicts = conflicts
                .iter()
                .filter(|conflict| checks.iter().any(|check| check.command == conflict.command))
                .cloned()
                .collect();
            skills.push(SkillReport {
                name: skill.clone(),
                readiness,
                checks,
                conflicts,
            });
        }
        skills.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(DoctorReport { skills })
    }

    pub fn install_candidates(
        &self,
        manifest: &Manifest,
        prober: &mut Prober,
        name: Option<&str>,
    ) -> Result<Vec<InstallCandidate>> {
        let managers = [
            Manager::Bun,
            Manager::Npm,
            Manager::Uv,
            Manager::Pipx,
            Manager::Cargo,
            Manager::Brew,
        ];
        let mut candidates = Vec::new();
        for (skill, analysis) in &manifest.analysis {
            if name.is_some_and(|wanted| wanted != skill) {
                continue;
            }
            let source = manifest
                .get_skill(skill)
                .map(|entry| entry.install_source())
                .unwrap_or_else(|| "unknown".to_string());
            let available = managers
                .iter()
                .map(|manager| {
                    let found = prober
                        .observe(manager.executable())
                        .map(|observation| observation.found)
                        .unwrap_or(false);
                    (*manager, found)
                })
                .collect::<HashMap<_, _>>();

            for mapping in &analysis.installs {
                let Some(requirement) = analysis
                    .requirements
                    .iter()
                    .find(|requirement| requirement.command == mapping.command)
                else {
                    continue;
                };
                let check = prober.check(requirement, &[])?;
                let needs_install = matches!(
                    check.readiness,
                    Readiness::Missing | Readiness::Incompatible | Readiness::Unknown
                );
                if !needs_install {
                    continue;
                }
                let Some(plan) = build_plan(&mapping.package, |manager| {
                    available.get(&manager).copied().unwrap_or(false)
                })?
                else {
                    continue;
                };
                candidates.push(InstallCandidate {
                    command: mapping.command.clone(),
                    plan,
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
                    reason: Some("consent required".to_string()),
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
        let inferred = candidates
            .iter()
            .find(|c| c.command == "other-tool")
            .unwrap();
        assert!(!inferred.declared);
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
                },
                RequirementChange {
                    command: "git".to_string(),
                    kind: ChangeKind::Removed,
                },
                RequirementChange {
                    command: "node".to_string(),
                    kind: ChangeKind::Changed,
                },
            ]
        );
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
