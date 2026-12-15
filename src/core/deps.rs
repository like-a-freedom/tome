pub mod analyzer;
pub mod discovery;
pub mod install;
pub mod probe;
pub mod version;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use version::{Version, VersionConstraint};

/// One required executable with all of its version constraints.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    pub command: String,
    pub constraints: Vec<VersionConstraint>,
}

impl Requirement {
    pub fn parse(text: &str) -> Result<Self> {
        let mut parts = text.split_whitespace();
        let command = parts
            .next()
            .with_context(|| format!("Empty dependency requirement: {text}"))?
            .to_string();
        if !is_safe_command(&command) {
            bail!("Unsafe dependency command: {command}");
        }
        let constraints = parts
            .map(VersionConstraint::parse)
            .collect::<Result<Vec<_>>>()
            .with_context(|| format!("Invalid constraint in requirement: {text}"))?;
        Ok(Self {
            command,
            constraints,
        })
    }
}

impl fmt::Display for Requirement {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.constraints.is_empty() {
            return write!(formatter, "{}", self.command);
        }
        let constraints = self
            .constraints
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" ");
        write!(formatter, "{} {}", self.command, constraints)
    }
}

fn is_safe_command(command: &str) -> bool {
    if command.is_empty() {
        return false;
    }
    let mut characters = command.chars();
    let Some(first) = characters.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() && first != '_' {
        return false;
    }
    characters.all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '+' | '@')
    })
}

/// An explicit mapping from a command to a package in an ecosystem.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PackageRef {
    pub ecosystem: String,
    pub package: String,
}

impl PackageRef {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let (ecosystem, package) = text
            .split_once(':')
            .with_context(|| format!("Install mapping must be 'ecosystem:package': {text}"))?;
        if ecosystem.is_empty()
            || !ecosystem.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
            })
        {
            bail!("Invalid package ecosystem: {ecosystem}");
        }
        if !is_safe_package(package) {
            bail!("Unsafe package identifier: {package}");
        }
        Ok(Self {
            ecosystem: ecosystem.to_string(),
            package: package.to_string(),
        })
    }
}

fn is_safe_package(package: &str) -> bool {
    if package.is_empty()
        || package.starts_with('.')
        || package.starts_with('/')
        || package.starts_with('-')
        || package.contains("..")
        || package.contains("://")
    {
        return false;
    }
    package.chars().all(|character| {
        character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '@' | '/' | '+')
    })
}

/// Two or more requirements for one command that no single version satisfies.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub command: String,
    pub requirements: Vec<String>,
}

/// Merge requirements on the same command. Compatible constraints are
/// combined; unsatisfiable sets are returned separately as conflicts.
pub fn intersect_requirements(requirements: &[Requirement]) -> (Vec<Requirement>, Vec<Conflict>) {
    let mut grouped: BTreeMap<String, Vec<&Requirement>> = BTreeMap::new();
    for requirement in requirements {
        grouped
            .entry(requirement.command.clone())
            .or_default()
            .push(requirement);
    }

    let mut merged = Vec::new();
    let mut conflicts = Vec::new();
    for (command, group) in grouped {
        let constraints = group
            .iter()
            .flat_map(|requirement| requirement.constraints.iter().cloned())
            .collect::<Vec<_>>();
        if is_satisfiable(&constraints) {
            merged.push(Requirement {
                command,
                constraints,
            });
        } else {
            conflicts.push(Conflict {
                command,
                requirements: group.iter().map(ToString::to_string).collect(),
            });
        }
    }
    (merged, conflicts)
}

/// A satisfiable set always has a witness at one of its own bounds. Numeric
/// version constraints are simple comparisons, so testing the zero version,
/// each bound and its successor covers every non-empty interval.
fn is_satisfiable(constraints: &[VersionConstraint]) -> bool {
    let mut candidates = vec![Version {
        components: vec![0],
    }];
    for constraint in constraints {
        candidates.push(constraint.version.clone());
        let mut successor = constraint.version.clone();
        if let Some(last) = successor.components.last_mut() {
            *last += 1;
        } else {
            successor.components.push(1);
        }
        candidates.push(successor);
    }
    candidates.iter().any(|candidate| {
        constraints
            .iter()
            .all(|constraint| constraint.is_satisfied_by(candidate))
    })
}

#[cfg(test)]
mod tests {
    use super::version::{Operator, Version, VersionConstraint};
    use super::*;

    #[test]
    fn version_parses_dotted_numbers() {
        let version = Version::parse("1.2.3").unwrap();
        assert_eq!(version.components, vec![1, 2, 3]);
    }

    #[test]
    fn version_parses_partial_version() {
        let version = Version::parse("22.12").unwrap();
        assert_eq!(version.components, vec![22, 12]);
    }

    #[test]
    fn version_rejects_non_numeric_components() {
        assert!(Version::parse("22.x").is_err());
    }

