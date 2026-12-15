use anyhow::{Context, Result};
use crossterm::terminal;
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

use crate::core::manifest::Manifest;
use crate::core::parse_source;
use crate::style::{self, BOLD, CYAN, DIM};

pub fn execute(json: bool, skills_dir: &Path, manifest_path: &Path) -> Result<()> {
    execute_options(json, false, false, skills_dir, manifest_path)
}

pub fn execute_options(
    json: bool,
    plain: bool,
    no_deps: bool,
    skills_dir: &Path,
    manifest_path: &Path,
) -> Result<()> {
    // 1. Load or rebuild manifest
    let (manifest, was_rebuilt) = if !manifest_path.exists() {
        let rebuilt = Manifest::rebuild_from_directory(skills_dir)?;
        if json {
            // Continue silently — manifest will be saved at the end if skills exist
        } else if rebuilt.is_empty() {
            println!("No skills installed.");
            return Ok(());
        } else {
            eprintln!(
                "No manifest found. Rebuilt from {} skill(s) in directory.",
                rebuilt.skill_names().len()
            );
        }
        (rebuilt, true)
    } else {
        (Manifest::load(manifest_path)?, false)
    };

    // 2. Check for stale entries (report but don't remove to preserve data)
    let stale = manifest.find_stale(skills_dir);
    if !stale.is_empty() {
        eprintln!(
            "Warning: {} manifest {} not found on disk: {}",
            stale.len(),
            if stale.len() == 1 { "entry" } else { "entries" },
            if crate::tui::automatic_available() {
                "see inventory for missing skills".into()
            } else {
                stale.join(", ")
            }
        );
    }

    // 3. Scan for untracked skills
    let untracked = scan_untracked_skills(skills_dir, &manifest)?;

    // Persist a rebuilt inventory before entering an interactive session.
    if was_rebuilt {
        manifest.save(manifest_path)?;
    }
    let dependency_service = if no_deps || json {
        None
    } else {
        Some(crate::services::DependencyService::with_manifest_path(
            skills_dir.to_path_buf(),
            manifest_path.to_path_buf(),
        ))
    };
    let mut dependency_session = dependency_service
        .as_ref()
        .and_then(super::deps::open_session);
    if json {
        output_json(&manifest, &untracked)?;
    } else if !plain
        && crate::tui::automatic_available()
        && !(manifest.is_empty() && untracked.is_empty())
    {
        let mut rows = build_rows(&manifest, &stale, &untracked);
        if let Some(session) = dependency_session.as_mut() {
            super::deps::annotate_rows(session, &mut rows);
        }
        manage_inventory(skills_dir, manifest_path, rows, dependency_session.as_mut())?;
    } else {
        output_table(&manifest, &untracked);
        if let Some(service) = &dependency_service
            && !manifest.is_empty()
        {
            super::deps::print_readiness_summary(service);
        }
    }

    Ok(())
}

/// Tracked inventory only; mutation pickers must never offer unowned directories.
pub(crate) fn manifest_rows(manifest: &Manifest) -> Vec<crate::tui::ListItem> {
    let mut rows: Vec<_> = manifest
        .all_skills()
        .into_iter()
        .map(|(name, entry)| crate::tui::ListItem {
            name: name.into(),
            description: entry.description.clone(),
            source: parse_source::repo_label(&entry.source).into(),
            version: display_version(&entry.version).into(),
            status: "tracked".into(),
            readiness: None,
            selected: false,
            removable: true,
        })
        .collect();
    rows.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.cmp(&b.name)));
    rows
}

fn build_rows(
    manifest: &Manifest,
    stale: &[String],
    untracked: &[UntrackedSkill],
) -> Vec<crate::tui::ListItem> {
    let mut rows = manifest_rows(manifest);
    for row in &mut rows {
        if stale.contains(&row.name) {
            row.status = "tracked; missing on disk".into();
        }
    }
    rows.extend(untracked.iter().map(|skill| crate::tui::ListItem {
        name: skill.name.clone(),
        description: skill.description.clone(),
        version: display_version(&skill.version).into(),
        source: "no repository".into(),
        status: "untracked".into(),
        readiness: None,
        selected: false,
        removable: false,
    }));
    rows
}

