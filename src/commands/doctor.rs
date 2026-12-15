use anyhow::Result;
use std::path::Path;

use crate::output;
use crate::services::DependencyService;
use crate::services::deps_service::{DependencySession, exit_code};
use crate::tui::interactive_available;

enum FixMode {
    Diagnostics,
    Interactive,
    Trusted(String),
}

/// Thin adapter: CLI args → DependencyService session → output and exit code.
#[allow(clippy::too_many_arguments)]
pub fn execute(
    name: Option<&str>,
    fix: bool,
    yes: bool,
    trust_source: Option<&str>,
    json: bool,
    skills_dir: &Path,
    manifest_path: &Path,
) -> Result<i32> {
    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut session = service.open()?;

    if fix {
        let mode = if yes {
            trust_source
                .map(|source| FixMode::Trusted(source.to_string()))
                .unwrap_or(FixMode::Diagnostics)
        } else if interactive_available() {
            FixMode::Interactive
        } else {
            FixMode::Diagnostics
        };
        run_fix(&mut session, name, mode)?;
    }

    let report = session.report(name)?;
    if json {
        println!("{}", output::doctor_json(&report)?);
    } else {
        output::print_doctor(&report);
    }
    Ok(exit_code(&report))
}

fn run_fix(session: &mut DependencySession, name: Option<&str>, mode: FixMode) -> Result<()> {
    let names = name.map(|name| vec![name.to_string()]);
    match mode {
        FixMode::Diagnostics => {
            eprintln!("Diagnostics only: use --fix --yes --trust-source owner/repo to install.");
        }
        FixMode::Trusted(source) => {
            let candidates = session.install_candidates(names.as_deref())?;
            let outcomes = session.fix_trusted(&candidates, &source, |candidate| {
                output::print_install_details(candidate);
            })?;
            output::print_fix_outcomes(&outcomes);
        }
        FixMode::Interactive => {
            let candidates = session.install_candidates(names.as_deref())?;
            session.fix_interactive(
                candidates,
                output::confirm_install,
                output::print_fix_outcome,
            )?;
        }
    }
    Ok(())
}