    #[test]
    fn partial_version_equals_zero_padded_version() {
        let partial = Version::parse("3.11").unwrap();
        let padded = Version::parse("3.11.0").unwrap();
        assert_eq!(partial, padded);
    }

    #[test]
    fn version_compares_component_wise() {
        let older = Version::parse("3.10.9").unwrap();
        let newer = Version::parse("3.11").unwrap();
        assert!(older < newer);
        assert!(newer > older);
    }

    #[test]
    fn operator_parses_all_supported_forms() {
        assert_eq!(Operator::parse("=").unwrap(), Operator::Eq);
        assert_eq!(Operator::parse("<").unwrap(), Operator::Lt);
        assert_eq!(Operator::parse("<=").unwrap(), Operator::Le);
        assert_eq!(Operator::parse(">").unwrap(), Operator::Gt);
        assert_eq!(Operator::parse(">=").unwrap(), Operator::Ge);
        assert!(Operator::parse("~=").is_err());
    }

    #[test]
    fn constraint_parses_operator_and_version() {
        let constraint = VersionConstraint::parse(">=22.12").unwrap();
        assert_eq!(constraint.op, Operator::Ge);
        assert_eq!(constraint.version, Version::parse("22.12").unwrap());
    }

    #[test]
    fn constraint_without_operator_defaults_to_equality() {
        let constraint = VersionConstraint::parse("2.60.0").unwrap();
        assert_eq!(constraint.op, Operator::Eq);
    }

    #[test]
    fn constraint_checks_satisfaction() {
        let installed = Version::parse("22.15.0").unwrap();
        assert!(
            VersionConstraint::parse(">=22.12")
                .unwrap()
                .is_satisfied_by(&installed)
        );
        assert!(
            !VersionConstraint::parse("<22")
                .unwrap()
                .is_satisfied_by(&installed)
        );
        assert!(
            VersionConstraint::parse("=22.15.0")
                .unwrap()
                .is_satisfied_by(&installed)
        );
    }

    #[test]
    fn package_ref_splits_ecosystem_and_package() {
        let package = PackageRef::parse("npm:@giftsofprometheus/cli").unwrap();
        assert_eq!(package.ecosystem, "npm");
        assert_eq!(package.package, "@giftsofprometheus/cli");
    }

    #[test]
    fn package_ref_rejects_urls_and_paths() {
        assert!(PackageRef::parse("npm:https://example.com/x.tgz").is_err());
        assert!(PackageRef::parse("npm:../local/path").is_err());
        assert!(PackageRef::parse("npm:/absolute/path").is_err());
    }

    #[test]
    fn package_ref_rejects_missing_ecosystem_or_package() {
        assert!(PackageRef::parse("npm:").is_err());
        assert!(PackageRef::parse("@scope/pkg").is_err());
    }

    #[test]
    fn requirement_parses_command_and_constraints() {
        let requirement = Requirement::parse("python >=3.11 <4").unwrap();
        assert_eq!(requirement.command, "python");
        assert_eq!(requirement.constraints.len(), 2);
        assert_eq!(requirement.constraints[0].op, Operator::Ge);
        assert_eq!(requirement.constraints[1].op, Operator::Lt);
    }

    #[test]
    fn requirement_without_constraints_is_valid() {
        let requirement = Requirement::parse("git").unwrap();
        assert_eq!(requirement.command, "git");
        assert!(requirement.constraints.is_empty());
    }

    #[test]
    fn requirement_rejects_unsafe_command_names() {
        assert!(Requirement::parse("node; rm -rf /").is_err());
        assert!(Requirement::parse("../../node").is_err());
    }

    #[test]
    fn intersect_combines_compatible_requirements() {
        let requirements = vec![
            Requirement::parse("node >=20").unwrap(),
            Requirement::parse("node <23").unwrap(),
        ];
        let (merged, conflicts) = intersect_requirements(&requirements);
        assert!(conflicts.is_empty());
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].command, "node");
        assert_eq!(merged[0].constraints.len(), 2);
    }

    #[test]
    fn intersect_reports_conflicting_requirements() {
        let requirements = vec![
            Requirement::parse("node >=22").unwrap(),
            Requirement::parse("node <20").unwrap(),
        ];
        let (merged, conflicts) = intersect_requirements(&requirements);
        assert!(merged.is_empty());
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].command, "node");
        assert_eq!(conflicts[0].requirements.len(), 2);
    }

    #[test]
    fn intersect_keeps_distinct_commands_separate() {
        let requirements = vec![
            Requirement::parse("node >=22").unwrap(),
            Requirement::parse("python >=3.11").unwrap(),
        ];
        let (merged, conflicts) = intersect_requirements(&requirements);
        assert!(conflicts.is_empty());
        assert_eq!(merged.len(), 2);
    }
}
