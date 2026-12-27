/// Directories to skip when scanning for skills or collecting sparse-checkout paths.
/// Shared between repo_detect.rs (skill detection) and git.rs (sparse checkout).
pub(crate) const SKIP_DIRS: &[&str] = &[
    ".git",
    ".github",
    ".claude-plugin",
    ".cursor",
    ".agents",
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    ".claude",
    ".gemini",
    ".opencode",
    ".codex",
    ".windsurf",
];

/// Canonical skill-directory names, in priority order.
/// Used by sparse checkout (git.rs) and repo detection (repo_detect.rs).
pub(crate) const SKILL_SUBDIRS: &[&str] = &["skills", "Skills", ".claude/skills", ".agents/skills"];

/// Parent directories of plugin-marketplace layouts, in priority order:
/// `plugins/<plugin>/skills/` (Claude Code / Codex plugin repos). The
/// capitalized variant mirrors the `Skills` entry in SKILL_SUBDIRS.
/// Used by sparse checkout (git_sparse.rs) and repo detection (repo_detect.rs).
pub(crate) const PLUGIN_PARENT_DIRS: &[&str] = &["plugins", "Plugins"];

/// Skills directory names inside a plugin directory, in priority order:
/// `plugins/<plugin>/skills/` and the capitalized `Skills` variant, mirroring
/// the top-level `skills`/`Skills` pair in SKILL_SUBDIRS.
pub(crate) const PLUGIN_SKILLS_DIRS: &[&str] = &["skills", "Skills"];

/// Whether a directory name is skipped everywhere: a SKIP_DIRS entry or any
/// dot-directory. Shared so the fs scan (repo_detect.rs), the git-tree scan
/// (git_sparse.rs), and the read-side scan (scan.rs) apply an identical
/// name-skip policy (symlink handling remains each scanner's own).
pub(crate) fn is_skipped_dir_name(name: &str) -> bool {
    SKIP_DIRS.contains(&name) || name.starts_with('.')
}

/// Shared error message when no skill layout is found in a repository.
/// Used by repo_detect.rs (fs scan) and git_sparse.rs (tree scan).
pub(crate) const NO_SKILL_FOUND_MSG: &str = "No SKILL.md found in repository root, skills/, Skills/, .claude/skills/, .agents/skills/, plugins/<plugin>/skills/ directory, or top-level skill directories";
