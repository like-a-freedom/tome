use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "tome",
    version,
    about = "Minimal CLI for managing AI agent skills"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,

    /// Override skills directory
    #[arg(long, env = "SKILLS_DIR")]
    pub dir: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Install a skill from GitHub
    Add {
        /// GitHub owner/repo or owner/repo@skill-name
        source: String,

        /// Skill path within repo (if not root)
        #[arg(long)]
        path: Option<String>,

        /// Overwrite if already installed
        #[arg(long)]
        force: bool,

        /// Download the full repo (disable sparse clone)
        #[arg(long)]
        no_sparse: bool,

        /// Skip dependency analysis and checks
        #[arg(long)]
        no_deps: bool,
    },

    /// Remove an installed skill
    Remove {
        /// Skill name to remove
        name: Option<String>,

        /// Skip confirmation prompt
        #[arg(long, requires = "name")]
        force: bool,
    },

    /// Update installed skills
    Update {
        /// Specific skill to update (optional)
        name: Option<String>,

        /// Choose the exact skills to update
        #[arg(long, conflicts_with = "name")]
        interactive: bool,

        /// Show full update details
        #[arg(long)]
        verbose: bool,

        /// Download the full repo (disable sparse clone)
        #[arg(long)]
        no_sparse: bool,

        /// Skip dependency analysis and checks
        #[arg(long)]
        no_deps: bool,
    },

    /// List installed skills
    List {
        /// Output as JSON
        #[arg(long)]
        json: bool,

        /// Print a table instead of the interactive browser
        #[arg(long, conflicts_with = "json")]
        plain: bool,

        /// Skip dependency analysis and checks
        #[arg(long)]
        no_deps: bool,
    },

    /// Diagnose skill dependencies and offer to install them
    Doctor {
        /// Diagnose one named skill
        name: Option<String>,

        /// Offer to resolve detected problems
        #[arg(long)]
        fix: bool,

        /// Approve unattended installation of declared dependencies
        #[arg(long, requires = "fix")]
        yes: bool,

        /// Trust this installation source for unattended installs
        #[arg(long, requires = "fix")]
        trust_source: Option<String>,

        /// Emit machine-readable diagnostics
        #[arg(long)]
        json: bool,

        /// Skip dependency analysis and checks
        #[arg(long)]
        no_deps: bool,
    },

    /// Print the embedded agent manual (core, or a topic)
    Skill {
        /// Manual topic: commands, tui, workflows
        topic: Option<String>,
    },

    /// Export install commands for all tracked skills
    Export {
        /// Choose skills before writing the install script
        #[arg(long)]
        interactive: bool,
    },
}

fn default_skills_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".agents").join("skills")
    } else {
        // Fallback: current working directory (unlikely on macOS/Linux)
        PathBuf::from(".agents/skills")
    }
}

