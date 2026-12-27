use anyhow::{Context, Result, bail};
use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use super::super::dirs::{
    PLUGIN_PARENT_DIRS, PLUGIN_SKILLS_DIRS, SKILL_SUBDIRS, is_skipped_dir_name,
};
use super::{GitOutput, TransferPhase, run_git_command, run_git_command_tracked};

/// Sparse-clone a repo: fetch tree objects only, then checkout just `skills/` and root SKILL.md.
/// Falls back silently if sparse-checkout is not supported (git < 2.25).
pub fn clone_repo_sparse(url: &str, dest: &Path, output: GitOutput) -> Result<()> {
    // Phase 1: Clone with blob filter, no checkout
    let mut clone_command = Command::new("git");
    clone_command.args([
        "clone",
        "--filter=blob:none",
        "--no-checkout",
        "--depth",
        "1",
    ]);
    if output.is_quiet() {
        clone_command.arg("--quiet");
    } else {
        clone_command.arg("--progress");
    }
    clone_command.arg(url).arg(dest);

    run_git_command(
        clone_command,
        "Failed to execute git (clone phase 1)",
        "git clone failed - is the repository public and the URL correct?",
        output,
    )?;

    configure_sparse_checkout(dest)?;

    // Phase 5: Checkout the filtered files (triggers on-demand blob fetch)
    if !output.is_quiet() {
        eprintln!("  \u{2022} Fetching skill files...");
    }
    let mut checkout_command = Command::new("git");
    checkout_command.args(["checkout"]);
    if output.is_quiet() {
        checkout_command.arg("--quiet");
    }
    checkout_command.current_dir(dest);

    run_git_command(
        checkout_command,
        "Failed to checkout files",
        "Failed to checkout files after sparse-checkout",
        output,
    )?;

    verify_working_tree(dest)
}

fn configure_sparse_checkout(dest: &Path) -> Result<()> {
    // Phase 2: Inspect tree to decide what to fetch
    let skills_subdirs = find_skills_subdirs(dest)?;
    let has_root_skill = has_path_in_tree(dest, "SKILL.md")?;

    // Phase 3: Set sparse-checkout paths
    let mut paths: Vec<String> = skills_subdirs;
    if has_root_skill {
        paths.push("SKILL.md".to_string());
        // Include sibling directories for the root skill's supporting content,
        // also when bundle/plugin skills sit alongside it: detection installs
        // the root skill first, so its supporting files must be checked out.
        // Top-level segments already covered by the skill paths (e.g.
        // `plugins` for plugins/<plugin>/skills) are excluded so their whole
        // trees are not fetched as "siblings".
        let covered: HashSet<String> = paths
            .iter()
            .filter_map(|p| p.split('/').next())
            .map(str::to_string)
            .collect();
        let sibling_dirs = find_sibling_dirs(dest)?;
        paths.extend(
            sibling_dirs
                .into_iter()
                .filter(|dir| !covered.contains(dir.as_str())),
        );
    }

    if paths.is_empty() {
        bail!(super::super::dirs::NO_SKILL_FOUND_MSG);
    }

    // Cone mode only supports top-level directories; nested paths like
    // .agents/skills, Skills/claude or plugins/<plugin>/skills need --no-cone
    let use_cone = !paths.iter().any(|p| p.contains('/'));
    let init_args = if use_cone {
        vec!["sparse-checkout", "init", "--cone"]
    } else {
        vec!["sparse-checkout", "init"]
    };
    let init_output = Command::new("git")
        .args(&init_args)
        .current_dir(dest)
        .output()
        .context("Failed to initialize sparse-checkout")?;

    if !init_output.status.success() {
        let stderr = String::from_utf8_lossy(&init_output.stderr);
        bail!("git sparse-checkout not supported: {}", stderr.trim());
    }

    let set_args = if use_cone {
        let mut args = vec!["sparse-checkout", "set"];
        let path_refs: Vec<&str> = paths.iter().map(|s| s.as_str()).collect();
        args.extend(path_refs);
        args
    } else {
        let mut args = vec!["sparse-checkout", "set", "--no-cone"];
        let path_refs: Vec<&str> = paths.iter().map(|s| s.as_str()).collect();
        args.extend(path_refs);
        args
    };
    let set_output = Command::new("git")
        .args(&set_args)
        .current_dir(dest)
        .output()
        .context("Failed to set sparse-checkout paths")?;

    if !set_output.status.success() {
        let stderr = String::from_utf8_lossy(&set_output.stderr);
        bail!("Failed to configure sparse-checkout: {}", stderr.trim());
    }
    Ok(())
}

