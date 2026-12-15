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
    /// True when the author declared this requirement; false when inferred.
    #[serde(default)]
    pub declared: bool,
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
            declared: false,
        })
    }

    pub fn provenance(&self) -> &'static str {
        if self.declared {
            "declared"
        } else {
            "inferred"
        }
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

pub(crate) fn is_safe_command(command: &str) -> bool {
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
                declared: group.iter().any(|requirement| requirement.declared),
            });
        } else {
            conflicts.push(Conflict {
                command,
                requirements: group
                    .iter()
                    .map(|requirement| format!("{}: {requirement}", requirement.provenance()))
                    .collect(),
            });
        }
    }
    (merged, conflicts)
}

fn satisfies_all(candidate: &Version, constraints: &[VersionConstraint]) -> bool {
    constraints
        .iter()
        .all(|constraint| constraint.is_satisfied_by(candidate))
}

/// Version tuples are densely ordered: between any two distinct versions there
/// is always another version (append components). Satisfiability therefore
/// reduces to an explicit equality value or a non-empty lower/upper interval.
fn is_satisfiable(constraints: &[VersionConstraint]) -> bool {
    use version::Operator;
    let equality = constraints
        .iter()
        .find(|constraint| constraint.op == Operator::Eq);
    if let Some(equality) = equality {
        return satisfies_all(&equality.version, constraints);
    }

    let mut lower: Option<(Version, bool)> = None; // (version, inclusive)
    let mut upper: Option<(Version, bool)> = None;
    for constraint in constraints {
        match constraint.op {
            Operator::Eq => unreachable!("equality handled above"),
            Operator::Gt | Operator::Ge => {
                let inclusive = constraint.op == Operator::Ge;
                lower = match lower {
                    None => Some((constraint.version.clone(), inclusive)),
                    Some((current, current_inclusive)) => {
                        match constraint.version.compare(&current) {
                            std::cmp::Ordering::Greater => {
                                Some((constraint.version.clone(), inclusive))
                            }
                            std::cmp::Ordering::Equal => {
                                Some((current, current_inclusive && inclusive))
                            }
                            std::cmp::Ordering::Less => Some((current, current_inclusive)),
                        }
                    }
                };
            }
            Operator::Lt | Operator::Le => {
                let inclusive = constraint.op == Operator::Le;
                upper = match upper {
                    None => Some((constraint.version.clone(), inclusive)),
                    Some((current, current_inclusive)) => {
                        match constraint.version.compare(&current) {
                            std::cmp::Ordering::Less => {
                                Some((constraint.version.clone(), inclusive))
                            }
                            std::cmp::Ordering::Equal => {
                                Some((current, current_inclusive && inclusive))
                            }
                            std::cmp::Ordering::Greater => Some((current, current_inclusive)),
                        }
                    }
                };
            }
        }
    }

    match (lower, upper) {
        (None, None) => true,
        (Some(_), None) => true,
        (None, Some(_)) => satisfies_all(
            &Version {
                components: vec![0],
            },
            constraints,
        ),
        (Some((lower_version, lower_inclusive)), Some((upper_version, upper_inclusive))) => {
            match lower_version.compare(&upper_version) {
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Equal => lower_inclusive && upper_inclusive,
                std::cmp::Ordering::Greater => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::version::Operator;
    use super::*;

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

    #[test]
    fn intersect_conflict_sources_keep_provenance_and_constraints() {
        let mut first = Requirement::parse("node >=22").unwrap();
        first.declared = true;
        let second = Requirement::parse("node <20").unwrap();
        let (_, conflicts) = intersect_requirements(&[first, second]);
        assert_eq!(conflicts[0].requirements.len(), 2);
        assert!(conflicts[0].requirements[0].contains("declared"));
        assert!(conflicts[0].requirements[0].contains("node >=22"));
        assert!(conflicts[0].requirements[1].contains("inferred"));
        assert!(conflicts[0].requirements[1].contains("node <20"));
    }

    #[test]
    fn satisfiable_interval_accepts_versions_between_bounds() {
        let requirements = vec![
            Requirement::parse("node >1.2").unwrap(),
            Requirement::parse("node <1.3").unwrap(),
        ];
        let (merged, conflicts) = intersect_requirements(&requirements);
        assert!(conflicts.is_empty());
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn equality_bounds_require_satisfaction_of_all_constraints() {
        let compatible = vec![
            Requirement::parse("node =22").unwrap(),
            Requirement::parse("node >=22").unwrap(),
            Requirement::parse("node <23").unwrap(),
        ];
        assert!(intersect_requirements(&compatible).1.is_empty());

        let incompatible = vec![
            Requirement::parse("node =22").unwrap(),
            Requirement::parse("node >=23").unwrap(),
        ];
        let (merged, conflicts) = intersect_requirements(&incompatible);
        assert!(merged.is_empty());
        assert_eq!(conflicts.len(), 1);
    }

    #[test]
    fn equal_interval_bounds_depend_on_inclusivity() {
        let inclusive = vec![
            Requirement::parse("node >=1.2").unwrap(),
            Requirement::parse("node <=1.2").unwrap(),
        ];
        assert!(intersect_requirements(&inclusive).1.is_empty());

        let strict = vec![
            Requirement::parse("node >1.2").unwrap(),
            Requirement::parse("node <=1.2").unwrap(),
        ];
        assert_eq!(intersect_requirements(&strict).1.len(), 1);
    }

    #[test]
    fn upper_bounds_below_zero_are_unsatisfiable() {
        let requirements = vec![Requirement::parse("node <0").unwrap()];
        assert_eq!(intersect_requirements(&requirements).1.len(), 1);
    }

    #[test]
    fn strict_lower_bound_without_upper_bound_is_satisfiable() {
        let requirements = vec![Requirement::parse("node >0").unwrap()];
        assert!(intersect_requirements(&requirements).1.is_empty());
    }
}
