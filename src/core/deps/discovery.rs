use anyhow::Result;

use super::version::VersionConstraint;
use super::{PackageRef, Requirement};

const KNOWN_COMMANDS: &[&str] = &[
    "node", "python", "python3", "bun", "npm", "git", "ffmpeg", "gh", "cargo", "uv", "pipx", "brew",
];

/// A command linked to a package by a check and install instruction in the
/// same setup block. This is an inferred mapping, never an author declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InferredInstall {
    pub command: String,
    pub package: PackageRef,
    pub evidence: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Discovery {
    pub requirements: Vec<Requirement>,
    pub installs: Vec<InferredInstall>,
    pub hints: Vec<String>,
}

const SETUP_HEADINGS: &[&str] = &[
    "setup",
    "install",
    "requirement",
    "prerequisite",
    "dependenc",
    "quick start",
    "getting started",
];

const SETUP_PROSE_PREFIXES: &[&str] = &[
    "requires ",
    "require ",
    "requires:",
    "require:",
    "needs ",
    "needed:",
    "must have ",
    "prerequisite",
];

struct DiscoveryBlock {
    setup: bool,
    lines: Vec<String>,
}

fn is_setup_heading(line: &str) -> bool {
    let heading = line
        .trim_start()
        .trim_start_matches('#')
        .trim()
        .to_ascii_lowercase();
    SETUP_HEADINGS
        .iter()
        .any(|keyword| heading.contains(keyword))
}

fn is_setup_prose(line: &str) -> bool {
    let lower = line.trim_start().to_ascii_lowercase();
    SETUP_PROSE_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Deterministically extract setup requirements and check/install mappings
/// from the markdown body of a SKILL.md. No model, network or shell execution.
pub fn discover(body: &str) -> Result<Discovery> {
    let mut discovery = Discovery::default();

    for block in blocks(body) {
        for line in &block.lines {
            let recognized = block.setup || is_setup_prose(line);
            if recognized {
                for requirement in version_requirements(line) {
                    add_requirement(&mut discovery, requirement);
                }
            } else if !version_requirements(line).is_empty() || mentions_known_command(line) {
                add_hint(&mut discovery, line);
            }
        }
        if !block.setup {
            continue;
        }

        let mut checks = Vec::new();
        let mut installs = Vec::new();
        for line in &block.lines {
            let tokens = clean_tokens(line);
            checks.extend(command_checks(&tokens));
            installs.extend(install_commands(&tokens));
        }

        for command in &checks {
            if let Ok(requirement) = Requirement::parse(command) {
                add_requirement(&mut discovery, requirement);
            }
        }

        // A package can only be linked when one check and one install appear
        // in the same block. Ambiguous blocks still permit checking commands.
        if checks.len() == 1 && installs.len() == 1 {
            discovery.installs.push(InferredInstall {
                command: checks[0].clone(),
                package: installs[0].clone(),
                evidence: block.lines.join("\n"),
            });
        }
    }

    Ok(discovery)
}

fn add_requirement(discovery: &mut Discovery, requirement: Requirement) {
    if !discovery.requirements.contains(&requirement) {
        discovery.requirements.push(requirement);
    }
}

fn add_hint(discovery: &mut Discovery, line: &str) {
    let hint = line.trim().to_string();
    if !hint.is_empty() && !discovery.hints.contains(&hint) {
        discovery.hints.push(hint);
    }
}

fn mentions_known_command(line: &str) -> bool {
    clean_tokens(line)
        .iter()
        .any(|token| normalize_command(token).is_some())
}

/// Fenced code blocks and prose paragraphs, each kept as one setup block with
/// the setup-section context in which it appeared.
fn blocks(body: &str) -> Vec<DiscoveryBlock> {
    let mut result = Vec::new();
    let mut current = Vec::new();
    let mut current_setup = false;
    let mut setup_section = false;
    let mut in_fence = false;
    let flush = |result: &mut Vec<DiscoveryBlock>, current: &mut Vec<String>, setup: bool| {
        if !current.is_empty() {
            result.push(DiscoveryBlock {
                setup,
                lines: std::mem::take(current),
            });
        }
    };
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            if in_fence {
                flush(&mut result, &mut current, current_setup);
            } else {
                flush(&mut result, &mut current, current_setup);
                current_setup = setup_section;
            }
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            current.push(line.to_string());
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut result, &mut current, current_setup);
            continue;
        }
        if trimmed.starts_with('#') {
            flush(&mut result, &mut current, current_setup);
            setup_section = is_setup_heading(line);
            current_setup = setup_section;
            continue;
        }
        if current.is_empty() {
            current_setup = setup_section || is_setup_prose(line);
        }
        current.push(line.to_string());
    }
    flush(&mut result, &mut current, current_setup);
    result
}