impl Cli {
    pub fn skills_dir(&self) -> PathBuf {
        self.dir.clone().unwrap_or_else(default_skills_dir)
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.skills_dir().join(".skills.json")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_doctor_parses_flags() {
        let cli = Cli::parse_from([
            "tome",
            "doctor",
            "demo",
            "--fix",
            "--yes",
            "--trust-source",
            "owner/repo",
            "--json",
        ]);
        match cli.command {
            Commands::Doctor {
                name,
                fix,
                yes,
                trust_source,
                json,
                no_deps,
            } => {
                assert_eq!(name.as_deref(), Some("demo"));
                assert!(fix && yes && json);
                assert_eq!(trust_source.as_deref(), Some("owner/repo"));
                assert!(!no_deps);
            }
            other => panic!("wrong command: {other:?}"),
        }
    }

    #[test]
    fn test_doctor_yes_requires_fix() {
        assert!(Cli::try_parse_from(["tome", "doctor", "--yes"]).is_err());
        assert!(Cli::try_parse_from(["tome", "doctor", "--no-deps"]).is_ok());
    }

    #[test]
    fn test_skills_dir_default_is_home_based() {
        let cli = Cli::parse_from(["tome", "list"]);
        let dir = cli.skills_dir();
        assert!(
            dir.is_absolute(),
            "Default skills dir should be absolute (home-based), got: {:?}",
            dir
        );
        assert!(
            dir.ends_with(".agents/skills"),
            "Default skills dir should end with `.agents/skills`, got: {:?}",
            dir
        );
    }

    #[test]
    fn test_skills_dir_custom() {
        let cli = Cli::parse_from(["tome", "--dir", "/custom/path", "list"]);
        assert_eq!(cli.skills_dir(), PathBuf::from("/custom/path"));
    }

    #[test]
    fn test_manifest_path_default() {
        let cli = Cli::parse_from(["tome", "list"]);
        let path = cli.manifest_path();
        assert!(
            path.is_absolute(),
            "Default manifest path should be absolute, got: {:?}",
            path
        );
        assert!(
            path.ends_with(".skills.json"),
            "Default manifest path should end with .skills.json, got: {:?}",
            path
        );
    }

    #[test]
    fn test_manifest_path_custom() {
        let cli = Cli::parse_from(["tome", "--dir", "/custom", "list"]);
        assert_eq!(cli.manifest_path(), PathBuf::from("/custom/.skills.json"));
    }

    #[test]
    fn test_add_command_parsing() {
        let cli = Cli::parse_from(["tome", "add", "owner/repo"]);
        assert!(matches!(cli.command, Commands::Add { .. }));
    }

    #[test]
    fn test_remove_command_parsing() {
        let cli = Cli::parse_from(["tome", "remove", "skill-name"]);
        assert!(
            matches!(cli.command, Commands::Remove { ref name, .. } if name.as_deref() == Some("skill-name"))
        );
    }

    #[test]
    fn test_update_command_parsing() {
        let cli = Cli::parse_from(["tome", "update"]);
        assert!(matches!(
            cli.command,
            Commands::Update {
                name: None,
                verbose: false,
                ..
            }
        ));
    }

    #[test]
    fn test_update_verbose_parsing() {
        let cli = Cli::parse_from(["tome", "update", "--verbose"]);
        assert!(matches!(
            cli.command,
            Commands::Update {
                name: None,
                verbose: true,
                ..
            }
        ));
    }

    #[test]
    fn test_update_specific_parsing() {
        let cli = Cli::parse_from(["tome", "update", "my-skill"]);
        assert!(matches!(cli.command,         Commands::Update {
            name: Some(ref n),
            verbose: false,
            ..
        } if n == "my-skill"));
    }

    #[test]
    fn test_list_json_parsing() {
        let cli = Cli::parse_from(["tome", "list", "--json"]);
        match cli.command {
            Commands::List { json, .. } => assert!(json),
            _ => panic!("Expected List"),
        }
    }

    #[test]
    fn test_export_command_parsing() {
        let cli = Cli::parse_from(["tome", "export"]);
        assert!(matches!(cli.command, Commands::Export { .. }));
    }

    #[test]
    fn test_add_force_parsing() {
        let cli = Cli::parse_from(["tome", "add", "owner/repo", "--force"]);
        match cli.command {
            Commands::Add { force, .. } => assert!(force),
            _ => panic!("Expected Add"),
        }
    }

    #[test]
    fn test_add_path_parsing() {
        let cli = Cli::parse_from(["tome", "add", "owner/repo", "--path", "skills/foo"]);
        match cli.command {
            Commands::Add { path, .. } => assert_eq!(path.as_deref(), Some("skills/foo")),
            _ => panic!("Expected Add"),
        }
    }
    #[test]
    fn scalable_list_plain_is_available() {
        assert!(Cli::try_parse_from(["tome", "list", "--plain"]).is_ok());
        assert!(Cli::try_parse_from(["tome", "list", "--plain", "--json"]).is_err());
    }

    #[test]
    fn scalable_remove_without_target_is_picker() {
        assert!(Cli::try_parse_from(["tome", "remove"]).is_ok());
        assert!(Cli::try_parse_from(["tome", "remove", "--force"]).is_err());
    }

    #[test]
    fn skill_command_parses_with_and_without_topic() {
        assert!(Cli::try_parse_from(["tome", "skill"]).is_ok());
        assert!(Cli::try_parse_from(["tome", "skill", "tui"]).is_ok());
    }

    #[test]
    fn scalable_interactive_flags_and_conflicts() {
        assert!(Cli::try_parse_from(["tome", "update", "--interactive"]).is_ok());
        assert!(Cli::try_parse_from(["tome", "export", "--interactive"]).is_ok());
        assert!(Cli::try_parse_from(["tome", "update", "skill", "--interactive"]).is_err());
    }
}
