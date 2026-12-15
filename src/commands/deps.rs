use anyhow::Result;
use std::path::Path;

use crate::core::deps::install::Consent;
use crate::core::deps::probe::{Prober, Readiness};
use crate::output;
use crate::services::DependencyService;
use crate::services::deps_service::DoctorReport;

/// Refresh analysis for changed skills and summarize their readiness without
/// changing the success of the operation that called this helper.
pub(crate) fn check_and_summarize(
    skills_dir: &Path,
    manifest_path: &Path,
    names: &[String],
) -> Result<()> {
    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut manifest = service.load_manifest()?;
    service.refresh(&mut manifest)?;
    manifest.save(manifest_path)?;

    let report = service.report_with(&mut Prober::new(), &manifest, None)?;
    let skills = report
        .skills
        .into_iter()
        .filter(|skill| names.contains(&skill.name))
        .collect();
    output::print_dependency_summary(&DoctorReport { skills });
    Ok(())
}

/// Summarize readiness for every tracked skill in human list output.
pub(crate) fn print_readiness_summary(skills_dir: &Path, manifest_path: &Path) -> Result<()> {
    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut manifest = service.load_manifest()?;
    service.refresh(&mut manifest)?;
    manifest.save(manifest_path)?;
    let report = service.report_with(&mut Prober::new(), &manifest, None)?;
    output::print_dependency_summary(&report);
    Ok(())
}

/// Refresh analysis and attach the current readiness label to inventory rows.
pub(crate) fn annotate_rows(
    skills_dir: &Path,
    manifest_path: &Path,
    rows: &mut [crate::tui::ListItem],
) -> Result<()> {
    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut manifest = service.load_manifest()?;
    service.refresh(&mut manifest)?;
    manifest.save(manifest_path)?;
    let report = service.report_with(&mut Prober::new(), &manifest, None)?;
    for row in rows {
        row.readiness = if row.removable {
            report
                .skills
                .iter()
                .find(|skill| skill.name == row.name)
                .map(|skill| skill.readiness.as_str().to_string())
                .unwrap_or_else(|| Readiness::None.as_str().to_string())
        } else {
            Readiness::None.as_str().to_string()
        };
    }
    Ok(())
}

/// Interactively confirm and install the installable dependencies of one skill.
pub(crate) fn install_for_skill(
    skills_dir: &Path,
    manifest_path: &Path,
    name: &str,
) -> Result<String> {
    let service = DependencyService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut manifest = service.load_manifest()?;
    service.refresh(&mut manifest)?;
    manifest.save(manifest_path)?;
    let mut prober = Prober::new();
    let candidates = service.install_candidates(&manifest, &mut prober, Some(name))?;
    if candidates.is_empty() {
        return Ok(format!("{name}: no installable dependencies"));
    }
    let mut approved = Vec::new();
    for candidate in candidates {
        if output::confirm_install(&candidate)? {
            approved.push(candidate);
        }
    }
    if approved.is_empty() {
        return Ok(format!("{name}: installation cancelled"));
    }
    let outcomes = service.fix_with(
        &approved,
        Consent::Interactive,
        "",
        &mut prober,
        DependencyService::execute_install,
    )?;
    output::print_fix_outcomes(&outcomes);
    let installed = outcomes.iter().filter(|outcome| outcome.installed).count();
    Ok(format!("{name}: installed {installed} dependency(ies)"))
}
