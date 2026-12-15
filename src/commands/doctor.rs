use anyhow::Result;
use std::io::Write;
use std::path::Path;

use crate::core::deps::install::Consent;
use crate::core::deps::probe::Prober;
use crate::output;
use crate::services::DependencyService;
use crate::services::deps_service::exit_code;
use crate::tui::interactive_available;

enum FixMode {
    Diagnostics,
    Interactive,
    Trusted(String),
}

/// Thin adapter: CLI args → DependencyService → output and exit code.
#[allow(clippy::too_many_arguments)]
pub fn execute(
    name: Option<&str>,
    fix: bool,
    yes: bool,
    trust_source: Option<&str>,
    json: bool,
    no_deps: bool,
    skills_dir: &Path,
    manifest_path: &Path,
) -> Result<i32> {
    if no_deps {
        return Ok(0);
    }

    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut manifest = service.load_manifest()?;
    service.refresh(&mut manifest)?;
    manifest.save(manifest_path)?;

    let mut prober = Prober::new();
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
        run_fix(&service, &manifest, &mut prober, name, mode)?;
    }

    let report = service.report_with(&mut prober, &manifest, name)?;
    if json {
        println!("{}", output::doctor_json(&report)?);
    } else {
        output::print_doctor(&report);
    }
    Ok(exit_code(&report))
}

fn run_fix(
    service: &DependencyService,
    manifest: &crate::core::manifest::Manifest,
    prober: &mut Prober,
    name: Option<&str>,
    mode: FixMode,
) -> Result<()> {
    let candidates = service.install_candidates(manifest, prober, name)?;
    match mode {
        FixMode::Diagnostics => {
            println!("Diagnostics only: use --fix --yes --trust-source owner/repo to install.");
        }
        FixMode::Trusted(source) => {
            let outcomes = service.fix_with(
                &candidates,
                Consent::TrustedSource,
                &source,
                prober,
                DependencyService::execute_install,
            )?;
            output::print_fix_outcomes(&outcomes);
        }
        FixMode::Interactive => {
            let mut approved = Vec::new();
            for candidate in candidates {
                println!(
                    "Install {} for {}? [y/N]",
                    candidate.plan.display_command(),
                    candidate.command
                );
                std::io::stdout().flush()?;
                let mut answer = String::new();
                std::io::stdin().read_line(&mut answer)?;
                if answer.trim().eq_ignore_ascii_case("y") {
                    approved.push(candidate);
                }
            }
            let outcomes = service.fix_with(
                &approved,
                Consent::Interactive,
                "",
                prober,
                DependencyService::execute_install,
            )?;
            output::print_fix_outcomes(&outcomes);
        }
    }
    Ok(())
}