fn clean_tokens(line: &str) -> Vec<String> {
    line.split_whitespace()
        .map(|token| {
            token
                .trim_matches(|character| matches!(character, '`' | '\'' | '"' | '(' | ')'))
                .to_string()
        })
        .filter(|token| !token.is_empty())
        .collect()
}

fn version_requirements(line: &str) -> Vec<Requirement> {
    let tokens = clean_tokens(line);
    let mut result = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let Some(command) = normalize_command(token) else {
            continue;
        };
        let mut constraints = Vec::new();
        for candidate in tokens.iter().skip(index + 1) {
            let candidate = candidate.trim_end_matches(|character: char| {
                matches!(character, '.' | ',' | ';' | ':' | '`' | ')')
            });
            let Ok(constraint) = VersionConstraint::parse(candidate) else {
                break;
            };
            constraints.push(constraint);
        }
        if !constraints.is_empty()
            && let Ok(mut requirement) = Requirement::parse(&command)
        {
            requirement.constraints = constraints;
            result.push(requirement);
        }
    }
    result
}

fn normalize_command(token: &str) -> Option<String> {
    let trimmed = token
        .trim_matches(|character: char| matches!(character, '`' | '(' | ')' | ',' | '.' | ':'));
    let lowered = trimmed.to_ascii_lowercase();
    let command = if lowered == "node.js" {
        "node"
    } else {
        lowered.as_str()
    };
    KNOWN_COMMANDS
        .contains(&command)
        .then(|| command.to_string())
}

fn command_checks(tokens: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for index in 0..tokens.len() {
        let is_check = tokens[index].eq_ignore_ascii_case("which")
            || (tokens[index].eq_ignore_ascii_case("command")
                && tokens.get(index + 1).is_some_and(|next| next == "-v"));
        if !is_check {
            continue;
        }
        let offset = if tokens[index].eq_ignore_ascii_case("which") {
            1
        } else {
            2
        };
        if let Some(command) = tokens.get(index + offset) {
            if command.contains('=') || command.contains(';') {
                continue;
            }
            result.push(command.clone());
        }
    }
    result
}

