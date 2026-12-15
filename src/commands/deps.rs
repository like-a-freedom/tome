use anyhow::Result;

use crate::core::deps::probe::Readiness;
use crate::output;
use crate::services::DependencyService;
use crate::services::deps_service::{DependencySession, DoctorReport};

pub(crate) fn warn_dependency_error(error: anyhow::Error) {
    eprintln!("Warning: dependency check failed: {error:#}");
}

/// Open a best-effort dependency session; failures warn and return `None`.
pub(crate) fn open_session(service: &DependencyService) -> Option<DependencySession> {
    match service.open() {
        Ok(session) => Some(session),
        Err(error) => {
            warn_dependency_error(error);
            None
        }
    }
}

/// Refresh analysis for changed skills and summarize their readiness. This is
/// diagnostic output; failures warn and never change the caller's success.
pub(crate) fn check_and_summarize(service: &DependencyService, names: &[String]) {
    let Some(mut session) = open_session(service) else {
        return;
    };
    let report = match session.report(None) {
        Ok(report) => report,
        Err(error) => {
            warn_dependency_error(error);
            return;
        }
    };
    let skills = report
        .skills
        .into_iter()
        .filter(|skill| names.contains(&skill.name))
        .collect();
    output::print_dependency_summary(&DoctorReport { skills });
}

/// Summarize readiness for every tracked skill in human list output.
pub(crate) fn print_readiness_summary(service: &DependencyService) {
    let Some(mut session) = open_session(service) else {
        return;
    };
    match session.report(None) {
        Ok(report) => output::print_dependency_summary(&report),
        Err(error) => warn_dependency_error(error),
    }
}

/// Refresh analysis and attach the current readiness label to inventory rows.
pub(crate) fn annotate_rows(session: &mut DependencySession, rows: &mut [crate::tui::ListItem]) {
    let report = match session.report(None) {
        Ok(report) => report,
        Err(error) => {
            warn_dependency_error(error);
            return;
        }
    };
    for row in rows {
        row.readiness = if row.removable {
            Some(
                report
                    .skills
                    .iter()
                    .find(|skill| skill.name == row.name)
                    .map(|skill| skill.readiness)
                    .unwrap_or(Readiness::None),
            )
        } else {
            Some(Readiness::None)
        };
    }
}

/// Interactively confirm and install the installable dependencies of one skill.
pub(crate) fn install_for_skill(session: &mut DependencySession, name: &str) -> Result<String> {
    let candidates = session.install_candidates(Some(&[name.to_string()]))?;
    if candidates.is_empty() {
        return Ok(format!("{name}: no installable dependencies"));
    }
    let outcomes = session.fix_interactive(
        candidates,
        output::confirm_install,
        output::print_fix_outcome,
    )?;
    if outcomes.is_empty() {
        return Ok(format!("{name}: installation cancelled"));
    }
    let installed = outcomes.iter().filter(|outcome| outcome.installed).count();
    Ok(format!("{name}: installed {installed} dependency(ies)"))
}
