pub mod commands;
pub mod config;
pub mod core;

pub mod fs;
pub mod output;
pub mod progress;
pub mod services;
pub mod skill;
pub mod style;
pub mod tui;

pub mod testutil;

/// Default git branch name used when branch detection fails.
pub const DEFAULT_BRANCH: &str = "main";

use anyhow::Result;

pub use config::Cli;

pub fn run(cli: Cli) -> Result<i32> {
    let skills_dir = cli.skills_dir();
    let manifest_path = cli.manifest_path();

    match cli.command {
        config::Commands::Add {
            source,
            path,
            force,
            no_sparse,
            no_deps,
        } => commands::add::execute(
            &source,
            path,
            force,
            !no_sparse,
            no_deps,
            &skills_dir,
            &manifest_path,
        )
        .map(|()| 0),
        config::Commands::Remove { name, force } => {
            commands::remove::execute_options(name.as_deref(), force, &skills_dir, &manifest_path)
                .map(|()| 0)
        }
        config::Commands::Update {
            name,
            interactive,
            verbose,
            no_sparse,
            no_deps,
        } => commands::update::execute_options(
            name.as_deref(),
            interactive,
            verbose,
            !no_sparse,
            no_deps,
            &skills_dir,
            &manifest_path,
        )
        .map(|()| 0),
        config::Commands::List {
            json,
            plain,
            no_deps,
        } => commands::list::execute_options(json, plain, no_deps, &skills_dir, &manifest_path)
            .map(|()| 0),
        config::Commands::Export { interactive } => {
            commands::export::execute_options(interactive, &skills_dir, &manifest_path).map(|()| 0)
        }
        config::Commands::Doctor {
            name,
            fix,
            yes,
            trust_source,
            json,
            no_deps,
        } => commands::doctor::execute(
            name.as_deref(),
            fix,
            yes,
            trust_source.as_deref(),
            json,
            no_deps,
            &skills_dir,
            &manifest_path,
        ),
        config::Commands::Skill { topic } => commands::skill::execute(topic.as_deref()).map(|()| 0),
    }
}
