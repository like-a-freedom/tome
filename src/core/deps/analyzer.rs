use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::discovery;
use super::{Conflict, PackageRef, Requirement, intersect_requirements};
use crate::core::spec::parse_declarations;

pub const ANALYZER_VERSION: u32 = 1;

/// A command mapped to a package, with the evidence that established it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct InstallMapping {
    pub command: String,
    pub package: PackageRef,
    pub declared: bool,
    pub evidence: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SkillAnalysis {
    pub requirements: Vec<Requirement>,
    pub conflicts: Vec<Conflict>,
    pub installs: Vec<InstallMapping>,
    pub content_hash: String,
    pub analyzer_version: u32,
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub fn content_hash(content: &str) -> String {
    let mut hash = FNV_OFFSET_BASIS;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    format!("{hash:016x}")
}

/// Analyze SKILL.md text using declarations first and deterministic inference
/// as a fallback. No model, network or shell execution.
pub fn analyze(content: &str) -> Result<SkillAnalysis> {
    let declarations = parse_declarations(content)?;
    let body = content.splitn(3, "---").nth(2).unwrap_or(content);
    let discovered = discovery::discover(body)?;

    let mut annotated = Vec::new();
    for requirement in declarations.requirements {
        annotated.push((requirement, "declaration".to_string()));
    }
    for requirement in discovered.requirements {
        annotated.push((requirement, "inferred".to_string()));
    }

    let requirements = annotated
        .iter()
        .map(|(requirement, _)| requirement.clone())
        .collect::<Vec<_>>();
    let (merged, mut conflicts) = intersect_requirements(&requirements);
    for conflict in &mut conflicts {
        conflict.requirements = annotated
            .iter()
            .filter(|(requirement, _)| requirement.command == conflict.command)
            .map(|(_, source)| source.clone())
            .collect();
    }

    let mut installs = Vec::new();
    for (command, package) in declarations.install {
        installs.push(InstallMapping {
            command,
            package,
            declared: true,
            evidence: "metadata".to_string(),
        });
    }
    for mapping in discovered.installs {
        if installs
            .iter()
            .any(|existing| existing.command == mapping.command)
        {
            continue;
        }
        installs.push(InstallMapping {
            command: mapping.command,
            package: mapping.package,
            declared: false,
            evidence: mapping.evidence,
        });
    }

    Ok(SkillAnalysis {
        requirements: merged,
        conflicts,
        installs,
        content_hash: content_hash(content),
        analyzer_version: ANALYZER_VERSION,
    })
}

/// Stored analysis is reused only for identical text and analyzer version.
pub fn is_fresh(analysis: &SkillAnalysis, content: &str) -> bool {
    analysis.analyzer_version == ANALYZER_VERSION && analysis.content_hash == content_hash(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECLARED: &str = r#"---
name: demo
description: demo
metadata:
  tome.requires: |
    node >=22
  tome.install.giftsofprometheus: npm:@giftsofprometheus/cli
---

## Setup

Requires git >=2.
"#;

    #[test]
    fn analysis_combines_declared_and_inferred_requirements() {
        let analysis = analyze(DECLARED).unwrap();
        let commands = analysis
            .requirements
            .iter()
            .map(|requirement| requirement.command.as_str())
            .collect::<Vec<_>>();
        assert!(commands.contains(&"node"));
        assert!(commands.contains(&"git"));
    }

    #[test]
    fn analysis_records_declared_and_inferred_installs() {
        let content =
            format!("{DECLARED}\n```bash\ncommand -v ffmpeg || brew install ffmpeg\n```\n");
        let analysis = analyze(&content).unwrap();
        let declared = analysis
            .installs
            .iter()
            .find(|mapping| mapping.command == "giftsofprometheus")
            .unwrap();
        assert!(declared.declared);
        assert_eq!(declared.package.ecosystem, "npm");
        let inferred = analysis
            .installs
            .iter()
            .find(|mapping| mapping.command == "ffmpeg")
            .unwrap();
        assert!(!inferred.declared);
        assert_eq!(inferred.package.ecosystem, "brew");
    }

    #[test]
    fn analysis_reports_both_sources_of_a_conflict() {
        let content = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    node >=22\n---\n\nRequires node <20.\n";
        let analysis = analyze(content).unwrap();
        assert_eq!(analysis.conflicts.len(), 1);
        assert_eq!(analysis.conflicts[0].command, "node");
        assert!(
            analysis.conflicts[0]
                .requirements
                .iter()
                .any(|s| s.contains("declaration"))
        );
        assert!(
            analysis.conflicts[0]
                .requirements
                .iter()
                .any(|s| s.contains("inferred"))
        );
    }

    #[test]
    fn conflicted_command_is_not_in_merged_requirements() {
        let content = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    node >=22\n---\n\nRequires node <20.\n";
        let analysis = analyze(content).unwrap();
        assert!(!analysis.requirements.iter().any(|r| r.command == "node"));
    }

    #[test]
    fn content_hash_is_stable_and_changes_with_content() {
        let first = content_hash("alpha");
        assert_eq!(first, content_hash("alpha"));
        assert_ne!(first, content_hash("beta"));
    }

    #[test]
    fn analysis_is_fresh_only_for_identical_content() {
        let analysis = analyze(DECLARED).unwrap();
        assert!(is_fresh(&analysis, DECLARED));
        assert!(!is_fresh(&analysis, "different content"));
    }

    #[test]
    fn analyzer_version_invalidates_stored_analysis() {
        let mut analysis = analyze(DECLARED).unwrap();
        analysis.analyzer_version = ANALYZER_VERSION + 1;
        assert!(!is_fresh(&analysis, DECLARED));
    }

    #[test]
    fn analysis_of_plain_skill_has_no_requirements() {
        let analysis = analyze("---\nname: plain\ndescription: demo\n---\n\nBody.").unwrap();
        assert!(analysis.requirements.is_empty());
        assert!(analysis.conflicts.is_empty());
        assert!(analysis.installs.is_empty());
    }
}