fn inventory_rows(skills_dir: &Path, manifest_path: &Path) -> Result<Vec<crate::tui::ListItem>> {
    let manifest = Manifest::load(manifest_path)?;
    let stale = manifest.find_stale(skills_dir);
    let untracked = scan_untracked_skills(skills_dir, &manifest)?;
    Ok(build_rows(&manifest, &stale, &untracked))
}

/// Interactive inventory: mark skills and remove them in place, batch or single.
fn manage_inventory(
    skills_dir: &Path,
    manifest_path: &Path,
    mut rows: Vec<crate::tui::ListItem>,
    mut dependency_session: Option<&mut crate::services::deps_service::DependencySession>,
) -> Result<()> {
    use crate::tui::{ListMode, ListOutcome, ListResume};
    let service = crate::services::SkillService::with_manifest_path(
        skills_dir.to_path_buf(),
        manifest_path.to_path_buf(),
    );
    let mut resume = ListResume::default();
    loop {
        let (outcome, session) =
            crate::tui::run_list_resuming("Installed skills", &mut rows, ListMode::Manage, resume)?;
        if outcome == ListOutcome::InstallDependencies {
            let old = std::mem::take(&mut rows);
            let notice = match (session.focus.as_deref(), dependency_session.as_deref_mut()) {
                (Some(name), Some(dependencies)) => {
                    super::deps::install_for_skill(dependencies, name)
                        .unwrap_or_else(|error| format!("{name}: {error:#}"))
                }
                (Some(name), None) => format!("{name}: dependency checks disabled"),
                (None, _) => "No focused skill".into(),
            };
            rows = inventory_rows(skills_dir, manifest_path)?;
            if let Some(dependencies) = dependency_session.as_deref_mut() {
                super::deps::annotate_rows(dependencies, &mut rows);
            }
            resume = session;
            resume.focus = resume_focus(&old, &rows, resume.focus.as_deref());
            resume.notice = Some(notice);
            if rows.is_empty() {
                println!("No skills installed.");
                break;
            }
            continue;
        }
        if outcome != ListOutcome::Remove {
            break;
        }
        // Only owned rows enter the batch: a stale mark on an untracked row
        // must not make the whole transactional removal fail.
        let names: Vec<String> = rows
            .iter()
            .filter(|r| r.selected && r.removable)
            .map(|r| r.name.clone())
            .collect();
        if names.is_empty() {
            for row in &mut rows {
                row.selected = false;
            }
            resume = ListResume {
                notice: Some("Nothing removable is marked".into()),
                ..session
            };
            continue;
        }
        let removed = service.remove_selected(&names)?;
        let old = std::mem::take(&mut rows);
        rows = inventory_rows(skills_dir, manifest_path)?;
        if let Some(dependencies) = dependency_session.as_deref_mut() {
            if let Err(error) = dependencies.reload() {
                super::deps::warn_dependency_error(error);
            }
            super::deps::annotate_rows(dependencies, &mut rows);
        }
        resume = session;
        resume.focus = resume_focus(&old, &rows, resume.focus.as_deref());
        resume.notice = Some(format!("Removed {} skill(s)", removed.len()));
        if resume.focus.is_none() {
            resume.focus = rows.first().map(|r| r.name.clone());
        }
        if rows.is_empty() {
            println!("No skills installed.");
            break;
        }
    }
    Ok(())
}

/// Keep the cursor near the action: the focused row if it survived, else the
/// nearest surviving neighbour in row order (forward first, then backward).
/// A neighbour hidden by the restored filter leaves the cursor on the first
/// visible match.
fn resume_focus(
    old: &[crate::tui::ListItem],
    new: &[crate::tui::ListItem],
    focused: Option<&str>,
) -> Option<String> {
    let focused = focused?;
    if new.iter().any(|r| r.name == focused) {
        return Some(focused.to_string());
    }
    let pos = old.iter().position(|r| r.name == focused)?;
    old[pos + 1..]
        .iter()
        .chain(old[..pos].iter().rev())
        .find(|r| new.iter().any(|n| n.name == r.name))
        .map(|r| r.name.clone())
}

