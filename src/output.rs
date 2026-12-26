use crate::core::deps::probe::{CommandCheck, Readiness};
use crate::services::deps_service::CONSENT_REQUIRED;
use crate::style::{self, CYAN, DIM, GREEN, YELLOW};

/// Max characters of one hint shown in JSON output; hints can be body
/// paragraphs lifted from SKILL.md and must never flood a terminal.
const DOCTOR_HINT_MAX_CHARS: usize = 120;

/// Conflict sources shown inline before collapsing the rest into `--json`.
const DOCTOR_CONFLICT_SOURCES_SHOWN: usize = 3;

fn check_mark() -> &'static str {
    "\u{2713}"
}
fn warning_mark() -> &'static str {
    "\u{26a0}"
}
fn cross_mark() -> &'static str {
    "\u{2717}"
}

pub(crate) fn format_installed(name: &str) -> String {
    format!(
        "  {} Installed {}{}{}",
        style::styled(GREEN, check_mark()),
        style::BOLD,
        name,
        style::RESET,
    )
}

pub(crate) fn print_installed(name: &str) {
    eprintln!("{}", format_installed(name));
}

pub(crate) fn format_installed_multi(names: &[String]) -> String {
    let mut out = String::new();
    out.push('\n');
    out.push_str(&format!(
        "  {} Installed {} skills:\n",
        style::styled(GREEN, check_mark()),
        names.len(),
    ));
    for name in names {
        out.push_str(&format!("    {}\n", name));
    }
    out
}

pub(crate) fn print_installed_multi(names: &[String]) {
    eprint!("{}", format_installed_multi(names));
}

pub(crate) fn format_updated(
    name: &str,
    version: &str,
    old_commit: &str,
    new_commit: &str,
) -> String {
    if version.is_empty() {
        format!(
            "  {} Updated: {} ({} -> {})",
            style::styled(GREEN, check_mark()),
            name,
            old_commit,
            new_commit,
        )
    } else {
        format!(
            "  {} Updated: {} {} ({} -> {})",
            style::styled(GREEN, check_mark()),
            name,
            version,
            old_commit,
            new_commit,
        )
    }
}

pub(crate) fn print_updated(name: &str, version: &str, old_commit: &str, new_commit: &str) {
    println!("{}", format_updated(name, version, old_commit, new_commit));
}

pub(crate) fn format_up_to_date(name: &str, commit_or_marker: &str) -> String {
    if commit_or_marker.is_empty() || commit_or_marker == "file" {
        format!(
            "  {} Already up to date: {} (file)",
            style::styled(DIM, check_mark()),
            name,
        )
    } else {
        format!(
            "  {} Already up to date: {} ({})",
            style::styled(DIM, check_mark()),
            name,
            commit_or_marker,
        )
    }
}

pub(crate) fn print_up_to_date(name: &str, commit_or_marker: &str) {
    println!("{}", format_up_to_date(name, commit_or_marker));
}

pub(crate) fn format_file_updated(name: &str) -> String {
    format!(
        "  {} Updated: {} (file)",
        style::styled(GREEN, check_mark()),
        name,
    )
}

pub(crate) fn print_file_updated(name: &str) {
    println!("{}", format_file_updated(name));
}

pub(crate) fn format_failed(name: &str, action: &str, detail: &str) -> String {
    format!(
        "  {} Failed to {} {}: {}",
        style::styled(YELLOW, cross_mark()),
        action,
        name,
        detail,
    )
}

pub(crate) fn print_failed(name: &str, action: &str, detail: &str) {
    eprintln!("{}", format_failed(name, action, detail));
}

pub(crate) fn format_removed(name: &str) -> String {
    format!(
        "  {} Removed {} \u{2014} no longer in repository",
        style::styled(YELLOW, cross_mark()),
        name,
    )
}

pub(crate) fn print_removed(name: &str) {
    eprintln!("{}", format_removed(name));
}

pub(crate) fn format_skipped_tracked(name: &str) -> String {
    format!(
        "  {} {} is already installed (use --force to overwrite)",
        style::styled(DIM, check_mark()),
        name,
    )
}

pub(crate) fn print_skipped_tracked(name: &str) {
    eprintln!("{}", format_skipped_tracked(name));
}

pub(crate) fn format_skipped_existing(name: &str) -> String {
    format!(
        "  {} {} directory exists (not tracked, use --force)",
        style::styled(YELLOW, warning_mark()),
        name,
    )
}

pub(crate) fn print_skipped_existing(name: &str) {
    eprintln!("{}", format_skipped_existing(name));
}

pub(crate) fn format_stale_header(count: usize, names: &[String]) -> String {
    format!(
        "{} Skipping {} stale entries: {}",
        style::styled(YELLOW, warning_mark()),
        count,
        names.join(", "),
    )
}

