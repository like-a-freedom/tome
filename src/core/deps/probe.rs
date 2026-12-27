use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command as ProcessCommand;

use anyhow::Result;

use super::version::Version;
use super::{Conflict, Requirement};

const VERSION_ARGS: &[&str] = &["--version"];
const DASH_VERSION_ARGS: &[&str] = &["-version"];
#[cfg(unix)]
const EXECUTABLE_BITS: u32 = 0o111;

/// Readiness of one dependency, using the vocabulary from the specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Missing,
    Incompatible,
    Conflict,
    Unknown,
    None,
}

impl Readiness {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Missing => "missing",
            Self::Incompatible => "incompatible",
            Self::Conflict => "conflict",
            Self::Unknown => "unknown",
            Self::None => "—",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observation {
    pub found: bool,
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandCheck {
    pub command: String,
    pub readiness: Readiness,
    pub installed_version: Option<String>,
    pub constraints: Vec<String>,
    pub declared: bool,
}

/// What a tool must be invoked with to print its version. Unknown tools are
/// checked by PATH lookup alone.
pub fn version_probe_args(command: &str) -> Option<&'static [&'static str]> {
    match command {
        "ffmpeg" => Some(DASH_VERSION_ARGS),
        "node" | "python" | "python3" | "bun" | "npm" | "git" | "gh" | "cargo" | "uv" | "pipx"
        | "brew" => Some(VERSION_ARGS),
        _ => None,
    }
}

/// Extract the first dotted numeric version from command output.
pub fn extract_version(output: &str) -> Option<Version> {
    let bytes = output.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index].is_ascii_digit() {
            let start = index;
            while index < bytes.len() && (bytes[index].is_ascii_digit() || bytes[index] == b'.') {
                index += 1;
            }
            let candidate = output[start..index].trim_end_matches('.');
            if let Ok(version) = Version::parse(candidate) {
                return Some(version);
            }
        } else {
            index += 1;
        }
    }
    None
}

/// Turn one observation into readiness. Pure, so it is testable without a
/// terminal or any installed tools.
pub fn readiness_for(
    requirement: &Requirement,
    observation: &Observation,
    conflict: bool,
) -> Readiness {
    if conflict {
        return Readiness::Conflict;
    }
    if !observation.found {
        return Readiness::Missing;
    }
    if requirement.constraints.is_empty() {
        return Readiness::Ready;
    }
    let Some(text) = observation.version.as_deref() else {
        return Readiness::Unknown;
    };
    let Some(version) = extract_version(text) else {
        return Readiness::Unknown;
    };
    if requirement
        .constraints
        .iter()
        .all(|constraint| constraint.is_satisfied_by(&version))
    {
        Readiness::Ready
    } else {
        Readiness::Incompatible
    }
}

/// PATH scanner with a per-invocation cache. No environment state is kept
/// between invocations of a command.
#[derive(Debug, Clone)]
pub struct Prober {
    paths: Vec<PathBuf>,
    cache: HashMap<String, Observation>,
}

impl Prober {
    pub fn new() -> Self {
        let paths = std::env::var_os("PATH")
            .map_or_default(|value| std::env::split_paths(&value).collect());
        Self {
            paths,
            cache: HashMap::new(),
        }
    }

    pub fn with_paths(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            cache: HashMap::new(),
        }
    }

    pub fn set_paths(&mut self, paths: Vec<PathBuf>) {
        self.paths = paths;
    }

    pub fn invalidate(&mut self, command: &str) {
        self.cache.remove(command);
    }

    pub fn observe(&mut self, command: &str) -> Result<Observation> {
        if let Some(observation) = self.cache.get(command) {
            return Ok(observation.clone());
        }
        let observation = match find_in_path(command, &self.paths) {
            Some(executable) => Observation {
                found: true,
                version: probe_version(&executable, command),
            },
            None => Observation::default(),
        };
        self.cache.insert(command.to_string(), observation.clone());
        Ok(observation)
    }

    pub fn check(
        &mut self,
        requirement: &Requirement,
        conflicts: &[Conflict],
    ) -> Result<CommandCheck> {
        let observation = self.observe(&requirement.command)?;
        let is_conflict = conflicts
            .iter()
            .any(|conflict| conflict.command == requirement.command);
        Ok(CommandCheck {
            command: requirement.command.clone(),
            readiness: readiness_for(requirement, &observation, is_conflict),
            installed_version: observation.version,
            constraints: requirement
                .constraints
                .iter()
                .map(ToString::to_string)
                .collect(),
            declared: requirement.declared,
        })
    }
}

#[cfg(unix)]
fn is_executable_file(metadata: &std::fs::Metadata) -> bool {
    metadata.permissions().mode() & EXECUTABLE_BITS != 0
}

/// No permission-bit executability on this platform (e.g. Windows): a regular
/// file found in a PATH directory counts as executable.
#[cfg(not(unix))]
fn is_executable_file(_metadata: &std::fs::Metadata) -> bool {
    true
}

fn find_in_path(command: &str, paths: &[PathBuf]) -> Option<PathBuf> {
    for directory in paths {
        let candidate = directory.join(command);
        if let Ok(metadata) = std::fs::metadata(&candidate)
            && metadata.is_file()
            && is_executable_file(&metadata)
        {
            return Some(candidate);
        }
    }
    None
}