fn scan_untracked_skills(skills_dir: &Path, manifest: &Manifest) -> Result<Vec<UntrackedSkill>> {
    let mut untracked = Vec::new();

    for skill in crate::core::scan::scan_skills_dir(skills_dir)? {
        // Skip if already in manifest
        if manifest.is_tracked(&skill.dir_name) {
            continue;
        }

        // Check if tracked by frontmatter name too
        if manifest.is_tracked(&skill.frontmatter.name) {
            continue;
        }
        untracked.push(UntrackedSkill {
            name: skill.frontmatter.name,
            description: skill.frontmatter.description,
            version: skill
                .frontmatter
                .version
                .unwrap_or(NO_VERSION_SENTINEL.into()),
        });
    }

    Ok(untracked)
}

fn display_version(v: &str) -> &str {
    if v.is_empty() || v == NO_VERSION_SENTINEL {
        "-"
    } else {
        v
    }
}

struct TableWidths {
    name: usize,
    version: usize,
    tracked: usize,
}

impl TableWidths {
    const TRACKED_WIDTH: usize = 7;
    const GAPS: usize = 2;
    const MIN_NAME_WIDTH: usize = 6;
    const MIN_VERSION_WIDTH: usize = 9;
    const MAX_NAME_WIDTH: usize = 80;
    const MAX_VERSION_WIDTH: usize = 15;
    const MIN_SLACK_NAME: usize = 16;

    fn calculate(manifest: &Manifest, untracked: &[UntrackedSkill], term_width: usize) -> Self {
        let mut max_name = Self::MIN_NAME_WIDTH;
        let mut max_version = Self::MIN_VERSION_WIDTH;

        for (name, entry) in manifest.all_skills() {
            max_name = max_name.max(name.len());
            max_version = max_version.max(display_version(&entry.version).len());
        }
        for skill in untracked {
            max_name = max_name.max(skill.name.len());
            max_version = max_version.max(display_version(&skill.version).len());
        }

        let mut name_w = max_name.min(Self::MAX_NAME_WIDTH);
        let version_w = max_version.min(Self::MAX_VERSION_WIDTH);

        let total = name_w + version_w + Self::TRACKED_WIDTH + Self::GAPS;
        if total > term_width.saturating_sub(1) {
            let overflow = total - term_width.saturating_sub(1);
            let name_slack = name_w.saturating_sub(Self::MIN_SLACK_NAME);
            let cut_name = overflow.min(name_slack);
            name_w -= cut_name;
        }

        TableWidths {
            name: name_w,
            version: version_w,
            tracked: Self::TRACKED_WIDTH,
        }
    }

    fn total(&self) -> usize {
        self.name + self.version + self.tracked + Self::GAPS
    }
}

