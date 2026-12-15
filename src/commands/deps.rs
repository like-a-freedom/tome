use anyhow::Result;
use std::path::Path;

use crate::core::deps::probe::Prober;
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