fn verify_working_tree(dest: &Path) -> Result<()> {
    // Phase 6: Verify working tree is not empty
    let has_files = std::fs::read_dir(dest)
        .context("Failed to read cloned directory")?
        .filter_map(|e| e.ok())
        .any(|e| e.file_name() != ".git");
    if !has_files {
        bail!("Sparse checkout produced empty working tree");
    }
    Ok(())
}

/// Sparse-clone a repo while reporting clone/checkout progress percentages.
pub fn clone_repo_sparse_tracked(
    url: &str,
    dest: &Path,
    on_progress: &mut dyn FnMut(TransferPhase, u8),
) -> Result<()> {
    let mut clone_command = Command::new("git");
    clone_command.args([
        "clone",
        "--filter=blob:none",
        "--no-checkout",
        "--depth",
        "1",
        "--progress",
    ]);
    clone_command.arg(url).arg(dest);
    run_git_command_tracked(clone_command, &mut |percent| {
        on_progress(TransferPhase::Clone, percent)
    })?;

    configure_sparse_checkout(dest)?;

    let mut checkout_command = Command::new("git");
    checkout_command.args(["checkout", "--progress"]);
    checkout_command.current_dir(dest);
    run_git_command_tracked(checkout_command, &mut |percent| {
        on_progress(TransferPhase::Checkout, percent)
    })?;

    verify_working_tree(dest)
}