fn install_commands(tokens: &[String]) -> Vec<PackageRef> {
    const PATTERNS: &[(&[&str], &str)] = &[
        (&["npm", "install", "-g"], "npm"),
        (&["npm", "i", "-g"], "npm"),
        (&["bun", "add", "-g"], "npm"),
        (&["bun", "install", "-g"], "npm"),
        (&["brew", "install"], "brew"),
        (&["pipx", "install"], "python"),
        (&["uv", "tool", "install"], "python"),
        (&["cargo", "install"], "crates"),
    ];
    let lowered = tokens
        .iter()
        .map(|token| token.to_ascii_lowercase())
        .collect::<Vec<_>>();
    let mut result = Vec::new();
    for (pattern, ecosystem) in PATTERNS {
        for index in 0..lowered.len().saturating_sub(pattern.len()) {
            let matches = lowered[index..index + pattern.len()]
                .iter()
                .zip(pattern.iter())
                .all(|(actual, expected)| actual.as_str() == *expected);
            if !matches {
                continue;
            }
            let Some(package) = tokens.get(index + pattern.len()) else {
                continue;
            };
            let package = package.trim_end_matches(|character: char| {
                matches!(character, '.' | ',' | ';' | ':' | '`')
            });
            let text = format!("{ecosystem}:{package}");
            if let Ok(reference) = PackageRef::parse(&text) {
                result.push(reference);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_version_requirement_from_setup_prose() {
        let body = "## Setup\n\nRequires Node.js >=22.12 to run.\n";
        let discovery = discover(body).unwrap();
        assert_eq!(discovery.requirements.len(), 1);
        assert_eq!(discovery.requirements[0].command, "node");
        assert_eq!(discovery.requirements[0].constraints.len(), 1);
    }

    #[test]
    fn discovers_multiple_constraints_from_one_line() {
        let body = "## Setup\n\nUse python >=3.11 <4 for this skill.\n";
        let discovery = discover(body).unwrap();
        assert_eq!(discovery.requirements.len(), 1);
        assert_eq!(discovery.requirements[0].command, "python");
        assert_eq!(discovery.requirements[0].constraints.len(), 2);
    }

    #[test]
    fn links_command_check_to_adjacent_install() {
        let body = r#"## Setup

```bash
command -v giftsofprometheus || npm install -g @giftsofprometheus/cli
```
"#;
        let discovery = discover(body).unwrap();
        assert_eq!(discovery.installs.len(), 1);
        assert_eq!(discovery.installs[0].command, "giftsofprometheus");
        assert_eq!(discovery.installs[0].package.ecosystem, "npm");
        assert_eq!(
            discovery.installs[0].package.package,
            "@giftsofprometheus/cli"
        );
    }

    #[test]
    fn links_check_and_install_across_lines_in_one_block() {
        let body = r#"## Setup

```bash
command -v ffmpeg
brew install ffmpeg
```
"#;
        let discovery = discover(body).unwrap();
        assert_eq!(discovery.installs.len(), 1);
        assert_eq!(discovery.installs[0].command, "ffmpeg");
        assert_eq!(discovery.installs[0].package.ecosystem, "brew");
    }

    #[test]
    fn ambiguous_block_does_not_link_a_package() {
        let body = r#"## Setup

```bash
command -v alpha
command -v beta
npm install -g only-one-package
```
"#;
        let discovery = discover(body).unwrap();
        assert!(discovery.installs.is_empty());
    }

    #[test]
    fn check_without_install_still_yields_a_requirement() {
        let body = "## Setup\n\n```bash\ncommand -v git\n```\n";
        let discovery = discover(body).unwrap();
        assert!(discovery.installs.is_empty());
        assert_eq!(discovery.requirements.len(), 1);
        assert_eq!(discovery.requirements[0].command, "git");
    }

    #[test]
    fn incidental_install_mention_does_not_create_a_mapping() {
        let body = "In a blog post we once ran npm install -g some-random-tool.\n";
        let discovery = discover(body).unwrap();
        assert!(discovery.installs.is_empty());
        assert!(discovery.requirements.is_empty());
        assert_eq!(
            discovery.hints,
            vec!["In a blog post we once ran npm install -g some-random-tool."]
        );
    }

    #[test]
    fn incidental_version_mention_is_a_hint_not_a_requirement() {
        let body = "Older examples used node >=14 in a talk.\n";
        let discovery = discover(body).unwrap();
        assert!(discovery.requirements.is_empty());
        assert_eq!(discovery.hints.len(), 1);
    }

    #[test]
    fn setup_prose_without_heading_still_infers_a_requirement() {
        let body = "Requires node >=22.12 to run.\n";
        let discovery = discover(body).unwrap();
        assert_eq!(discovery.requirements.len(), 1);
        assert_eq!(discovery.requirements[0].command, "node");
        assert!(!discovery.requirements[0].declared);
    }

    #[test]
    fn unsafe_install_package_is_not_linked() {
        let body = "```bash\ncommand -v tool || npm install -g https://example.com/x.tgz\n```\n";
        let discovery = discover(body).unwrap();
        assert!(discovery.installs.is_empty());
    }
}