pub(crate) fn print_stale_header(count: usize, names: &[String]) {
    eprintln!("{}", format_stale_header(count, names));
}

const TERM_WIDTH: usize = 60;
const REPORT_FALLBACK_SIZE: (u16, u16) = (80, 24);

fn format_duration(secs: f64) -> String {
    let time = if secs < 60.0 {
        format!("{:.1} s", secs)
    } else {
        format!("{:.0}m {:.0} s", secs / 60.0, secs % 60.0)
    };
    format!("Completed in {}", time)
}

fn format_summary_line(summary_plain: &str, summary_styled: &str) -> String {
    format!(
        "{}{}",
        CYAN,
        style::box_line(
            summary_plain,
            &format!("{}{}", summary_styled, CYAN),
            TERM_WIDTH,
        )
    )
}

pub(crate) fn print_update_summary(
    total_updated: usize,
    total_skipped: usize,
    total_failed: usize,
    total_removed: usize,
    elapsed: f64,
) {
    let mut parts: Vec<String> = Vec::new();
    if total_updated > 0 {
        parts.push(style::styled(GREEN, &format!("{} updated", total_updated)));
    }
    if total_skipped > 0 {
        parts.push(style::styled(DIM, &format!("{} up to date", total_skipped)));
    }
    if total_removed > 0 {
        parts.push(style::styled(YELLOW, &format!("{} removed", total_removed)));
    }
    if total_failed > 0 {
        parts.push(style::styled(YELLOW, &format!("{} failed", total_failed)));
    }

    let summary_plain = if parts.is_empty() {
        "nothing to update".to_string()
    } else {
        let plain_parts: Vec<String> = vec![
            if total_updated > 0 {
                format!("{} updated", total_updated)
            } else {
                String::new()
            },
            if total_skipped > 0 {
                format!("{} up to date", total_skipped)
            } else {
                String::new()
            },
            if total_removed > 0 {
                format!("{} removed", total_removed)
            } else {
                String::new()
            },
            if total_failed > 0 {
                format!("{} failed", total_failed)
            } else {
                String::new()
            },
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
        plain_parts.join(" \u{00b7} ")
    };
    let summary_styled = parts.join(" \u{00b7} ");

    let time_str = format_duration(elapsed);

    println!(
        "{}{}\n{}\n{}{}\n{}{}",
        CYAN,
        style::box_top("Result", TERM_WIDTH),
        format_summary_line(&summary_plain, &summary_styled),
        CYAN,
        style::box_line(&time_str, &time_str, TERM_WIDTH),
        CYAN,
        style::box_bottom(TERM_WIDTH),
    );
    println!("{}", style::RESET);
}

pub(crate) fn report_is_long(count: usize, rows: u16, interactive: bool) -> bool {
    interactive && count > crate::tui::list_capacity(rows)
}

pub(crate) fn browse_report(
    title: &str,
    rows: &mut [crate::tui::ListItem],
) -> anyhow::Result<bool> {
    let (_, height) = crossterm::terminal::size().unwrap_or(REPORT_FALLBACK_SIZE);
    if !report_is_long(rows.len(), height, crate::tui::automatic_available()) {
        return Ok(false);
    }
    let mut counts = std::collections::BTreeMap::new();
    for row in rows.iter() {
        *counts.entry(row.status.as_str()).or_insert(0_usize) += 1;
    }
    let summary: Vec<_> = counts
        .into_iter()
        .map(|(status, count)| format!("{count} {status}"))
        .collect();
    eprintln!("{}: {}", title, summary.join(" | "));
    crate::tui::run_list(title, rows, crate::tui::ListMode::Browse)?;
    Ok(true)
}

pub(crate) fn install_report(
    result: &crate::core::install::InstallResult,
) -> Vec<crate::tui::ListItem> {
    let mut rows = Vec::new();
    for (names, status) in [
        (&result.installed, "installed"),
        (&result.skipped_tracked, "already tracked"),
        (&result.skipped_existing, "already exists"),
    ] {
        rows.extend(names.iter().map(|name| crate::tui::ListItem {
            name: name.clone(),
            status: status.into(),
            ..crate::tui::ListItem::default()
        }));
    }
    rows
}
pub(crate) fn removal_report(names: &[String]) -> Vec<crate::tui::ListItem> {
    names
        .iter()
        .map(|name| crate::tui::ListItem {
            name: name.clone(),
            status: "removed".into(),
            ..crate::tui::ListItem::default()
        })
        .collect()
}
pub(crate) fn update_report(
    result: &crate::services::update_service::UpdateResult,
    verbose: bool,
) -> Vec<crate::tui::ListItem> {
    let mut rows = Vec::new();
    if verbose {
        for (infos, status) in [
            (&result.updated, "updated"),
            (&result.skipped, "up to date"),
        ] {
            rows.extend(infos.iter().map(|info| crate::tui::ListItem {
                name: info.name.clone(),
                version: info.version.clone(),
                status: status.into(),
                description: format!("{} -> {}", info.old_commit, info.new_commit),
                ..crate::tui::ListItem::default()
            }));
        }
        rows.extend(removal_report(&result.removed));
    }
    rows.extend(result.failures.iter().map(|failure| crate::tui::ListItem {
        name: failure.name.clone(),
        description: failure.reason.clone(),
        status: "failed".into(),
        ..crate::tui::ListItem::default()
    }));
    rows.extend(result.stale.iter().map(|name| crate::tui::ListItem {
        name: name.clone(),
        status: "missing on disk".into(),
        ..crate::tui::ListItem::default()
    }));
    rows
}

#[derive(serde::Serialize)]
struct JsonDoctor {
    skills: Vec<JsonSkill>,
}

#[derive(serde::Serialize)]
struct JsonSkill {
    name: String,
    readiness: String,
    requirements: Vec<JsonRequirement>,
    conflicts: Vec<JsonConflict>,
    hints: Vec<String>,
}

#[derive(serde::Serialize)]
struct JsonRequirement {
    command: String,
    version: Option<String>,
    readiness: String,
    constraints: Vec<String>,
    provenance: String,
}

#[derive(serde::Serialize)]
struct JsonConflict {
    command: String,
    sources: Vec<String>,
}

fn problem_word(check: &CommandCheck) -> String {
    match check.readiness {
        Readiness::Missing => "missing".to_string(),
        Readiness::Incompatible => check.installed_version.as_ref().map_or_else(
            || "incompatible".to_string(),
            |version| format!("incompatible (found {version})"),
        ),
        Readiness::Conflict => "conflicting".to_string(),
        _ => check.readiness.as_str().to_string(),
    }
}

fn constraints_suffix(check: &CommandCheck) -> String {
    if check.constraints.is_empty() {
        String::new()
    } else {
        format!(" {}", check.constraints.join(" "))
    }
}

/// One grouped problem: every skill failing the same command check.
struct ProblemGroup {
    command: String,
    word: String,
    suffix: String,
    skills: Vec<String>,
}

/// Human-readable diagnostics: only problems, grouped by command, each with
/// the exact step that fixes it. Healthy skills collapse into the summary
/// line; inferred guesses keep a compact section of their own. Hints are
/// machine-only (`--json`) — they are evidence snippets, not actions.
pub(crate) fn format_doctor(
    report: &crate::services::deps_service::DoctorReport,
    candidates: &[crate::services::deps_service::InstallCandidate],
    after_fix: bool,
) -> String {
    if report.skills.is_empty() {
        return "No skills to check.\n".to_string();
    }
    let total = report.skills.len();
    let unverifiable = report
        .skills
        .iter()
        .filter(|skill| skill.readiness == Readiness::Unknown)
        .count();

    let mut declared_groups: Vec<ProblemGroup> = Vec::new();
    let mut inferred_groups: Vec<ProblemGroup> = Vec::new();
    let mut conflicts: Vec<(String, Vec<String>)> = Vec::new();
    let mut conflict_skills: Vec<&str> = Vec::new();
    for skill in &report.skills {
        if !skill.conflicts.is_empty() {
            conflict_skills.push(skill.name.as_str());
        }
        for conflict in &skill.conflicts {
            match conflicts
                .iter_mut()
                .find(|(command, _)| *command == conflict.command)
            {
                Some((_, sources)) => {
                    for source in &conflict.requirements {
                        if !sources.contains(source) {
                            sources.push(source.clone());
                        }
                    }
                }
                None => conflicts.push((conflict.command.clone(), conflict.requirements.clone())),
            }
        }
        for check in &skill.checks {
            // Conflict readiness is rendered from the conflict list below,
            // which carries every requirement source; a bare check cannot.
            if !matches!(
                check.readiness,
                Readiness::Missing | Readiness::Incompatible
            ) {
                continue;
            }
            let groups = if check.declared {
                &mut declared_groups
            } else {
                &mut inferred_groups
            };
            let key = (
                check.command.clone(),
                problem_word(check),
                constraints_suffix(check),
            );
            match groups.iter_mut().find(|group| {
                (
                    group.command.as_str(),
                    group.word.as_str(),
                    group.suffix.as_str(),
                ) == (key.0.as_str(), key.1.as_str(), key.2.as_str())
            }) {
                Some(group) => group.skills.push(skill.name.clone()),
                None => groups.push(ProblemGroup {
                    command: key.0,
                    word: key.1,
                    suffix: key.2,
                    skills: vec![skill.name.clone()],
                }),
            }
        }
    }

    let problem_count = declared_groups.len() + conflicts.len();
    if problem_count == 0 && inferred_groups.is_empty() {
        let unverifiable_note = if unverifiable > 0 {
            format!(" ({unverifiable} unverifiable)")
        } else {
            String::new()
        };
        return if total == 1 {
            format!("✓ {} OK{unverifiable_note}.\n", report.skills[0].name)
        } else {
            format!("✓ All {total} skills OK{unverifiable_note}.\n")
        };
    }

    let affected: std::collections::HashSet<&str> = declared_groups
        .iter()
        .flat_map(|group| group.skills.iter().map(String::as_str))
        .chain(
            inferred_groups
                .iter()
                .flat_map(|group| group.skills.iter().map(String::as_str)),
        )
        .chain(conflict_skills.iter().copied())
        .collect();
    let unverifiable_note = if unverifiable > 0 {
        format!(" · {unverifiable} unverifiable")
    } else {
        String::new()
    };
    let mut out = if problem_count > 0 {
        format!(
            "✗ {problem_count} problem{} · {} skill{} affected · {total} checked{unverifiable_note}\n",
            if problem_count == 1 { "" } else { "s" },
            affected.len(),
            if affected.len() == 1 { "" } else { "s" },
        )
    } else {
        let inferred_count = inferred_groups.len();
        format!(
            "~ {inferred_count} inferred · {} skill{} affected · {total} checked{unverifiable_note}\n",
            affected.len(),
            if affected.len() == 1 { "" } else { "s" },
        )
    };

    let fix_for = |command: &str| -> String {
        match candidates.iter().find(|c| c.command == command) {
            Some(candidate) if after_fix => {
                format!("run manually: {}", candidate.plan.display_command())
            }
            Some(candidate) => format!(
                "{} (approve here with `tome doctor --fix`)",
                candidate.plan.display_command()
            ),
            None => format!("install `{command}` manually"),
        }
    };

    for group in &declared_groups {
        out.push_str(&format!(
            "\n✗ {}{} {} — affects: {}\n  Fix: {}\n",
            group.command,
            group.suffix,
            group.word,
            group.skills.join(", "),
            fix_for(&group.command),
        ));
    }
    for (command, sources) in &conflicts {
        let shown = sources
            .iter()
            .take(DOCTOR_CONFLICT_SOURCES_SHOWN)
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ");
        let more = if sources.len() > DOCTOR_CONFLICT_SOURCES_SHOWN {
            format!(
                " … (+{} more; full list in `tome doctor --json`)",
                sources.len() - DOCTOR_CONFLICT_SOURCES_SHOWN
            )
        } else {
            String::new()
        };
        out.push_str(&format!(
            "\n✗ {command} conflicting requirements: {shown}{more}\n  Fix: align the version ranges in those skills; nothing was installed for `{command}`.\n",
        ));
    }
    if !inferred_groups.is_empty() {
        out.push_str("\n~ Inferred from skill text (not declared; may be false positives):\n");
        for group in &inferred_groups {
            out.push_str(&format!(
                "  ~ {}{} {} — affects: {}\n",
                group.command,
                group.suffix,
                group.word,
                group.skills.join(", "),
            ));
        }
        out.push_str("  Full evidence: `tome doctor --json`.\n");
    }
    out
}

/// Print the problems-only doctor report (see `format_doctor`).
pub(crate) fn print_doctor(
    report: &crate::services::deps_service::DoctorReport,
    candidates: &[crate::services::deps_service::InstallCandidate],
    after_fix: bool,
) {
    print!("{}", format_doctor(report, candidates, after_fix));
}

fn truncate_hint(hint: &str) -> String {
    if hint.chars().count() <= DOCTOR_HINT_MAX_CHARS {
        hint.to_string()
    } else {
        let truncated: String = hint.chars().take(DOCTOR_HINT_MAX_CHARS).collect();
        format!("{truncated}…")
    }
}

/// Machine-readable dependency diagnostics.
pub(crate) fn doctor_json(
    report: &crate::services::deps_service::DoctorReport,
) -> anyhow::Result<String> {
    let skills = report
        .skills
        .iter()
        .map(|skill| JsonSkill {
            name: skill.name.clone(),
            readiness: skill.readiness.as_str().to_string(),
            requirements: skill
                .checks
                .iter()
                .map(|check| JsonRequirement {
                    command: check.command.clone(),
                    version: check.installed_version.clone(),
                    readiness: check.readiness.as_str().to_string(),
                    constraints: check.constraints.clone(),
                    provenance: if check.declared {
                        "declared".to_string()
                    } else {
                        "inferred".to_string()
                    },
                })
                .collect(),
            conflicts: skill
                .conflicts
                .iter()
                .map(|conflict| JsonConflict {
                    command: conflict.command.clone(),
                    sources: conflict.requirements.clone(),
                })
                .collect(),
            hints: skill.hints.iter().map(|hint| truncate_hint(hint)).collect(),
        })
        .collect();
    Ok(serde_json::to_string_pretty(&JsonDoctor { skills })?)
}

/// Requirement changes detected after a skill update.
pub(crate) fn print_requirement_changes(
    name: &str,
    changes: &[crate::services::deps_service::RequirementChange],
) {
    use crate::services::deps_service::ChangeKind;
    for change in changes {
        let marker = match change.kind {
            ChangeKind::Added => "+",
            ChangeKind::Removed => "-",
            ChangeKind::Changed => "↑",
        };
        let constraints = match change.kind {
            ChangeKind::Added => change.after.join(" "),
            ChangeKind::Removed => change.before.join(" "),
            ChangeKind::Changed => {
                format!("{} → {}", change.before.join(" "), change.after.join(" "))
            }
        };
        println!(
            "  {marker} {name}: {}{}",
            change.command,
            if constraints.is_empty() {
                String::new()
            } else {
                format!(" {constraints}")
            }
        );
    }
}

/// Short readiness summary for human list/add/update output.
pub(crate) fn print_dependency_summary(report: &crate::services::deps_service::DoctorReport) {
    if report.skills.is_empty() {
        return;
    }
    let mut counts = std::collections::BTreeMap::new();
    for skill in &report.skills {
        *counts.entry(skill.readiness.as_str()).or_insert(0_usize) += 1;
    }
    let summary = counts
        .iter()
        .map(|(status, count)| format!("{count} {status}"))
        .collect::<Vec<_>>()
        .join(", ");
    eprintln!("Dependencies: {summary}");
}

/// One outcome line for an installation attempt, with the manual command as
/// the way out when the automatic install did not happen (stderr).
pub(crate) fn format_fix_outcome(
    outcome: &crate::services::deps_service::FixOutcome,
    manual_fix: Option<&str>,
) -> String {
    match &outcome.reason {
        None => format!("  ✓ installed {}", outcome.command),
        Some(reason) if reason == CONSENT_REQUIRED => {
            let mut line = format!(
                "  ~ {} skipped: needs consent (interactive `tome doctor --fix` or matching --trust-source)",
                outcome.command
            );
            if let Some(command) = manual_fix {
                line.push_str(&format!("\n    Fix: run manually: {command}"));
            }
            line
        }
        Some(reason) => {
            let mut line = format!("  ✗ {} failed: {}", outcome.command, reason);
            if let Some(command) = manual_fix {
                line.push_str(&format!("\n    Fix: run manually: {command}"));
            }
            line
        }
    }
}

/// One outcome line for an installation attempt (stderr, keeping stdout clean).
pub(crate) fn print_fix_outcome(outcome: &crate::services::deps_service::FixOutcome) {
    eprintln!("{}", format_fix_outcome(outcome, None));
}

/// Outcome lines for an installation attempt, with manual commands from the
/// candidates as the fix path for anything not installed.
pub(crate) fn print_fix_outcomes(
    outcomes: &[crate::services::deps_service::FixOutcome],
    candidates: &[crate::services::deps_service::InstallCandidate],
) {
    for outcome in outcomes {
        let manual = candidates
            .iter()
            .find(|candidate| candidate.command == outcome.command)
            .map(|candidate| candidate.plan.display_command());
        eprintln!("{}", format_fix_outcome(outcome, manual.as_deref()));
    }
}

/// One-line tally of a `--fix` run, printed before the remaining problems.
pub(crate) fn format_fix_summary(outcomes: &[crate::services::deps_service::FixOutcome]) -> String {
    let installed = outcomes
        .iter()
        .filter(|outcome| outcome.reason.is_none())
        .count();
    let skipped = outcomes
        .iter()
        .filter(|outcome| outcome.reason.as_deref() == Some(CONSENT_REQUIRED))
        .count();
    let failed = outcomes.len() - installed - skipped;
    let mut parts = Vec::new();
    if installed > 0 {
        parts.push(format!("installed {installed}"));
    }
    if failed > 0 {
        parts.push(format!("failed {failed}"));
    }
    if skipped > 0 {
        parts.push(format!("skipped {skipped} (needs consent)"));
    }
    format!("Fix result: {}\n", parts.join(" · "))
}

/// Installation details without the confirmation prompt.
pub(crate) fn format_install_details(
    candidate: &crate::services::deps_service::InstallCandidate,
) -> String {
    format!(
        "Dependency {command} is not satisfied\n  Package:  {package}\n  Manager:  {manager}\n  Command:  {display}\n  Source:   {source}\n  Evidence: {evidence}",
        command = candidate.command,
        package = candidate.plan.package,
        manager = candidate.plan.manager.executable(),
        display = candidate.plan.display_command(),
        source = candidate.source,
        evidence = candidate.evidence,
    )
}

/// Show the package, manager, evidence and exact command before asking consent.
pub(crate) fn format_install_offer(
    candidate: &crate::services::deps_service::InstallCandidate,
) -> String {
    format!("{}\nInstall? [y/N] ", format_install_details(candidate))
}

/// One-line announcement before an already-consented install runs.
pub(crate) fn print_install_announce(candidate: &crate::services::deps_service::InstallCandidate) {
    eprintln!(
        "  → {}: {}",
        candidate.command,
        candidate.plan.display_command()
    );
}

/// Ask interactive consent for one installation candidate.
pub(crate) fn confirm_install(
    candidate: &crate::services::deps_service::InstallCandidate,
) -> anyhow::Result<bool> {
    use std::io::Write;
    eprint!("{}", format_install_offer(candidate));
    std::io::stderr().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(answer.trim().eq_ignore_ascii_case("y"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_installed() {
        let out = format_installed("my-skill");
        assert!(out.contains("Installed"));
        assert!(out.contains("my-skill"));
        assert!(out.contains(&style::styled(GREEN, check_mark())));
    }

    #[test]
    fn test_format_installed_bold_name() {
        let out = format_installed("my-skill");
        assert!(out.contains(&format!("{}{}", style::BOLD, "my-skill")));
    }

    #[test]
    fn test_format_installed_multi_single() {
        let names = vec!["alpha".to_string()];
        let out = format_installed_multi(&names);
        assert!(out.contains("Installed 1 skills"));
        assert!(out.contains("    alpha"));
    }

    #[test]
    fn test_format_installed_multi_multiple() {
        let names = vec!["alpha".to_string(), "beta".to_string(), "gamma".to_string()];
        let out = format_installed_multi(&names);
        assert!(out.contains("Installed 3 skills"));
        assert!(out.contains("    alpha"));
        assert!(out.contains("    beta"));
        assert!(out.contains("    gamma"));
    }

    #[test]
    fn test_format_installed_multi_starts_with_newline() {
        let out = format_installed_multi(&["a".to_string()]);
        assert!(out.starts_with('\n'));
    }

    #[test]
    fn test_format_installed_multi_ends_with_newline() {
        let out = format_installed_multi(&["a".to_string()]);
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn test_format_updated_no_version() {
        let out = format_updated("my-skill", "", "abc1234", "def5678");
        assert!(out.contains("Updated: my-skill"));
        assert!(out.contains("(abc1234 -> def5678)"));
        assert!(!out.contains("v1"));
    }

    #[test]
    fn test_format_updated_with_version() {
        let out = format_updated("my-skill", "v1.2.3", "abc1234", "def5678");
        assert!(out.contains("Updated: my-skill v1.2.3"));
        assert!(out.contains("(abc1234 -> def5678)"));
    }

    #[test]
    fn test_format_up_to_date_with_commit() {
        let out = format_up_to_date("my-skill", "abc1234");
        assert!(out.contains("Already up to date: my-skill"));
        assert!(out.contains("(abc1234)"));
    }

    #[test]
    fn test_format_up_to_date_with_file_marker() {
        let out = format_up_to_date("my-skill", "file");
        assert!(out.contains("Already up to date: my-skill"));
        assert!(out.contains("(file)"));
        assert!(!out.contains("(file "));
    }

    #[test]
    fn test_format_up_to_date_with_empty_marker() {
        // Empty marker treated as file marker (defensive)
        let out = format_up_to_date("my-skill", "");
        assert!(out.contains("(file)"));
    }

    #[test]
    fn test_format_up_to_date_uses_dim_color() {
        let out = format_up_to_date("my-skill", "abc");
        assert!(out.contains(&style::styled(DIM, check_mark())));
    }

    #[test]
    fn test_format_file_updated() {
        let out = format_file_updated("my-skill");
        assert!(out.contains("Updated: my-skill (file)"));
    }

    #[test]
    fn test_format_failed() {
        let out = format_failed("my-skill", "update", "download failed");
        assert!(out.contains("Failed to update my-skill: download failed"));
        assert!(out.contains(&style::styled(YELLOW, cross_mark())));
    }

    #[test]
    fn test_format_removed() {
        let out = format_removed("dead-skill");
        assert!(out.contains("Removed dead-skill"));
    }

    #[test]
    fn test_format_skipped_tracked() {
        let out = format_skipped_tracked("my-skill");
        assert!(out.contains("my-skill is already installed"));
        assert!(out.contains("--force"));
    }

    #[test]
    fn test_format_skipped_existing() {
        let out = format_skipped_existing("my-skill");
        assert!(out.contains("my-skill directory exists"));
        assert!(out.contains("not tracked"));
        assert!(out.contains("--force"));
    }

    #[test]
    fn test_format_skipped_existing_uses_warning_mark() {
        let out = format_skipped_existing("my-skill");
        assert!(out.contains(&style::styled(YELLOW, warning_mark())));
    }

    #[test]
    fn test_format_stale_header() {
        let names = vec!["a".to_string(), "b".to_string()];
        let out = format_stale_header(2, &names);
        assert!(out.contains("Skipping 2 stale entries"));
        assert!(out.contains("a, b"));
    }

    #[test]
    fn test_summary_line_restores_frame_color_after_styled_segments() {
        let plain = "1 updated \u{00b7} 141 up to date";
        let styled = format!(
            "{} \u{00b7} {}",
            style::styled(GREEN, "1 updated"),
            style::styled(DIM, "141 up to date")
        );
        let rendered = format_summary_line(plain, &styled);
        let content_end = rendered.rfind(style::RESET).unwrap() + style::RESET.len();

        assert!(
            rendered[content_end..].starts_with(CYAN),
            "expected cyan frame after styled content, got {:?}",
            &rendered[content_end..]
        );
    }
    #[test]
    fn scalable_reports_use_browser_only_for_long_interactive_output() {
        assert!(report_is_long(500, 24, true));
        assert!(!report_is_long(500, 24, false));
        assert!(!report_is_long(2, 24, true));
    }

    #[test]
    fn scalable_install_and_removal_reports_keep_every_status_and_name() {
        let result = crate::core::install::InstallResult {
            installed: vec!["alpha".into()],
            skipped_tracked: vec!["beta".into()],
            skipped_existing: vec!["gamma".into()],
        };
        let rows = install_report(&result);
        assert_eq!(
            rows.iter()
                .map(|r| (r.name.as_str(), r.status.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("alpha", "installed"),
                ("beta", "already tracked"),
                ("gamma", "already exists")
            ]
        );
        assert_eq!(removal_report(&["beta".into()])[0].name, "beta");
    }

    #[test]
    fn scalable_update_report_keeps_failures_and_stale_names_in_compact_mode() {
        use crate::services::update_service::*;
        let result = UpdateResult {
            failures: vec![UpdateFailure {
                name: "broken".into(),
                reason: "network timeout".into(),
            }],
            stale: vec!["missing".into()],
            removed: vec!["deleted".into()],
            ..UpdateResult::default()
        };
        let rows = update_report(&result, false);
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .any(|r| r.name == "broken" && r.description.contains("network timeout"))
        );
        assert!(
            rows.iter()
                .any(|r| r.name == "missing" && r.status == "missing on disk")
        );
        assert_eq!(update_report(&result, true).len(), 3);
    }

    fn doctor_report(
        skills: Vec<crate::services::deps_service::SkillReport>,
    ) -> crate::services::deps_service::DoctorReport {
        crate::services::deps_service::DoctorReport { skills }
    }

    fn skill_report(
        name: &str,
        readiness: crate::core::deps::probe::Readiness,
        checks: Vec<crate::core::deps::probe::CommandCheck>,
    ) -> crate::services::deps_service::SkillReport {
        crate::services::deps_service::SkillReport {
            name: name.to_string(),
            readiness,
            checks,
            conflicts: Vec::new(),
            hints: vec![format!("long evidence paragraph for {name}")],
        }
    }

    fn check(
        command: &str,
        readiness: crate::core::deps::probe::Readiness,
        declared: bool,
    ) -> crate::core::deps::probe::CommandCheck {
        crate::core::deps::probe::CommandCheck {
            command: command.to_string(),
            readiness,
            installed_version: None,
            constraints: vec![">=2".to_string()],
            declared,
        }
    }

    #[test]
    fn doctor_human_output_shows_only_declared_problem_with_fix_path() {
        use crate::core::deps::probe::Readiness;
        use crate::services::deps_service::SkillReport;
        let candidate = crate::services::deps_service::InstallCandidate {
            command: "absent-tool".into(),
            plan: crate::core::deps::install::InstallPlan {
                manager: crate::core::deps::install::Manager::Bun,
                ecosystem: "npm".into(),
                package: "absent-tool".into(),
                args: vec!["add".into(), "-g".into(), "absent-tool".into()],
            },
            retry_plan: None,
            declared: true,
            source: "owner/repo".into(),
            evidence: "declared".into(),
        };
        let report = doctor_report(vec![
            skill_report("healthy", Readiness::None, Vec::new()),
            SkillReport {
                readiness: Readiness::Missing,
                ..skill_report(
                    "demo",
                    Readiness::Missing,
                    vec![check("absent-tool", Readiness::Missing, true)],
                )
            },
        ]);
        let out = format_doctor(&report, &[candidate], false);
        assert!(out.contains("1 problem"), "{out}");
        assert!(out.contains("demo"), "{out}");
        assert!(out.contains("missing"), "{out}");
        assert!(out.contains("bun add -g absent-tool"), "{out}");
        assert!(out.contains("tome doctor --fix"), "{out}");
        assert!(!out.contains("healthy"), "{out}");
        assert!(!out.contains("hints"), "{out}");
        assert!(!out.contains("evidence paragraph"), "{out}");
    }

    #[test]
    fn doctor_human_output_all_ok_is_one_line() {
        use crate::core::deps::probe::Readiness;
        let report = doctor_report(vec![
            skill_report("alpha", Readiness::Ready, Vec::new()),
            skill_report("beta", Readiness::None, Vec::new()),
        ]);
        assert_eq!(format_doctor(&report, &[], false), "✓ All 2 skills OK.\n");
    }

    #[test]
    fn doctor_human_output_separates_inferred_problems_without_a_fix_line() {
        use crate::core::deps::probe::Readiness;
        let report = doctor_report(vec![skill_report(
            "demo",
            Readiness::Missing,
            vec![check("is", Readiness::Missing, false)],
        )]);
        let out = format_doctor(&report, &[], false);
        assert!(out.contains("~ 1 inferred · 1 skill affected"), "{out}");
        assert!(!out.contains("0 problems"), "{out}");
        assert!(out.contains("Inferred"), "{out}");
        assert!(out.contains("is >=2 missing — affects: demo"), "{out}");
        assert!(!out.contains("Fix:"), "{out}");
    }

    #[test]
    fn doctor_human_output_caps_conflict_sources() {
        use crate::core::deps::probe::Readiness;
        use crate::services::deps_service::SkillReport;
        let sources = (0..5)
            .map(|index| format!("skill{index} (declared): node >={index}"))
            .collect::<Vec<_>>();
        let report = doctor_report(vec![SkillReport {
            readiness: Readiness::Conflict,
            conflicts: vec![crate::core::deps::Conflict {
                command: "node".into(),
                requirements: sources,
            }],
            ..skill_report("demo", Readiness::Conflict, Vec::new())
        }]);
        let out = format_doctor(&report, &[], false);
        assert!(out.contains("1 problem"), "{out}");
        assert!(out.contains("skill0"), "{out}");
        assert!(out.contains("skill2"), "{out}");
        assert!(!out.contains("skill3"), "{out}");
        assert!(out.contains("(+2 more"), "{out}");
        assert!(out.contains("align the version ranges"), "{out}");
    }

    #[test]
    fn doctor_json_truncates_long_hints() {
        use crate::core::deps::probe::Readiness;
        let long = "x".repeat(500);
        let report = doctor_report(vec![crate::services::deps_service::SkillReport {
            hints: vec![long],
            ..skill_report("demo", Readiness::Ready, Vec::new())
        }]);
        let json = doctor_json(&report).unwrap();
        assert!(!json.contains(&"x".repeat(200)), "{json}");
        assert!(json.contains('…'), "{json}");
    }

    #[test]
    fn fix_outcome_failed_carries_manual_fix_and_summary_tally() {
        use crate::services::deps_service::FixOutcome;
        let failed = FixOutcome {
            command: "absent-tool".into(),
            installed: false,
            reason: Some("Installation command failed: bun add -g absent-tool".into()),
        };
        let line = format_fix_outcome(&failed, Some("bun add -g absent-tool"));
        assert!(line.contains("failed"), "{line}");
        assert!(
            line.contains("Fix: run manually: bun add -g absent-tool"),
            "{line}"
        );

        let installed = FixOutcome {
            command: "other".into(),
            installed: true,
            reason: None,
        };
        let skipped = FixOutcome {
            command: "third".into(),
            installed: false,
            reason: Some(CONSENT_REQUIRED.into()),
        };
        let summary = format_fix_summary(&[installed, failed, skipped]);
        assert_eq!(
            summary,
            "Fix result: installed 1 · failed 1 · skipped 1 (needs consent)\n"
        );
    }

    #[test]
    fn install_offer_shows_package_manager_command_source_and_evidence() {
        use crate::core::deps::install::{InstallPlan, Manager};
        use crate::services::deps_service::InstallCandidate;
        let candidate = InstallCandidate {
            command: "giftsofprometheus".into(),
            plan: InstallPlan {
                manager: Manager::Bun,
                ecosystem: "npm".into(),
                package: "@giftsofprometheus/cli".into(),
                args: vec!["add".into(), "-g".into(), "@giftsofprometheus/cli".into()],
            },
            retry_plan: None,
            declared: false,
            source: "giftsofprometheus/giftsofprometheus-cli".into(),
            evidence: "Setup command".into(),
        };
        let offer = format_install_offer(&candidate);
        for expected in [
            "giftsofprometheus",
            "@giftsofprometheus/cli",
            "Manager:  bun",
            "bun add -g @giftsofprometheus/cli",
            "giftsofprometheus/giftsofprometheus-cli",
            "Setup command",
            "[y/N]",
        ] {
            assert!(offer.contains(expected), "missing {expected}: {offer}");
        }
    }
}
