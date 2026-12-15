use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::deps::{PackageRef, Requirement, is_safe_command};

pub const MAX_SKILL_NAME_LEN: usize = 50;
pub(crate) const DEPENDENCIES_KEY: &str = "tome.requires";
pub(crate) const INSTALL_KEY_PREFIX: &str = "tome.install.";

/// Author declarations extracted from the `metadata` mapping in frontmatter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillDeclarations {
    pub requirements: Vec<Requirement>,
    pub install: BTreeMap<String, PackageRef>,
    pub hints: Vec<String>,
}

/// Split a SKILL.md into its YAML frontmatter and body.
pub(crate) fn split_frontmatter(content: &str) -> Option<(&str, &str)> {
    let mut parts = content.splitn(3, "---");
    parts.next()?;
    let yaml = parts.next()?;
    let body = parts.next()?;
    Some((yaml, body))
}

fn push_hint(value: &serde_yaml::Value, hints: &mut Vec<String>) {
    match value {
        serde_yaml::Value::String(text) if !text.trim().is_empty() => {
            hints.push(text.trim().to_string());
        }
        serde_yaml::Value::Sequence(items) => {
            for item in items {
                push_hint(item, hints);
            }
        }
        _ => {}
    }
}

/// Read dependency declarations from a SKILL.md without changing the
/// frontmatter parsing used for validation.
pub fn parse_declarations(content: &str) -> Result<SkillDeclarations> {
    let Some((yaml_text, _)) = split_frontmatter(content) else {
        return Ok(SkillDeclarations::default());
    };
    let yaml = serde_yaml::from_str::<serde_yaml::Value>(yaml_text)
        .context("Failed to parse YAML frontmatter for dependency declarations")?;
    let mut declarations = SkillDeclarations::default();
    for key in ["compatibility", "allowed-tools"] {
        if let Some(value) = yaml.get(key) {
            push_hint(value, &mut declarations.hints);
        }
    }
    let Some(metadata) = yaml.get("metadata") else {
        return Ok(declarations);
    };

    if let Some(text) = metadata
        .get(DEPENDENCIES_KEY)
        .and_then(serde_yaml::Value::as_str)
    {
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let mut requirement = Requirement::parse(line)
                .with_context(|| format!("Invalid {DEPENDENCIES_KEY} declaration: {line}"))?;
            requirement.declared = true;
            declarations.requirements.push(requirement);
        }
    }

    if let Some(mapping) = metadata.as_mapping() {
        for (key, value) in mapping {
            let Some(key) = key.as_str() else {
                continue;
            };
            let Some(command) = key.strip_prefix(INSTALL_KEY_PREFIX) else {
                continue;
            };
            if !is_safe_command(command) {
                bail!("Unsafe install declaration command: {command}");
            }
            let Some(text) = value.as_str() else {
                continue;
            };
            declarations.install.insert(
                command.to_string(),
                PackageRef::parse(text)
                    .with_context(|| format!("Invalid install declaration for {command}"))?,
            );
        }
    }

    Ok(declarations)
}

#[derive(Deserialize, Debug, Clone)]
pub struct SkillFrontmatter {
    pub name: String,
    pub description: String,
    pub version: Option<String>,
}

fn preprocess_frontmatter(yaml: &str) -> String {
    yaml.lines()
        .map(preprocess_frontmatter_line)
        .collect::<Vec<_>>()
        .join("\n")
}

fn preprocess_frontmatter_line(line: &str) -> String {
    let trimmed = line.trim_start();
    let Some(description) = trimmed.strip_prefix("description:") else {
        return line.to_string();
    };

    let value = description.trim();
    if value.is_empty()
        || !value.contains(": ")
        || value.starts_with('"')
        || value.starts_with('\'')
        || value.starts_with('|')
        || value.starts_with('>')
    {
        return line.to_string();
    }

    let indentation_len = line.len() - trimmed.len();
    let prefix_len = indentation_len + "description:".len();
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{} \"{}\"", &line[..prefix_len], escaped)
}

pub fn parse_frontmatter(content: &str) -> Result<SkillFrontmatter> {
    let yaml_text = split_frontmatter(content)
        .map(|(yaml, _)| yaml)
        .with_context(|| "No YAML frontmatter found (expected --- delimiters)")?;

    let preprocessed_yaml = preprocess_frontmatter(yaml_text);
    serde_yaml::from_str::<SkillFrontmatter>(&preprocessed_yaml)
        .map_err(|error| anyhow::anyhow!("Failed to parse YAML frontmatter: {error}"))
}

pub(crate) fn validate_skill_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("Skill name must not be empty");
    }
    if name.len() > MAX_SKILL_NAME_LEN {
        bail!(
            "Skill name must be under {} characters (got {})",
            MAX_SKILL_NAME_LEN,
            name.len()
        );
    }
    if name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains(':')
        || name.chars().any(|character| character.is_control())
    {
        bail!("Skill name must be a safe single directory name");
    }
    Ok(())
}