fn output_table(manifest: &Manifest, untracked: &[UntrackedSkill]) {
    if manifest.is_empty() && untracked.is_empty() {
        println!("No skills installed.");
        return;
    }

    let (cols, _) = terminal::size().unwrap_or((TABLE_FALLBACK_COLS, DEFAULT_ROWS));
    let w = TableWidths::calculate(manifest, untracked, cols as usize);

    // Build rows and group by source
    let mut groups: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();

    for (name, entry) in manifest.all_skills() {
        let label = parse_source::repo_label(&entry.source);
        groups.entry(label.to_string()).or_default().push((
            name.to_string(),
            entry.version.clone(),
            true,
        ));
    }

    for skill in untracked {
        groups.entry(String::new()).or_default().push((
            skill.name.clone(),
            skill.version.clone(),
            false,
        ));
    }

    // Sort skills within each group by name
    for rows in groups.values_mut() {
        rows.sort_by(|a, b| a.0.cmp(&b.0));
    }

    // Print header
    println!(
        "{:<name_w$} {:<version_w$} {:<tracked_w$}",
        "NAME",
        "VERSION",
        "TRACKED",
        name_w = w.name,
        version_w = w.version,
        tracked_w = w.tracked,
    );
    println!("{}", "-".repeat(w.total()));

    // Print tracked groups (non-empty key = has source)
    let mut first_tracked = true;
    for (source, rows) in &groups {
        if source.is_empty() {
            continue;
        }
        if first_tracked {
            first_tracked = false;
        } else {
            println!();
        }
        println!("{}{}── {} ──{}", BOLD, CYAN, source, style::RESET,);
        for (name, version, tracked) in rows {
            let tracked_str = if *tracked { "yes" } else { "no" };
            println!(
                "{:<name_w$} {:<version_w$} {:<tracked_w$}",
                crate::style::truncate_with_ellipsis(name, w.name),
                crate::style::truncate_with_ellipsis(display_version(version), w.version),
                tracked_str,
                name_w = w.name,
                version_w = w.version,
                tracked_w = w.tracked,
            );
        }
    }

    // Print untracked group (empty key)
    if let Some(rows) = groups.get(&String::new())
        && !rows.is_empty()
    {
        println!();
        println!("{}", style::styled(DIM, "── no repository ──"),);
        for (name, version, _) in rows {
            println!(
                "{:<name_w$} {:<version_w$} {:<tracked_w$}",
                crate::style::truncate_with_ellipsis(name, w.name),
                crate::style::truncate_with_ellipsis(display_version(version), w.version),
                "no",
                name_w = w.name,
                version_w = w.version,
                tracked_w = w.tracked,
            );
        }
    }
}

fn output_json(manifest: &Manifest, untracked: &[UntrackedSkill]) -> Result<()> {
    #[derive(Serialize)]
    struct JsonSkill {
        name: String,
        version: String,
        source: String,
        tracked: bool,
        description: String,
    }

    let mut skills: Vec<JsonSkill> = Vec::new();

    for (name, entry) in manifest.all_skills() {
        skills.push(JsonSkill {
            name: name.to_string(),
            version: entry.version.clone(),
            source: entry.source.clone(),
            tracked: true,
            description: entry.description.clone(),
        });
    }

    for skill in untracked {
        skills.push(JsonSkill {
            name: skill.name.clone(),
            version: skill.version.clone(),
            source: "?".to_string(),
            tracked: false,
            description: skill.description.clone(),
        });
    }

    let output = serde_json::to_string(&skills).context("Failed to serialize output")?;
    println!("{}", output);
    Ok(())
}

const NO_VERSION_SENTINEL: &str = "0.0.0";
const TABLE_FALLBACK_COLS: u16 = 100;
const DEFAULT_ROWS: u16 = 24;

struct UntrackedSkill {
    name: String,
    description: String,
    version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::manifest::SkillEntry;
    use crate::testutil;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn test_list_empty_skills_dir() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let manifest_path = skills_dir.join(".skills.json");
        fs::write(&manifest_path, r#"{"version":1,"skills":{}}"#).unwrap();

        let result = execute(false, &skills_dir, &manifest_path);
        assert!(result.is_ok());
    }

