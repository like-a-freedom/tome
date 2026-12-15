use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use super::discovery;
use super::{Conflict, PackageRef, Requirement, intersect_requirements};
use crate::core::spec::{parse_declarations, split_frontmatter};

pub const ANALYZER_VERSION: u32 = 2;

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
    /// All effective requirements for this skill, preserving provenance and
    /// conflicting constraints so reports can list every source.
    pub requirements: Vec<Requirement>,
    pub conflicts: Vec<Conflict>,
    pub installs: Vec<InstallMapping>,
    #[serde(default)]
    pub hints: Vec<String>,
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
    let body = split_frontmatter(content)
        .map(|(_, body)| body)
        .unwrap_or(content);
    let discovered = discovery::discover(body)?;

    let declared_commands = declarations
        .requirements
        .iter()
        .map(|requirement| requirement.command.clone())
        .collect::<HashSet<_>>();
    let mut requirements = declarations.requirements;
    for requirement in discovered.requirements {
        if declared_commands.contains(&requirement.command) {
            continue;
        }
        if !requirements.contains(&requirement) {
            requirements.push(requirement);
        }
    }
    let (_, conflicts) = intersect_requirements(&requirements);

    let mut hints = declarations.hints;
    for hint in discovered.hints {
        if !hints.contains(&hint) {
            hints.push(hint);
        }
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
        requirements,
        conflicts,
        installs,
        hints,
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
        let node = analysis
            .requirements
            .iter()
            .find(|requirement| requirement.command == "node")
            .unwrap();
        assert!(node.declared);
        let git = analysis
            .requirements
            .iter()
            .find(|requirement| requirement.command == "git")
            .unwrap();
        assert!(!git.declared);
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
    fn declarations_override_inferred_requirements_for_the_same_command() {
        let content = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    node >=22\n---\n\nRequires node <20.\n";
        let analysis = analyze(content).unwrap();
        assert!(analysis.conflicts.is_empty());
        let nodes = analysis
            .requirements
            .iter()
            .filter(|requirement| requirement.command == "node")
            .collect::<Vec<_>>();
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].declared);
        assert_eq!(nodes[0].constraints.len(), 1);
    }

    #[test]
    fn single_skill_conflict_keeps_both_sources_and_constraints() {
        let content = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.requires: |\n    node >=22\n    node <20\n---\n";
        let analysis = analyze(content).unwrap();
        assert_eq!(analysis.conflicts.len(), 1);
        assert_eq!(analysis.conflicts[0].command, "node");
        assert!(
            analysis.conflicts[0]
                .requirements
                .iter()
                .any(|source| source.contains("declared") && source.contains("node >=22"))
        );
        assert!(
            analysis.conflicts[0]
                .requirements
                .iter()
                .any(|source| source.contains("declared") && source.contains("node <20"))
        );
    }

    #[test]
    fn analysis_stores_incidental_mentions_as_hints_only() {
        let content = "---\nname: demo\ndescription: demo\ncompatibility: node 20+\n---\n\nOlder examples used node >=14.\n";
        let analysis = analyze(content).unwrap();
        assert!(
            !analysis
                .requirements
                .iter()
                .any(|requirement| requirement.command == "node")
        );
        assert!(analysis.hints.iter().any(|hint| hint == "node 20+"));
        assert!(analysis.hints.iter().any(|hint| hint.contains("node >=14")));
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
