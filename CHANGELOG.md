# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.14.0] - 2026-12-27

### Added
- Plugin-marketplace repositories: `tome add` now installs skills from
  `plugins/<plugin>/skills/` layouts (for example `obsidianmd/obsidian-skills`),
  including `@skill` selection, the interactive picker, sparse checkout, and
  `tome update` adoption of newly added upstream skills.

### Changed
- Minimum Rust version is now 1.101, with the toolchain pinned in
  `rust-toolchain.toml`; the codebase was modernized for current Rust idioms
  and verified with the `cargo-modernize` lint (`--check` clean).
- CI warning gate now uses `CARGO_BUILD_WARNINGS=deny` instead of passing
  `-D warnings` to clippy.

### Fixed
- Windows release builds compile again: the dependency probe's unix-only
  permission-bit check is now `cfg`-gated, so Windows binaries are published
  with the other release artifacts.
- Sparse checkout now falls through present-but-empty skill bundles to
  lower-priority layouts instead of failing skill detection on the partial
  tree, and no longer fetches whole plugin trees when a root-level skill
  needs its supporting sibling files checked out.
- Legacy manifest entries recorded without a skill path now resolve by skill
  name during `tome update` instead of falling back to the repository root,
  which could misread a still-present skill as deleted upstream.

## [0.13.0] - 2026-12-26

### Changed
- `tome doctor` human output is now problems-only instead of a full table with
  hints for every skill: declared problems are grouped by command with the
  exact install command as the fix, inferred problems get a short separate
  section, and healthy skills collapse into one summary line. `tome doctor
  --fix` installs approved fixes and ends with a one-line tally plus each
  remaining problem and its manual fix command. `--json` keeps full
  diagnostics, with hints truncated so evidence snippets cannot flood output.

## [0.12.0] - 2026-12-15

### Added
- Deterministic skill dependency analysis from `metadata.tome.requires` /
  `metadata.tome.install.<command>` declarations and recognized setup
  instructions, with declared/inferred provenance and supporting hints.
- `tome doctor [name]`, `--fix`, `--yes --trust-source owner/repo` and `--json`
  for dependency diagnostics and consent-checked package-manager installation
  (Bun before npm, uv before pipx, cargo, brew).
- Dependency readiness in `add`, `update`, `list` and the TUI inventory; `i`
  offers installation for missing/incompatible requirements. `--no-deps` skips
  analysis, checks and prompts on `add`, `update` and `list`.

### Changed
- `tome update` reports added, changed and removed dependency requirements with
  constraints and offers installation separately; removing a skill never
  uninstalls shared tools.

## [0.11.0] - 2026-11-23

### Added
- `tome list` is now an inventory browser: `Space` marks skills, `a`/`n`
  mark/clear all matches, `Tab` shows marked only, and `x`/`Delete` removes the
  marked set (or the focused skill) immediately. The list reloads in place,
  keeping the filter and cursor, and reports `Removed N skill(s)`.
  Untracked skills stay read-only. `tome remove` keeps its review flow.
- `tome skill [commands|tui|workflows]` prints the agent manual embedded in the
  binary (core SKILL.md plus topic references), for agents to read like a skill.

### Changed
- The terminal browser now renders a visual hierarchy via crossterm: a bold
  title with progress counts, dimmed hints and metadata, colored statuses,
  a reversed focused row, section rules and a structured details view.

### Fixed
- Removing part of a tracked repository now marks the remaining entries
  `partial`, so `tome update` no longer reinstalls user-removed skills as
  newly appeared. A full `tome add <repo>` re-enables new-skill adoption.

## [0.10.1] - 2026-10-27

### Fixed
- `tome add` now clears the `partial` flag once the selection tracks every
  installable skill in the repository. Previously a full re-selection over
  already installed skills (which the installer skips) or re-adding the last
  missing skill of a fully tracked repository left new-skill sync silently
  disabled forever. Run `tome add <repo>` and select every skill to restore
  sync.
- Uninstallable upstream skills (invalid names such as `bad/name`) no longer
  count towards completeness, so a repository containing one can still reach
  the fully tracked state.
- A picker returning duplicate entries for a partial selection is no longer
  mistaken for a full selection: `partial` is decided by comparing skill sets,
  not entry counts.

### Changed
- Documentation (AGENTS.md, CONTEXT.md, docs/ARCHITECTURE.md, docs/DESIGN.md)
  states that any partial entry disables new-skill adoption for its whole
  source group and that `tome add` clears it when the repository is fully
  tracked.

## [0.10.0] - 2026-10-27

### Added
- `SkillEntry.partial` manifest flag, set when only a subset of a multi-skill
  repository is installed (picker selection, `@skill-name`, or `--path`).

### Fixed
- Stop `tome update` from silently adopting skills the user declined during a
  partial install. Untargeted updates now skip new-skill sync for any group
  containing a partial entry; fully tracked groups still adopt skills that
  genuinely appear upstream. Older manifests load with the flag off, so
  existing full-selection installs keep syncing.

## [0.9.1] - 2026-10-23

### Fixed
- Allow selecting filtered skills with Space and confirming with Enter.
- Allow switching to selected skills with Tab while searching.
- Prevent repeated key events from toggling selections or confirming dialogs.
- Support spaces in search queries with Alt-Space.

[0.14.0]: https://github.com/like-a-freedom/tome/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/like-a-freedom/tome/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/like-a-freedom/tome/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/like-a-freedom/tome/compare/v0.10.1...v0.11.0
[0.10.1]: https://github.com/like-a-freedom/tome/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/like-a-freedom/tome/compare/v0.9.1...v0.10.0
[0.9.1]: https://github.com/like-a-freedom/tome/compare/v0.9.0...v0.9.1
