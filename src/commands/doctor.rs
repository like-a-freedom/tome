use anyhow::Result;
use std::path::Path;

use crate::output;
use crate::services::DependencyService;
use crate::services::deps_service::{DependencySession, FixOutcome, InstallCandidate, exit_code};
use crate::tui::interactive_available;

enum FixMode {
    Diagnostics,
    Interactive,
    Trusted(String),
}

/// Thin adapter: CLI args → DependencyService session → output and exit code.
///
/// Human output is problems-only: healthy skills collapse into one summary
/// line, every remaining problem carries its fix, and after `--fix` the
/// outcome tally plus whatever is left. `--json` keeps full diagnostics.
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

    let mut candidates: Vec<InstallCandidate> = Vec::new();
    let mut outcomes: Vec<FixOutcome> = Vec::new();
    let mut fix_attempted = false;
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
        (candidates, outcomes, fix_attempted) = run_fix(&mut session, name, mode)?;
    } else if !json {
        // Known install commands turn each problem into a one-step fix.
        // Annotation only: a candidate-building failure must not fail the
        // diagnostics themselves, so fall back to manual-install wording.
        let names = name.map(|n| vec![n.to_string()]);
        candidates = session
            .install_candidates(names.as_deref())
            .unwrap_or_default();
    }

    let report = session.report(name)?;
    if json {
        println!("{}", output::doctor_json(&report)?);
    } else {
        if fix && !outcomes.is_empty() {
            print!("{}", output::format_fix_summary(&outcomes));
        }
        output::print_doctor(&report, &candidates, fix_attempted);
    }
    Ok(exit_code(&report))
}

/// Returns the candidates (for fix annotations), the outcomes, and whether
/// any install was actually attempted: Diagnostics mode installs nothing, so
/// remaining problems keep the "approve here" wording.
fn run_fix(
    session: &mut DependencySession,
    name: Option<&str>,
    mode: FixMode,
) -> Result<(Vec<InstallCandidate>, Vec<FixOutcome>, bool)> {
    let names = name.map(|name| vec![name.to_string()]);
    match mode {
        FixMode::Diagnostics => {
            eprintln!(
                "Diagnostics only: `tome doctor --fix` needs a terminal, or pass --yes --trust-source <owner/repo> for declared dependencies."
            );
            let candidates = session
                .install_candidates(names.as_deref())
                .unwrap_or_default();
            Ok((candidates, Vec::new(), false))
        }
        FixMode::Trusted(source) => {
            let candidates = session.install_candidates(names.as_deref())?;
            let outcomes = session.fix_trusted(&candidates, &source, |candidate| {
                output::print_install_announce(candidate);
            })?;
            output::print_fix_outcomes(&outcomes, &candidates);
            Ok((candidates, outcomes, true))
        }
        FixMode::Interactive => {
            let candidates = session.install_candidates(names.as_deref())?;
            // Manual-fix commands in attempt order: primary plan first, the
            // retry manager second, so a failed retry points at the manager
            // that was tried last rather than the one that already failed.
            let manual: std::collections::HashMap<String, Vec<String>> = candidates
                .iter()
                .map(|candidate| {
                    let mut plans = vec![candidate.plan.display_command()];
                    if let Some(retry) = &candidate.retry_plan {
                        plans.push(retry.display_command());
                    }
                    (candidate.command.clone(), plans)
                })
                .collect();
            let mut failures: std::collections::HashMap<String, usize> =
                std::collections::HashMap::new();
            let outcomes = session.fix_interactive(
                candidates.clone(),
                output::confirm_install,
                |outcome| {
                    let hint = if outcome.reason.is_some() {
                        let attempt = failures.entry(outcome.command.clone()).or_default();
                        let hint = manual
                            .get(&outcome.command)
                            .and_then(|plans| plans.get(*attempt).or_else(|| plans.last()))
                            .cloned();
                        *attempt += 1;
                        hint
                    } else {
                        None
                    };
                    eprintln!("{}", output::format_fix_outcome(outcome, hint.as_deref()),);
                },
            )?;
            Ok((candidates, outcomes, true))
        }
    }
}