/// Run `git ls-tree` with `args` and return its trimmed, non-empty output
/// lines. A failed command yields no lines (the path is treated as absent),
/// matching the pre-existing callers' handling.
fn ls_tree_lines(repo_path: &Path, args: &[&str]) -> Result<Vec<String>> {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo_path)
        .output()
        .context("Failed to inspect git tree")?;

    if !output.status.success() {
        return Ok(Vec::new());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

/// Check if a path exists in the git tree (without checking out files).
fn has_path_in_tree(repo_path: &Path, path: &str) -> Result<bool> {
    Ok(!ls_tree_lines(repo_path, &["ls-tree", "HEAD", "--", path])?.is_empty())
}

/// Find a directory in the git tree using case-insensitive matching.
/// Returns the actual path as stored in the tree (e.g. "Skills" if tree uses uppercase).
fn find_case_insensitive_path(repo_path: &Path, name: &str) -> Result<Option<String>> {
    if has_path_in_tree(repo_path, name)? {
        return Ok(Some(name.to_string()));
    }
    // Try capitalized variant (e.g. "skills" -> "Skills")
    let mut chars = name.chars();
    let capitalized = match chars.next() {
        Some(first) => {
            let upper: String = first.to_uppercase().collect();
            let rest: String = chars.collect();
            format!("{}{}", upper, rest)
        }
        None => return Ok(None),
    };
    if has_path_in_tree(repo_path, &capitalized)? {
        Ok(Some(capitalized))
    } else {
        Ok(None)
    }
}

/// Direct children of a tree directory as full paths (e.g. `plugins/obsidian`),
/// via `git ls-tree --name-only HEAD -- <parent>/`. Empty when the parent is absent.
fn list_tree_children(repo_path: &Path, parent: &str) -> Result<Vec<String>> {
    let pathspec = format!("{parent}/");
    ls_tree_lines(
        repo_path,
        &["ls-tree", "--name-only", "HEAD", "--", &pathspec],
    )
}

/// Minimum path segments below a bundle directory for a populated SKILL.md:
/// one skill-directory segment plus `SKILL.md` itself.
const MIN_POPULATED_SKILL_SEGMENTS: usize = 2;

/// `git ls-tree` modes for regular files (executable bit optional). The
/// symlink mode `120000` is excluded, matching the fs-side rejection of
/// symlinked SKILL.md files.
const LS_TREE_REGULAR_FILE_MODES: &[&str] = &["100644", "100755"];

/// Whether a tree directory contains a regular-file SKILL.md at any depth.
/// Mirrors detection, which uses the first *populated* bundle: a present but
/// skill-less directory (e.g. an empty `skills/` next to plugin skills) must
/// not stop the fallthrough, or sparse checkout would succeed without the
/// skills and detection on the partial tree would fail. Symlinked SKILL.md
/// blobs (mode 120000) do not count, matching the fs-side symlink rejection.
fn has_skill_in_tree(repo_path: &Path, dir: &str) -> Result<bool> {
    for line in ls_tree_lines(repo_path, &["ls-tree", "-r", "HEAD", "--", dir])? {
        // Lines look like: `100644 blob <sha>\t<path>`
        let Some((meta, path)) = line.split_once('\t') else {
            continue;
        };
        let mode = meta.split_whitespace().next().unwrap_or_default();
        if !LS_TREE_REGULAR_FILE_MODES.contains(&mode) {
            continue;
        }
        // Mirror the fs side: the SKILL.md must sit inside a skill directory
        // below `dir` (at least one segment before it), and no segment may be
        // a skipped directory (e.g. skills/node_modules/x/SKILL.md does not
        // make the bundle populated). A bundle containing only its own
        // SKILL.md (skills/SKILL.md) counts as unpopulated here; detection
        // can still surface that layout via the top-level fallback after the
        // full-clone fallback.
        let Some(relative) = path
            .strip_prefix(dir)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        let segments: Vec<&str> = relative.split('/').collect();
        if segments.len() < MIN_POPULATED_SKILL_SEGMENTS || segments.last() != Some(&"SKILL.md") {
            continue;
        }
        if segments[..segments.len() - 1]
            .iter()
            .any(|segment| is_skipped_dir_name(segment))
        {
            continue;
        }
        return Ok(true);
    }
    Ok(false)
}

/// The sparse-checkout paths holding skills, preserving priority order: the
/// first populated SKILL_SUBDIRS entry in the git tree (case-insensitive), or
/// — for plugin-marketplace layouts — every populated
/// `plugins/<plugin>/skills/` path. Plugin children pass the same skip policy
/// as the fs-side resolver (is_skipped_dir_name).
fn find_skills_subdirs(repo_path: &Path) -> Result<Vec<String>> {
    for subdir in SKILL_SUBDIRS {
        if let Some(path) = find_case_insensitive_path(repo_path, subdir)?
            && has_skill_in_tree(repo_path, &path)?
        {
            return Ok(vec![path]);
        }
    }
    for parent in PLUGIN_PARENT_DIRS {
        let mut paths = Vec::new();
        for child in list_tree_children(repo_path, parent)? {
            let Some(child_name) = Path::new(&child).file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if is_skipped_dir_name(child_name) {
                continue;
            }
            for variant in PLUGIN_SKILLS_DIRS {
                let candidate = format!("{child}/{variant}");
                if has_skill_in_tree(repo_path, &candidate)? {
                    paths.push(candidate);
                }
            }
        }
        if !paths.is_empty() {
            return Ok(paths);
        }
    }
    Ok(Vec::new())
}

/// Find non-hidden sibling directories at repo root for sparse checkout.
/// Used when a root-level SKILL.md exists, so its supporting files are
/// checked out alongside any bundle/plugin skills.
/// Uses `git ls-tree` since the working tree may be empty after --no-checkout clone.
fn find_sibling_dirs(repo_path: &Path) -> Result<Vec<String>> {
    let mut dirs = Vec::new();

    for name in ls_tree_lines(repo_path, &["ls-tree", "--name-only", "HEAD"])? {
        if is_skipped_dir_name(&name) {
            continue;
        }

        // A top-level entry is a directory if the tree has entries under it.
        if has_path_in_tree(repo_path, &name)? {
            dirs.push(name);
        }
    }

    dirs.sort();
    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{init_git_repo, init_repo_with_identity};
    use std::fs;
    use std::process::Command;
    use tempfile::TempDir;

    fn create_temp_git_repo_with_skills_dir() -> TempDir {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        let skills_dir = temp.path().join("skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();

        let large = temp.path().join("large-binary.bin");
        fs::write(&large, vec![0u8; 1024 * 1024]).unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        Command::new("git")
            .args(["commit", "-m", "init with skills and large file"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        temp
    }

    fn create_temp_git_repo_with_claude_skills_dir() -> TempDir {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        let skills_dir = temp.path().join(".claude/skills/my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();

        let large = temp.path().join("large-binary.bin");
        fs::write(&large, vec![0u8; 1024 * 1024]).unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        Command::new("git")
            .args(["commit", "-m", "init with .claude/skills and large file"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        temp
    }

    #[test]
    fn test_clone_sparse_local_repo() {
        let src = create_temp_git_repo_with_skills_dir();
        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");

        let path_str = src.path().to_string_lossy().to_string();
        clone_repo_sparse(&path_str, &dest_path, GitOutput::Progress).unwrap();

        assert!(dest_path.join(".git").exists());
        assert!(dest_path.join("skills").exists());
    }

    #[test]
    fn test_clone_repo_sparse_tracked_succeeds() {
        let src = create_temp_git_repo_with_skills_dir();
        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");

        let path_str = src.path().to_string_lossy().to_string();
        let mut seen: Vec<u8> = Vec::new();
        clone_repo_sparse_tracked(&path_str, &dest_path, &mut |_phase, pct| seen.push(pct))
            .unwrap();

        assert!(dest_path.join(".git").exists());
        assert!(dest_path.join("skills").exists());
        assert!(dest_path.join("skills/my-skill/SKILL.md").exists());
    }

    #[test]
    fn test_clone_sparse_falls_back_on_no_skills() {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());
        fs::write(temp.path().join("README.md"), "no skills here").unwrap();
        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");
        let result = clone_repo_sparse(
            &temp.path().to_string_lossy(),
            &dest_path,
            GitOutput::Progress,
        );
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("No SKILL.md"));
    }

    #[test]
    fn test_has_path_in_tree() {
        let temp = create_temp_git_repo_with_skills_dir();
        assert!(has_path_in_tree(temp.path(), "skills").unwrap());
        assert!(!has_path_in_tree(temp.path(), "nonexistent").unwrap());
    }

    #[test]
    fn test_find_case_insensitive_path_lowercase() {
        let temp = create_temp_git_repo_with_skills_dir();
        let result = find_case_insensitive_path(temp.path(), "skills").unwrap();
        assert_eq!(result.as_deref(), Some("skills"));
    }

    #[test]
    fn test_find_case_insensitive_path_capitalized() {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        let skills_dir = temp.path().join("Skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        let result = find_case_insensitive_path(temp.path(), "skills").unwrap();
        assert_eq!(result.as_deref(), Some("Skills"));
    }

    #[test]
    fn test_clone_sparse_with_capitalized_skills() {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        let skills_dir = temp.path().join("Skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();
        fs::write(temp.path().join("large.bin"), vec![0u8; 1024 * 1024]).unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");
        let path_str = temp.path().to_string_lossy().to_string();
        clone_repo_sparse(&path_str, &dest_path, GitOutput::Progress).unwrap();

        assert!(dest_path.join(".git").exists());
        assert!(dest_path.join("Skills").exists());
        // Note: local clones ignore --filter, so large.bin may be present
        // This test verifies the case-insensitive path matching works
    }

    #[test]
    fn test_clone_sparse_local_repo_with_claude_skills() {
        let src = create_temp_git_repo_with_claude_skills_dir();
        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");

        let path_str = src.path().to_string_lossy().to_string();
        clone_repo_sparse(&path_str, &dest_path, GitOutput::Progress).unwrap();

        assert!(dest_path.join(".git").exists());
        assert!(dest_path.join(".claude").exists());
        assert!(dest_path.join(".claude/skills").exists());
        assert!(dest_path.join(".claude/skills/my-skill/SKILL.md").exists());
    }

    #[test]
    fn test_clone_sparse_prefers_skills_over_claude_skills() {
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        // Both skills/ and .claude/skills/ exist — should prefer skills/
        let skills_dir = temp.path().join("skills/my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();

        let claude_dir = temp.path().join(".claude/skills/other");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            claude_dir.join("SKILL.md"),
            "---\nname: other\ndescription: other\n---\n",
        )
        .unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");
        let path_str = temp.path().to_string_lossy().to_string();
        clone_repo_sparse(&path_str, &dest_path, GitOutput::Progress).unwrap();

        // skills/ should be checked out, .claude/skills/ should not
        assert!(dest_path.join("skills").exists());
        assert!(!dest_path.join(".claude").exists());
    }

    #[test]
    fn test_clone_sparse_case_mismatch_fails() {
        // Repo with "Skills" (capital S) — sparse-checkout with lowercase "skills"
        // won't match, resulting in empty working tree
        let temp = TempDir::new().unwrap();
        init_repo_with_identity(temp.path());

        let skills_dir = temp.path().join("Skills").join("my-skill");
        fs::create_dir_all(&skills_dir).unwrap();
        fs::write(
            skills_dir.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();

        Command::new("git")
            .args(["add", "-A"])
            .current_dir(temp.path())
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(temp.path())
            .output()
            .unwrap();

        // Simulate the old behavior: hardcode "skills" instead of using find_case_insensitive_path
        let dest = TempDir::new().unwrap();
        let dest_path = dest.path().join("clone");
        // clone first (we can't easily override find_case_insensitive_path, so just
        // verify the function handles it correctly by testing find_case_insensitive_path)
        let path_str = temp.path().to_string_lossy().to_string();
        let found = find_case_insensitive_path(temp.path(), "skills").unwrap();
        assert_eq!(found.as_deref(), Some("Skills"));
        // Now clone with the correct path
        clone_repo_sparse(&path_str, &dest_path, GitOutput::Progress).unwrap();
        assert!(dest_path.join("Skills").exists());
    }

    #[test]
    fn test_sparse_checkout_includes_agents_skills() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join(".agents/skills/my-skill")).unwrap();
        fs::write(
            repo.join(".agents/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();

        init_repo_with_identity(&repo);
        Command::new("git")
            .args(["add", "."])
            .current_dir(&repo)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output()
            .unwrap();

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join(".agents/skills/my-skill/SKILL.md").exists(),
            "sparse checkout should include .agents/skills/"
        );
    }

    #[test]
    fn test_find_sibling_dirs_for_root_skill() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        // Create root SKILL.md + supporting dirs with files
        fs::write(
            repo.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();
        fs::create_dir(repo.join("rules")).unwrap();
        fs::write(repo.join("rules").join("a.md"), "rule a").unwrap();
        fs::create_dir(repo.join("checks")).unwrap();
        fs::write(repo.join("checks").join("b.md"), "check b").unwrap();

        // Create dirs that should be skipped
        fs::create_dir(repo.join(".git")).unwrap();
        fs::create_dir(repo.join(".github")).unwrap();
        fs::create_dir(repo.join("node_modules")).unwrap();

        // Init git repo so git ls-tree works
        init_repo_with_identity(&repo);
        Command::new("git")
            .args(["add", "."])
            .current_dir(&repo)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output()
            .unwrap();

        let dirs = find_sibling_dirs(&repo).unwrap();
        assert!(dirs.contains(&"rules".to_string()));
        assert!(dirs.contains(&"checks".to_string()));
        assert!(!dirs.contains(&".git".to_string()));
        assert!(!dirs.contains(&".github".to_string()));
        assert!(!dirs.contains(&"node_modules".to_string()));
    }

    #[test]
    fn test_clone_sparse_includes_sibling_dirs_for_root_skill() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();

        // Root SKILL.md + rules/ dir with files
        fs::write(
            repo.join("SKILL.md"),
            "---\nname: test\ndescription: test\n---\n",
        )
        .unwrap();
        fs::create_dir(repo.join("rules")).unwrap();
        fs::write(repo.join("rules").join("a.md"), "rule a").unwrap();
        fs::create_dir(repo.join("checks")).unwrap();
        fs::write(repo.join("checks").join("b.md"), "check b").unwrap();

        init_repo_with_identity(&repo);
        Command::new("git")
            .args(["add", "."])
            .current_dir(&repo)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output()
            .unwrap();

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("SKILL.md").exists(),
            "sparse checkout should include SKILL.md"
        );
        assert!(
            dest.join("rules").exists(),
            "sparse checkout should include rules/ sibling dir"
        );
        assert!(
            dest.join("rules").join("a.md").exists(),
            "sparse checkout should include files in rules/"
        );
        assert!(
            dest.join("checks").exists(),
            "sparse checkout should include checks/ sibling dir"
        );
    }

    #[test]
    fn test_clone_sparse_with_plugin_skills() {
        // Plugin-marketplace layout (e.g. obsidianmd/obsidian-skills):
        // plugins/<plugin>/skills/<skill>/SKILL.md
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("plugins/obsidian/skills/my-skill")).unwrap();
        fs::write(
            repo.join("plugins/obsidian/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();
        fs::write(repo.join("plugins/obsidian/plugin.json"), "{}").unwrap();
        fs::write(repo.join("large.bin"), vec![0u8; 1024 * 1024]).unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("plugins/obsidian/skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should include plugins/<plugin>/skills/"
        );
        assert!(
            !dest.join("large.bin").exists(),
            "sparse checkout should exclude files outside the skills paths"
        );
    }

    #[test]
    fn test_clone_sparse_with_multiple_plugin_skills() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        for (plugin, name) in &[("plugin-a", "skill-a"), ("plugin-b", "skill-b")] {
            let dir = repo.join("plugins").join(plugin).join("skills").join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: test\n---\n"),
            )
            .unwrap();
        }

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("plugins/plugin-a/skills/skill-a/SKILL.md")
                .exists(),
            "sparse checkout should include the first plugin's skills"
        );
        assert!(
            dest.join("plugins/plugin-b/skills/skill-b/SKILL.md")
                .exists(),
            "sparse checkout should include the second plugin's skills"
        );
    }

    #[test]
    fn test_clone_sparse_falls_through_empty_skills_dir_to_plugin_skills() {
        // A present-but-skill-less skills/ must not stop sparse checkout from
        // falling through to plugin skills (detection uses the first
        // populated bundle, so checking out only the empty skills/ would
        // leave detection with no skills at all).
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("skills")).unwrap();
        fs::write(repo.join("skills/README.md"), "no skills here").unwrap();
        fs::create_dir_all(repo.join("plugins/obsidian/skills/my-skill")).unwrap();
        fs::write(
            repo.join("plugins/obsidian/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("plugins/obsidian/skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should fall through the empty skills/ to plugin skills"
        );
    }

    #[test]
    fn test_clone_sparse_with_capital_plugins_parent() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("Plugins/obsidian/skills/my-skill")).unwrap();
        fs::write(
            repo.join("Plugins/obsidian/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("Plugins/obsidian/skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should include Plugins/<plugin>/skills/"
        );
    }

    #[test]
    fn test_clone_sparse_root_skill_siblings_with_plugin_skills() {
        // Root SKILL.md plus plugin skills: the root skill's supporting
        // sibling directories must be checked out too, since detection
        // installs the root skill alongside the plugin skills.
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        fs::write(
            repo.join("SKILL.md"),
            "---\nname: root-skill\ndescription: root\n---\n",
        )
        .unwrap();
        fs::create_dir(repo.join("rules")).unwrap();
        fs::write(repo.join("rules/a.md"), "rule a").unwrap();
        fs::create_dir_all(repo.join("plugins/obsidian/skills/my-skill")).unwrap();
        fs::write(
            repo.join("plugins/obsidian/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();
        fs::write(repo.join("plugins/obsidian/plugin.json"), "{}").unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(dest.join("SKILL.md").exists());
        assert!(
            dest.join("rules/a.md").exists(),
            "sparse checkout should include root skill sibling directories"
        );
        assert!(
            dest.join("plugins/obsidian/skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should include plugin skills"
        );
        assert!(
            !dest.join("plugins/obsidian/plugin.json").exists(),
            "sparse checkout must not fetch the whole plugins/ tree via siblings"
        );
    }

    #[test]
    fn test_clone_sparse_with_plugin_capital_skills_dir() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("plugins/obsidian/Skills/my-skill")).unwrap();
        fs::write(
            repo.join("plugins/obsidian/Skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("plugins/obsidian/Skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should include plugins/<plugin>/Skills/"
        );
    }

    #[test]
    fn test_clone_sparse_skipped_segment_skill_is_not_populated() {
        // A SKILL.md under a skipped segment (node_modules) or directly in
        // skills/ does not make the bundle "populated" for detection, so
        // sparse checkout must fall through to plugin skills the same way.
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        let dep_dir = repo.join("skills/node_modules/dep");
        fs::create_dir_all(&dep_dir).unwrap();
        fs::write(
            dep_dir.join("SKILL.md"),
            "---\nname: dep\ndescription: skipped\n---\n",
        )
        .unwrap();
        fs::create_dir_all(repo.join("plugins/obsidian/skills/my-skill")).unwrap();
        fs::write(
            repo.join("plugins/obsidian/skills/my-skill/SKILL.md"),
            "---\nname: my-skill\ndescription: test\n---\n",
        )
        .unwrap();

        init_git_repo(&repo);

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("plugins/obsidian/skills/my-skill/SKILL.md")
                .exists(),
            "sparse checkout should ignore SKILL.md under skipped segments"
        );
    }

    #[test]
    fn test_clone_sparse_with_skills_dir_agent_nesting() {
        let temp = TempDir::new().unwrap();
        let repo = temp.path().join("repo");
        fs::create_dir_all(repo.join("Skills/claude/nmt-chat")).unwrap();
        fs::write(
            repo.join("Skills/claude/nmt-chat/SKILL.md"),
            "---\name: nmt-chat\ndescription: Chat skill\n---\n",
        )
        .unwrap();
        fs::create_dir_all(repo.join("Skills/codex/nmt-diagnose")).unwrap();
        fs::write(
            repo.join("Skills/codex/nmt-diagnose/SKILL.md"),
            "---\nname: nmt-diagnose\ndescription: Diagnose skill\n---\n",
        )
        .unwrap();
        fs::write(repo.join("README.md"), "not a skill").unwrap();

        init_repo_with_identity(&repo);
        Command::new("git")
            .args(["add", "."])
            .current_dir(&repo)
            .output()
            .unwrap();
        Command::new("git")
            .args(["commit", "-m", "init"])
            .current_dir(&repo)
            .output()
            .unwrap();

        let dest = temp.path().join("out");
        clone_repo_sparse(&repo.to_string_lossy(), &dest, GitOutput::Quiet).unwrap();

        assert!(
            dest.join("Skills").exists(),
            "sparse checkout should include Skills/"
        );
        assert!(
            dest.join("Skills/claude/nmt-chat/SKILL.md").exists(),
            "sparse checkout should include nested skill SKILL.md"
        );
        assert!(
            dest.join("Skills/codex/nmt-diagnose/SKILL.md").exists(),
            "sparse checkout should include second agent's skills"
        );
    }
}