pub fn validate_skill(dir_path: &Path) -> Result<SkillFrontmatter> {
    let skill_md = dir_path.join("SKILL.md");
    if !skill_md.exists() {
        bail!("SKILL.md not found at {}", skill_md.display());
    }
    let content = fs::read_to_string(&skill_md).context("Failed to read SKILL.md")?;

    let frontmatter = parse_frontmatter(&content)?;

    validate_skill_name(&frontmatter.name)?;

    Ok(frontmatter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_parse_valid_frontmatter() {
        let content = r#"---
name: Test Skill
description: A test skill for validation
version: 1.0.0
authors:
  - test-author
tags: [testing, validation]
---

# Test Skill

This is the body.
"#;
        let fm = parse_frontmatter(content).unwrap();
        assert_eq!(fm.name, "Test Skill");
        assert_eq!(fm.description, "A test skill for validation");
        assert_eq!(fm.version.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn test_parse_minimal_frontmatter() {
        let content = "---\nname: Minimal\ndescription: Just enough\n---\n\nBody text.";
        let fm = parse_frontmatter(content).unwrap();
        assert_eq!(fm.name, "Minimal");
        assert_eq!(fm.description, "Just enough");
        assert!(fm.version.is_none());
    }

    #[test]
    fn test_parse_no_frontmatter() {
        let content = "# Just markdown, no YAML";
        let result = parse_frontmatter(content);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("YAML frontmatter"));
    }

    #[test]
    fn test_parse_empty_frontmatter() {
        let content = "---\n---\nBody.";
        let result = parse_frontmatter(content);
        assert!(result.is_err());
    }

    #[test]
    fn test_validate_skill_creates_dir() {
        let temp = TempDir::new().unwrap();
        let skill_dir = temp.path().join("my-skill");
        fs::create_dir(&skill_dir).unwrap();

        let skill_md = skill_dir.join("SKILL.md");
        fs::write(
            &skill_md,
            "---\nname: My Skill\ndescription: A test\n---\n\n# My Skill\n",
        )
        .unwrap();

        let fm = validate_skill(&skill_dir).unwrap();
        assert_eq!(fm.name, "My Skill");
    }

    #[test]
    fn test_validate_skill_missing_file() {
        let temp = TempDir::new().unwrap();
        let skill_dir = temp.path().join("empty");
        fs::create_dir(&skill_dir).unwrap();

        let result = validate_skill(&skill_dir);
        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(err.contains("SKILL.md not found"));
    }

    #[test]
    fn test_validate_skill_missing_name() {
        let temp = TempDir::new().unwrap();
        let skill_dir = temp.path().join("bad-skill");
        fs::create_dir(&skill_dir).unwrap();

        let skill_md = skill_dir.join("SKILL.md");
        fs::write(&skill_md, "---\ndescription: Forgot name\n---\n\nBody.").unwrap();

        let result = validate_skill(&skill_dir);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_description_with_colons() {
        let content = r#"---
name: diagnose
description: Diagnose a product against a methodology: it finds all the risks (every weak node: traced upstream), all the growth points, and says which to tackle first.
user-invocable: true
---
"#;
        let fm = parse_frontmatter(content).unwrap();
        assert_eq!(fm.name, "diagnose");
        assert!(
            fm.description
                .contains("methodology: it finds all the risks"),
            "Should preserve full description with colons: {:?}",
            fm.description
        );
        assert!(fm.description.contains("tackle first."));
    }

    #[test]
    fn test_parse_inline_lists() {
        let content = r#"---
name: test
description: desc
tags: [rust, cli, yaml]
authors: ["Alice", 'Bob']
version: 1.0.0
---
"#;
        let fm = parse_frontmatter(content).unwrap();
        assert_eq!(fm.name, "test");
        assert_eq!(fm.version.as_deref(), Some("1.0.0"));
    }

    #[test]
    fn test_parse_ignores_unknown_metadata_fields() {
        let content = r#"---
name: test
description: desc
authors:
  - Alice
  - Bob
---
"#;
        let fm = parse_frontmatter(content).unwrap();
        assert_eq!(fm.name, "test");
        assert_eq!(fm.description, "desc");
    }

    #[test]
    fn test_parse_real_world_description_with_colons() {
        let yaml = r#"name: diagnose
description: Diagnose a product against Ivan Zamesin's Next Move Theory / Advanced Jobs To Be Done methodology (distinct from generic Christensen JTBD) and route to the next move. A conversational, chat-first skill — through up to ~15 adaptive questions it challenges the goal you walked in with (climbing your business-Job graph to find a higher-leverage growth point), then surfaces EVERYTHING the methodology can find: all the risks (every weak node on the chain to profit, each traced to its upstream cause), all the growth points (kill a Job, Previous/Next Job, climb a level, adjacent-segment Small Jobs, underserved success criteria), and the risky assumptions hiding inside your current initiatives (RAT). It is comprehensive on findings and focused on action — it lists them all, then says which one to tackle first and which existing skill executes it (market-research, craft-value-proposition, product-requirements, craft-go-to-market, ask-nmt). The front door for LIVE products the way market-research is the front door for new ideas. Use when the user says "diagnose my product", "what should I do next", "a metric dropped", "where are my risks / growth points", "where is this breaking", or is unsure what to work on. Chat-first: writes nothing unless asked; recommends the next skill but the user launches it. Plain language; defaults to English.
user-invocable: true
"#;
        let content = format!("---\n{}---\n", yaml);
        let fm = parse_frontmatter(&content).unwrap();
        assert_eq!(fm.name, "diagnose");
        assert!(
            fm.description
                .contains("methodology can find: all the risks"),
            "Description should preserve colons, got: {}",
            fm.description
        );
        assert!(
            fm.description.starts_with("Diagnose a product against"),
            "Description should start correctly"
        );
        assert!(
            fm.description.contains("Chat-first: writes nothing"),
            "Second colon in description should be preserved"
        );
    }

    #[test]
    fn test_parse_missing_required() {
        let result = parse_frontmatter("---\nversion: 1.0.0\n---\n");
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("name"));
    }

    #[test]
    fn test_validate_skill_name_rejects_path_components() {
        for name in ["../escape", "nested/skill", "..", "\\\\escape"] {
            assert!(
                validate_skill_name(name).is_err(),
                "accepted unsafe name: {name}"
            );
        }
        assert!(validate_skill_name("safe skill").is_ok());
    }

    #[test]
    fn test_validate_skill_rejects_unsafe_frontmatter_name() {
        let temp = TempDir::new().unwrap();
        let skill_md = temp.path().join("SKILL.md");
        fs::write(
            &skill_md,
            "---\nname: ../escape\ndescription: unsafe\n---\n",
        )
        .unwrap();

        assert!(validate_skill(temp.path()).is_err());
    }

    #[test]
    fn test_parse_declarations_reads_requires_and_install() {
        let content = r#"---
name: giftsofprometheus
description: demo
metadata:
  tome.requires: |
    node >=22.12
    giftsofprometheus
  tome.install.giftsofprometheus: npm:@giftsofprometheus/cli
---

# Body
"#;
        let declarations = parse_declarations(content).unwrap();
        assert_eq!(declarations.requirements.len(), 2);
        assert_eq!(declarations.requirements[0].command, "node");
        assert_eq!(declarations.requirements[1].command, "giftsofprometheus");
        let package = declarations.install.get("giftsofprometheus").unwrap();
        assert_eq!(package.ecosystem, "npm");
        assert_eq!(package.package, "@giftsofprometheus/cli");
        assert!(declarations.requirements[0].declared);
        assert!(declarations.requirements[1].declared);
    }

    #[test]
    fn test_parse_declarations_collects_supporting_hints() {
        let content = "---\nname: demo\ndescription: demo\ncompatibility: node 20+\nallowed-tools:\n  - Bash(git:*)\n  - Read\n---\n";
        let declarations = parse_declarations(content).unwrap();
        assert_eq!(declarations.hints, vec!["node 20+", "Bash(git:*)", "Read"]);
        assert!(declarations.requirements.is_empty());
    }

    #[test]
    fn test_parse_declarations_rejects_unsafe_install_command() {
        let content = "---\nname: demo\ndescription: demo\nmetadata:\n  tome.install.../evil: npm:some-package\n---\n";
        assert!(parse_declarations(content).is_err());
    }

    #[test]
    fn test_parse_declarations_absent_without_metadata() {
        let content = "---\nname: plain\ndescription: demo\n---\n\nBody.";
        assert_eq!(
            parse_declarations(content).unwrap(),
            SkillDeclarations::default()
        );
    }

    #[test]
    fn test_parse_declarations_ignores_non_string_metadata() {
        let content = r#"---
name: plain
description: demo
metadata:
  enabled: true
  count: 3
  compatibility: free text
---
"#;
        assert_eq!(
            parse_declarations(content).unwrap(),
            SkillDeclarations::default()
        );
    }

    #[test]
    fn test_parse_declarations_rejects_invalid_requirement() {
        let content = "---\nname: bad\ndescription: demo\nmetadata:\n  tome.requires: |\n    node ~=22\n---\n";
        assert!(parse_declarations(content).is_err());
    }

    #[test]
    fn test_validate_skill_name_too_long() {
        let temp = TempDir::new().unwrap();
        let skill_dir = temp.path().join("bad-skill");
        fs::create_dir(&skill_dir).unwrap();

        let long_name = "a".repeat(51);
        let skill_md = skill_dir.join("SKILL.md");
        fs::write(
            &skill_md,
            format!("---\nname: {}\ndescription: Test\n---\n", long_name),
        )
        .unwrap();

        let result = validate_skill(&skill_dir);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("50"));
    }
}
