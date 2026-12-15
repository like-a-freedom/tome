use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::fmt;

/// A numeric version such as `1.2.3` or a partial version such as `22.12`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Version {
    pub components: Vec<u64>,
}

impl Version {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        if text.is_empty() {
            bail!("Version must not be empty");
        }
        let components = text
            .split('.')
            .map(|part| {
                part.parse::<u64>()
                    .with_context(|| format!("Invalid version component: {part}"))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { components })
    }

    /// Compare component-wise, treating missing trailing components as zero.
    pub fn compare(&self, other: &Self) -> Ordering {
        let length = self.components.len().max(other.components.len());
        for index in 0..length {
            let left = self.components.get(index).copied().unwrap_or(0);
            let right = other.components.get(index).copied().unwrap_or(0);
            match left.cmp(&right) {
                Ordering::Equal => continue,
                ordering => return ordering,
            }
        }
        Ordering::Equal
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.compare(other) == Ordering::Equal
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(Ord::cmp(self, other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.compare(other)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parts = self
            .components
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(".");
        write!(formatter, "{parts}")
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

impl Operator {
    pub fn parse(text: &str) -> Result<Self> {
        match text.trim() {
            "=" => Ok(Self::Eq),
            "<" => Ok(Self::Lt),
            "<=" => Ok(Self::Le),
            ">" => Ok(Self::Gt),
            ">=" => Ok(Self::Ge),
            other => bail!("Unsupported version operator: {other}"),
        }
    }
}

impl fmt::Display for Operator {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let symbol = match self {
            Self::Eq => "=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
        };
        write!(formatter, "{symbol}")
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct VersionConstraint {
    pub op: Operator,
    pub version: Version,
}

impl VersionConstraint {
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        for symbol in [">=", "<=", "=", ">", "<"] {
            if let Some(rest) = text.strip_prefix(symbol) {
                return Ok(Self {
                    op: Operator::parse(symbol)?,
                    version: Version::parse(rest)?,
                });
            }
        }
        Ok(Self {
            op: Operator::Eq,
            version: Version::parse(text)?,
        })
    }

    pub fn is_satisfied_by(&self, version: &Version) -> bool {
        match self.op {
            Operator::Eq => version.compare(&self.version) == Ordering::Equal,
            Operator::Lt => version < &self.version,
            Operator::Le => version <= &self.version,
            Operator::Gt => version > &self.version,
            Operator::Ge => version >= &self.version,
        }
    }
}

impl fmt::Display for VersionConstraint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{}", self.op, self.version)
    }
}

#[cfg(test)]
mod tests {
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
}