    #[test]
    fn test_list_rebuild_table_output() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join("Orphan")).unwrap();
        fs::write(
            skills_dir.join("Orphan").join("SKILL.md"),
            "---\nname: Orphan\ndescription: no manifest\n---\n",
        )
        .unwrap();
        // No .skills.json
        let manifest_path = skills_dir.join(".skills.json");

        let result = execute(false, &skills_dir, &manifest_path);
        assert!(result.is_ok());
        assert!(manifest_path.exists());
    }

    #[test]
    fn test_list_table_with_tracked_and_untracked() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join("Tracked")).unwrap();
        fs::write(
            skills_dir.join("Tracked").join("SKILL.md"),
            "---\nname: Tracked\ndescription: t\n---\n",
        )
        .unwrap();
        fs::create_dir_all(skills_dir.join("Untracked")).unwrap();
        fs::write(
            skills_dir.join("Untracked").join("SKILL.md"),
            "---\nname: Untracked\ndescription: u\n---\n",
        )
        .unwrap();

        let manifest_path = skills_dir.join(".skills.json");
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "Tracked",
            SkillEntry::new("test/repo", "", &testutil::make_fm("Tracked"), "abc", "url"),
        );
        manifest.save(&manifest_path).unwrap();

        let result = execute(false, &skills_dir, &manifest_path);
        assert!(result.is_ok());
    }

    #[test]
    fn test_list_nonexistent_skills_dir() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("nonexistent");
        let manifest_path = temp.path().join(".skills.json");
        fs::write(&manifest_path, r#"{"version":1,"skills":{}}"#).unwrap();

        let result = execute(false, &skills_dir, &manifest_path);
        assert!(result.is_ok());
    }

    #[test]
    fn test_list_stale_cleanup() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let manifest_path = skills_dir.join(".skills.json");

        // Manifest references a skill that doesn't exist on disk
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "Ghost",
            SkillEntry::new("test/repo", "", &testutil::make_fm("Ghost"), "abc", "url"),
        );
        manifest.save(&manifest_path).unwrap();

        let result = execute(false, &skills_dir, &manifest_path);
        assert!(result.is_ok());

        // Verify ghost is preserved (not removed) to avoid data loss
        let loaded = Manifest::load(&manifest_path).unwrap();
        assert!(
            loaded.is_tracked("Ghost"),
            "Stale entry preserved to avoid data loss"
        );
    }

    #[test]
    fn test_scan_untracked_with_empty_dir() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let manifest = Manifest::new();

        let untracked = scan_untracked_skills(&skills_dir, &manifest).unwrap();
        assert!(untracked.is_empty());
    }

    #[test]
    fn test_scan_untracked_skips_dot_dirs() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join(".hidden")).unwrap();
        fs::write(
            skills_dir.join(".hidden").join("SKILL.md"),
            "---\nname: Hidden\ndescription: d\n---\n",
        )
        .unwrap();
        let manifest = Manifest::new();

        let untracked = scan_untracked_skills(&skills_dir, &manifest).unwrap();
        assert!(untracked.is_empty());
    }

    #[test]
    fn test_scan_untracked_skips_dirs_without_skill_md() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join("no-skill")).unwrap();
        fs::write(skills_dir.join("no-skill").join("README.md"), "not a skill").unwrap();
        let manifest = Manifest::new();

        let untracked = scan_untracked_skills(&skills_dir, &manifest).unwrap();
        assert!(untracked.is_empty());
    }

    #[test]
    fn test_scan_untracked_tracks_by_frontmatter_name() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(skills_dir.join("dir-name")).unwrap();
        fs::write(
            skills_dir.join("dir-name").join("SKILL.md"),
            "---\nname: FmName\ndescription: d\n---\n",
        )
        .unwrap();
        let mut manifest = Manifest::new();
        // Track by frontmatter name (not dir name)
        manifest.add_skill(
            "FmName",
            SkillEntry::new("test/repo", "", &testutil::make_fm("FmName"), "abc", "url"),
        );

        let untracked = scan_untracked_skills(&skills_dir, &manifest).unwrap();
        assert!(untracked.is_empty());
    }

    #[test]
    fn test_output_json_with_both_types() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        fs::create_dir_all(&skills_dir).unwrap();
        let manifest_path = skills_dir.join(".skills.json");

        let mut manifest = Manifest::new();
        manifest.add_skill(
            "Tracked",
            SkillEntry::new("test/repo", "", &testutil::make_fm("Tracked"), "abc", "url"),
        );
        manifest.save(&manifest_path).unwrap();

        fs::create_dir_all(skills_dir.join("Manual")).unwrap();
        fs::write(
            skills_dir.join("Manual").join("SKILL.md"),
            "---\nname: Manual\ndescription: m\n---\n",
        )
        .unwrap();

        let result = execute(true, &skills_dir, &manifest_path);
        assert!(result.is_ok());
    }

    fn row(name: &str) -> crate::tui::ListItem {
        crate::tui::ListItem {
            name: name.into(),
            ..crate::tui::ListItem::default()
        }
    }

    #[test]
    fn test_build_rows_ownership_and_stale_status() {
        let mut manifest = Manifest::new();
        manifest.add_skill(
            "Tracked",
            SkillEntry::new("test/repo", "", &testutil::make_fm("Tracked"), "abc", "url"),
        );
        manifest.add_skill(
            "Ghost",
            SkillEntry::new("test/repo", "", &testutil::make_fm("Ghost"), "abc", "url"),
        );
        let untracked = vec![UntrackedSkill {
            name: "Manual".into(),
            description: "m".into(),
            version: NO_VERSION_SENTINEL.into(),
        }];
        let rows = build_rows(&manifest, &["Ghost".to_string()], &untracked);
        let tracked = rows.iter().find(|r| r.name == "Tracked").unwrap();
        assert!(tracked.removable);
        let ghost = rows.iter().find(|r| r.name == "Ghost").unwrap();
        assert!(ghost.removable);
        assert_eq!(ghost.status, "tracked; missing on disk");
        let manual = rows.iter().find(|r| r.name == "Manual").unwrap();
        assert!(!manual.removable);
        assert_eq!(manual.status, "untracked");
        assert_eq!(manual.version, "-");
    }

    #[test]
    fn test_resume_focus_keeps_surviving_focused_row() {
        let old = vec![row("a"), row("b")];
        let new = vec![row("a"), row("b")];
        assert_eq!(resume_focus(&old, &new, Some("b")).as_deref(), Some("b"));
        assert_eq!(resume_focus(&old, &new, None), None);
        assert_eq!(resume_focus(&old, &new, Some("missing")), None);
    }

    #[test]
    fn test_resume_focus_falls_forward_then_backward() {
        let old = vec![row("a"), row("b"), row("c")];
        let new = vec![row("a"), row("c")];
        assert_eq!(resume_focus(&old, &new, Some("b")).as_deref(), Some("c"));
        let only_a = vec![row("a")];
        assert_eq!(resume_focus(&old, &only_a, Some("c")).as_deref(), Some("a"));
        assert_eq!(resume_focus(&old, &[], Some("b")), None);
    }

    #[test]
    fn test_inventory_rows_reflects_removal() {
        let temp = TempDir::new().unwrap();
        let skills_dir = temp.path().join("skills");
        let manifest_path = skills_dir.join(".skills.json");
        let mut manifest = Manifest::new();
        for name in ["One", "Two"] {
            fs::create_dir_all(skills_dir.join(name)).unwrap();
            fs::write(
                skills_dir.join(name).join("SKILL.md"),
                format!("---\nname: {name}\ndescription: d\n---\n"),
            )
            .unwrap();
            manifest.add_skill(
                name,
                SkillEntry::new("test/repo", "", &testutil::make_fm(name), "abc", "url"),
            );
        }
        manifest.save(&manifest_path).unwrap();
        let service = crate::services::SkillService::with_manifest_path(
            skills_dir.clone(),
            manifest_path.clone(),
        );
        service.remove_selected(&["One".to_string()]).unwrap();
        let rows = inventory_rows(&skills_dir, &manifest_path).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "Two");
        assert!(rows[0].removable);
    }

    #[test]
    fn test_display_version_empty() {
        assert_eq!(display_version(""), "-");
    }

    #[test]
    fn test_display_version_legacy_zero() {
        // Backward compat: "0.0.0" stored by older versions
        assert_eq!(display_version("0.0.0"), "-");
    }

    #[test]
    fn test_display_version_real() {
        assert_eq!(display_version("1.0.0"), "1.0.0");
        assert_eq!(display_version("2.3.4-beta"), "2.3.4-beta");
    }

    #[test]
    fn test_display_version_not_zero_prefix() {
        // Should not match partial "0.0.0" in longer strings
        assert_eq!(display_version("0.0.1"), "0.0.1");
        assert_eq!(display_version("10.0.0"), "10.0.0");
    }
}