/// Probe failures are an unverifiable observation (`None`), not an execution
/// error: the command may exist but print no parsable version.
fn probe_version(executable: &Path, command: &str) -> Option<String> {
    let args = version_probe_args(command)?;
    let output = ProcessCommand::new(executable).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    extract_version(&text).map(|version| version.to_string())
}

impl Default for Prober {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    fn executable_in(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            let mut permissions = std::fs::metadata(&path).unwrap().permissions();
            permissions.set_mode(0o755);
            std::fs::set_permissions(&path, permissions).unwrap();
        }
        path
    }

    #[test]
    fn readiness_has_the_specification_strings() {
        assert_eq!(Readiness::Ready.as_str(), "ready");
        assert_eq!(Readiness::Missing.as_str(), "missing");
        assert_eq!(Readiness::Incompatible.as_str(), "incompatible");
        assert_eq!(Readiness::Conflict.as_str(), "conflict");
        assert_eq!(Readiness::Unknown.as_str(), "unknown");
        assert_eq!(Readiness::None.as_str(), "—");
    }

    #[test]
    fn path_lookup_finds_an_executable() {
        let temp = tempfile::TempDir::new().unwrap();
        executable_in(temp.path(), "mytool");
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let observation = prober.observe("mytool").unwrap();
        assert!(observation.found);
    }

    #[test]
    fn path_lookup_ignores_non_executable_files() {
        let temp = tempfile::TempDir::new().unwrap();
        std::fs::write(temp.path().join("mytool"), "not executable").unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        assert!(!prober.observe("mytool").unwrap().found);
    }

    #[test]
    fn path_lookup_misses_an_absent_command() {
        let temp = tempfile::TempDir::new().unwrap();
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        assert!(!prober.observe("absent-tool").unwrap().found);
    }

    #[test]
    fn extract_version_handles_prefixes_and_words() {
        assert_eq!(
            extract_version("v22.15.0"),
            Some(Version::parse("22.15.0").unwrap())
        );
        assert_eq!(
            extract_version("git version 2.60.0"),
            Some(Version::parse("2.60.0").unwrap())
        );
        assert_eq!(extract_version("no version here"), None);
    }

    #[test]
    fn version_probe_args_cover_known_tools() {
        assert!(version_probe_args("node").is_some());
        assert!(version_probe_args("python3").is_some());
        assert!(version_probe_args("ffmpeg").is_some());
        assert!(version_probe_args("mystery-tool").is_none());
    }

    #[test]
    fn readiness_is_missing_when_command_is_absent() {
        let requirement = Requirement::parse("node >=22").unwrap();
        assert_eq!(
            readiness_for(&requirement, &Observation::default(), false),
            Readiness::Missing
        );
    }

    #[test]
    fn readiness_is_ready_without_constraints_when_found() {
        let requirement = Requirement::parse("git").unwrap();
        let observation = Observation {
            found: true,
            version: None,
        };
        assert_eq!(
            readiness_for(&requirement, &observation, false),
            Readiness::Ready
        );
    }

    #[test]
    fn readiness_is_ready_when_version_satisfies() {
        let requirement = Requirement::parse("node >=22.12").unwrap();
        let observation = Observation {
            found: true,
            version: Some("v22.15.0".to_string()),
        };
        assert_eq!(
            readiness_for(&requirement, &observation, false),
            Readiness::Ready
        );
    }

    #[test]
    fn readiness_is_incompatible_when_version_is_outside_range() {
        let requirement = Requirement::parse("node >=22.12").unwrap();
        let observation = Observation {
            found: true,
            version: Some("v20.11.0".to_string()),
        };
        assert_eq!(
            readiness_for(&requirement, &observation, false),
            Readiness::Incompatible
        );
    }

    #[test]
    fn readiness_is_unknown_when_version_cannot_be_verified() {
        let requirement = Requirement::parse("mystery-tool >=2").unwrap();
        let observation = Observation {
            found: true,
            version: None,
        };
        assert_eq!(
            readiness_for(&requirement, &observation, false),
            Readiness::Unknown
        );
    }

    #[test]
    fn readiness_is_conflict_when_requirements_conflict() {
        let requirement = Requirement::parse("node >=22").unwrap();
        let observation = Observation {
            found: true,
            version: Some("22.15.0".to_string()),
        };
        assert_eq!(
            readiness_for(&requirement, &observation, true),
            Readiness::Conflict
        );
    }

    #[test]
    fn check_reports_command_and_installed_version() {
        let requirement = Requirement::parse("node >=22").unwrap();
        let temp = tempfile::TempDir::new().unwrap();
        executable_in(temp.path(), "node");
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        let check = prober.check(&requirement, &[]).unwrap();
        assert_eq!(check.command, "node");
        assert_eq!(check.constraints, vec![">=22"]);
        assert_eq!(check.readiness, Readiness::Unknown);
    }

    #[test]
    fn checks_are_cached_until_invalidated() {
        let temp = tempfile::TempDir::new().unwrap();
        executable_in(temp.path(), "tool");
        let mut prober = Prober::with_paths(vec![temp.path().to_path_buf()]);
        assert!(prober.observe("tool").unwrap().found);
        prober.set_paths(vec![]);
        assert!(prober.observe("tool").unwrap().found);
        prober.invalidate("tool");
        assert!(!prober.observe("tool").unwrap().found);
    }
}
