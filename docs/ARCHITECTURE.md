# Tome Architecture

## Overview

This document describes the current implementation. The
[specification index](specs/README.md) separates implemented behavior from
approved extensions. See the [product requirements](PRD.md) for user-facing
contracts and the [implementation vocabulary](../CONTEXT.md) for Rust types.

`tome` is a small Rust 2024 CLI for managing AI-agent skills in a centralized
`.agents/skills` directory. The application is intentionally file-based and
uses the Git CLI rather than a native Git library.

## Technology

| Area | Implementation |
|---|---|
| CLI parsing | `clap` derive with environment support |
| Error handling | `anyhow::Result` with contextual errors |
| Manifest serialization | `serde` and `serde_json` |
| Skill frontmatter | `serde_yaml` behind a small preprocessing step |
| Timestamps | `chrono` |
| Temporary files | `tempfile` |
| Terminal UI | `crossterm` |
| Git | `std::process::Command` wrapping the Git CLI |

Git remains a CLI dependency by design: it keeps the binary small and avoids
native `libgit2` build and linking requirements.

## Repository Structure

The crate follows the modern 2018+ module layout. `services.rs` declares the
`services/` child modules; there is deliberately no `services/mod.rs`.

```text
tome/
├── Cargo.toml
├── Cargo.lock
├── src/
│   ├── main.rs                 # thin argument-parsing entry point
│   ├── lib.rs                  # application root and command dispatch
│   ├── commands.rs             # command module declarations
│   ├── commands/
│   │   ├── add.rs              # CLI adapter → SkillService
│   │   ├── deps.rs             # shared add/update/list/TUI readiness adapters
│   │   ├── doctor.rs           # `tome doctor` diagnostics and install consent
│   │   ├── remove.rs           # CLI adapter → SkillService
│   │   ├── update.rs           # CLI adapter → UpdateService + presentation
│   │   ├── list.rs             # inventory browser/table + in-place removal
│   │   ├── export.rs           # read-side export rendering
│   │   └── skill.rs            # prints the embedded agent manual
│   ├── services.rs             # application-service module declaration
│   ├── services/
│   │   ├── deps_service.rs     # dependency sessions, conflicts and installs
│   │   ├── skill_service.rs    # install/remove orchestration
│   │   └── update_service.rs   # update orchestration and reporter seam
│   ├── core.rs                 # core module declarations
│   ├── core/
│   │   ├── commit.rs           # commit short-form and comparison helpers
│   │   ├── deps.rs             # requirement/package types and conflict intersection
│   │   ├── deps/
│   │   │   ├── analyzer.rs     # declarations + deterministic inference, freshness
│   │   │   ├── discovery.rs    # Markdown setup-section parsing
│   │   │   ├── install.rs      # manager preference, install plans and consent
│   │   │   ├── probe.rs        # PATH lookup, version probes and readiness
│   │   │   └── version.rs      # numeric versions and constraint operators
│   │   ├── dirs.rs             # shared scan constants, skip predicate, no-skill message
│   │   ├── git.rs              # Git clone, sparse checkout, and metadata
│   │   ├── git/
│   │   │   └── git_sparse.rs   # sparse-checkout fetcher for bundle/plugin skill paths
│   │   ├── install.rs          # resolved skills, copy, manifest updates
│   │   ├── manifest.rs         # .skills.json persistence and lookup
│   │   ├── parse_source.rs     # source parsing and labels
│   │   ├── repo_detect.rs      # repository skill discovery and geometry
│   │   ├── scan.rs             # shared SKILL.md directory scanning
│   │   └── spec.rs             # SKILL.md frontmatter parsing and validation
│   ├── config.rs               # CLI shape and path resolution
│   ├── fs.rs                   # filesystem helpers
│   ├── output.rs               # shared terminal output formatting
│   ├── progress.rs             # crossterm progress presentation
│   ├── style.rs                # ANSI and box-drawing helpers
│   ├── skill.rs                # manual topic resolution
│   ├── skill/                  # embedded manual: SKILL.md + topic references
│   ├── tui.rs                  # browse/manage/select/review browser
│   └── testutil.rs             # test-only shared fixtures
└── tests/
    ├── integration.rs          # public CLI regression tests
    └── common/mod.rs           # integration-test Git fixtures
```

## Layer Responsibilities

### `main.rs` and `lib.rs`

`main.rs` parses `Cli` and calls `tome::run`. `lib.rs` resolves the skills and
manifest paths, then dispatches to one command adapter. It does not contain
command business rules.

### Command adapters

Mutation commands follow this shape:

```text
CLI arguments → application service → output formatting
```

- `commands/add.rs` constructs `SkillService`, calls `install`, and renders
  `InstallResult`. Unless `--no-deps`, it checks and summarizes readiness for
  installed skills.
- `commands/remove.rs` resolves the removal target through `SkillService`,
  selects/reviews exact names when interactive, then calls
  `SkillService::remove_selected`. All names are validated before any deletion.
- `commands/update.rs` constructs `UpdateService`, supplies the
  `UpdateReporter`, and renders the returned result. Unless `--no-deps`, it
  reports added, changed and removed requirements with constraints and offers
  installation separately (interactive consent or a `doctor --fix` hint).
- `commands/list.rs` builds inventory rows (tracked, stale, untracked), annotates
  readiness, runs the Manage browser, and reapplies the reloaded inventory with
  `ListResume`. Pressing `i` in Manage offers installation for the focused
  `missing` or `incompatible` skill.
- `commands/doctor.rs` opens a dependency session, runs diagnostics and
  announced interactive or trusted unattended installation, then prints text or
  JSON and returns exit code `0`, `2`, or lets execution errors exit `1`.
- `commands/deps.rs` shares best-effort readiness, annotation and interactive
  install helpers across `add`, `update`, `list` and the TUI; diagnostic failures
  warn and never fail a successful skill operation.
- `commands/skill.rs` prints `skill::document(topic)`.

`export` is a read-side command, and `skill` only prints embedded text.
`list` mixes read-side rendering with the inventory browser: in a TTY it marks
and removes through `SkillService::remove_selected`, otherwise it renders the
table or JSON. Its orchestration remains local because no second read backend or
separate read model is currently required; this is explicitly deferred in
ADR-0001. The shared primitive for "what counts
as a skill on disk" lives in `core/scan.rs` (ADR-0009).

### Application services

`SkillService` owns install and remove orchestration: source parsing, Git/file
source handling, repository detection, frontmatter validation, installation,
removal, and manifest updates. Both services receive their paths through
`services::ServiceConfig`. `SkillService::install` accepts an optional picker
closure that replaces the interactive TUI multi-select for multi-skill
repositories; commands pass `None` and tests inject a pure function.

`UpdateService` owns update orchestration: selecting manifest entries, grouping
Git sources, updating file URL sources, restoring missing local skills,
removing skills deleted from their source, installing skills that newly
appeared in a tracked repository, reconciling stale entries, and saving the
manifest. It emits reporter-neutral `ProgressPhase` and `RepoOutcome` events
through `UpdateReporter`. `progress.rs` is the terminal adapter for that seam.
`run_selected` shares the same repository grouping with the all/target scopes,
validates every exact key before work, and never syncs newly discovered skills.

`DependencyService` owns dependency analysis and readiness: it holds
`ServiceConfig`, refreshes stored `SkillAnalysis` values in `.skills.json`, and
`open()` returns a `DependencySession` carrying the refreshed manifest plus one
`Prober` cache shared across diagnostics and installation operations. Analysis
keeps raw requirements with declared/inferred provenance and hints; reports
combine every tracked skill's requirements so single-skill and cross-skill
conflicts list each source with constraints and block repair for that command.
The service builds `InstallCandidate` plans with retry plans, enforces consent,
and invalidates probed commands after an installation attempt. It keeps no
persistent readiness cache.

### Core modules

Core modules contain the concrete file, process, parsing, and manifest
operations used by the services and read-side commands. The current design has
one concrete disk-backed manifest and one concrete Git backend, so the service
layer calls those modules directly.

## Data Flows

### Install

```text
tome add source
  → parse Source
  → clone Git repository or download file URL
  → detect one or more skills
  → picker closure or TUI multi-select for multi-skill repositories
  → validate SKILL.md frontmatter
  → copy the selected skill directory
  → update .skills.json
  → render InstallResult
```

Local `file://` repositories are used by regression tests; no test requires a
network GitHub endpoint.

### Update

```text
tome update [name] [--interactive]
  → load manifest and select entries
  → group Git entries by remote; keep file URLs separate
  → clone/download each source
  → compare commits or file bytes
  → copy changed content and reconcile source deletions
  → install skills that newly appeared in the repository (untargeted update; skipped for groups with a partial selection, until `tome add` tracks every repository skill)
  → save manifest once
  → render reporter events and final summary
```

The seven reporter phases are `Downloading`, `Cloning`, `Checkout`, `Inspecting`,
`Checking`, `Copying`, and `Saving`. Verbose output is rendered by the command adapter.

Interactive terminals render a single crossterm live line in the style of `docker pull`:
a Braille spinner, a 10-cell block progress bar, the current phase, `source i/n`, and a
per-source elapsed timer (`46.3s`, or `1m 35s` beyond a minute). The bar shows one
monotonic 0-100 overall scale per source that never moves backward: git clone percent
maps to 0-35, sparse checkout percent to 35-60, and skills checked vs. total to 60-100
(see ADR-0011). `sync_found` extends the skill total when new skills are discovered in
a tracked repository, keeping the count from overflowing. Completed sources print a
permanent `✔` (clean) or `✖` (had failures/removals) line with their summary.
`--verbose` keeps detailed per-skill output and lets git show its own progress. Non-TTY
output is line-based and does not emit live progress cursor controls.

### Remove

```text
tome remove [name] [--force]
  → resolve the name, source label, or URL through SkillService
  → reject untracked targets before prompting
  → select exact keys if no target, then review (y confirms, Enter cancels)
  → confirm explicit targets unless --force
  → remove all resolved skill directories
  → remove their manifest entries
```

All three mutation flows share `fs::SkillTransaction`: replacement content is
copied into a hidden staging directory on the skills filesystem before the old
path is renamed into a backup. Removal also renames into that backup. Backups
are released only after `Manifest::save` writes, syncs and atomically replaces
the manifest. Dropping an uncommitted transaction restores its changes in reverse
order; if restoration fails, backup files are retained and their path is printed.
An unfinished replacement prevents manifest persistence. Update source failures
are isolated when staging has not changed the installed path; successful skills
can commit while failed skills remain intact. The CLI returns failure when any
update failed. This is in-process error recovery, without a durable crash journal
or locking between writers.

### List and export

`list` loads or rebuilds the manifest, reports stale entries without deleting
them, scans for manually placed skills, annotates readiness unless `--no-deps`,
and renders the inventory in manage mode in usable interactive terminals:
Space/a/n/Tab mark rows, `x` removes the marked set (or the focused row)
immediately via `SkillService::remove_selected`, and `i` requests dependency
installation for missing/incompatible readiness. After a change it reloads the
inventory while preserving the filter and cursor (`ListResume`). `--plain`,
`--json` and redirected output bypass the TUI.
`export` loads the manifest, sorts entries by skill name, and prints equivalent
`tome add` commands. `--interactive` filters these by exact selected manifest keys
and keeps all picker output on stderr, including when stdout is redirected.

### Skill dependencies

```text
tome add / update / list / doctor / TUI
  → DependencyService::open loads the manifest and refreshes SKILL.md analysis
  → declarations, setup sections/prose and setup blocks become requirements/mappings;
    incidental mentions, compatibility and allowed-tools become hints only
  → persist SkillAnalysis in .skills.json (schema-compatible optional map, analyzer version 2)
  → one Prober cache resolves each distinct command from PATH; built-in version probes for known tools
  → combine requirements per command; conflicts list every skill/provenance/constraint and block repair
  → report readiness (ready, missing, incompatible, conflict, unknown, —) with provenance
  → optional consent-checked install through bun/npm, uv/pipx, cargo or brew;
    failed managers need separate interactive retry consent, never unattended retry
  → recheck affected commands and refresh readiness
```

`tome doctor` maps missing, incompatible or conflicting requirements to exit
code `2`; unknown or absent requirements alone return `0`, and execution errors
exit `1` through the CLI error path. Unmet requirements and dependency-check
failures never fail `add` or `update`; `--no-deps` on `add`, `update` and
`list` skips analysis, checks and prompts.

### Embedded agent manual

`tome skill` prints a manual compiled into the binary with `include_str!`:
`src/skill/SKILL.md` (core) plus `commands.md`, `tui.md`, and `workflows.md`
loaded by topic. Progressive disclosure keeps the core small; topic files carry
the flag and workflow detail. `src/skill.rs` owns topic resolution and is
covered by tests for metadata, pointers, and unknown topics.

### Shared terminal lists

`tui.rs` owns browse, manage, multiselect and destructive-review modes, original
item indices, metadata search, selected-only filtering, paging and scrollable
details. Manage mode adds marking plus an immediate-removal outcome;
`ListItem::removable` encodes ownership so untracked directories stay read-only.
`ListItem::readiness` (`Option<Readiness>`) renders dependency readiness in wide
rows, details and search; in Manage mode the `i` key requests
`ListOutcome::InstallDependencies` only for `missing` or `incompatible`
readiness, while `conflict`, `unknown` and unannotated rows show notices.
`run_list_resuming` restores the filter query, cursor row and a footer notice
between sessions (`ListResume`); the marked-only view is not restored because a
removal deletes every mark.
The renderer respects current terminal cell dimensions and sanitizes control
characters in metadata. A session guard owns raw mode, cursor visibility and the
alternate screen on stderr; resize events recalculate the viewport. Tiny windows
show a resize hint and accept only cancellation. Enter while searching follows the active mode as described in
[terminal lists](specs/terminal-lists.md). Review filtering never changes the deletion set.

Command adapters build `ListItem` metadata from the manifest and scan results.
The service APIs stay independent of terminal events. `output.rs` maps operation
results to status rows: long interactive reports reuse browse mode after a count
summary, small reports stay inline, and noninteractive reports retain full output.
Default update progress stays compact; verbose update includes every result.
The legacy `SelectItem`/`multi_select` adapter remains supported.

## Architecture decision status

The service layer uses concrete Git and manifest implementations. The records
below distinguish deferred abstractions from decisions already in use.

- **ADR-0003 — `ManifestStore`:** the original `ManifestStore` repository
  pattern (in-memory `MemoryManifestStore` test double) was deferred and then
  superseded: ADR-0006 briefly extracted a trait, which ADR-0008 removed when
  the in-memory double proved unused and the trait became pure forwarding.
  `Manifest` now exposes `all_skills()` as an inherent method. Revisit if a
  second manifest backend or a mock-driven manifest seam is ever required.
- **ADR-0004 — `GitRepository`:** partially realized — sparse-clone logic
  lives in `core/git/git_sparse.rs`, but the `GitRepository` trait and
  `MockGitRepository` remain deferred. Revisit when a second Git backend
  (e.g. SSH auth, libgit2) or a mock-driven service seam is needed; Git CLI
  remains the selected backend.
- **ADR-0005 — domain model:** deferred. `SkillFrontmatter`, `ResolvedSkill`,
  and `InstallResult` are still plain data structs. Repo-geometry queries
  (`resolve_skills`, `sole_skill_dir`) are realized in `core/repo_detect` per
  ADR-0007, but the broader domain model (Skill with behavior, RepositoryRef,
  InstalledSkill) is not. Revisit when skills, repositories, or manifest
  relationships gain behavior that does not fit the current structs.
- **ADR-0009 — read-side scan** is *accepted*, not deferred: `core/scan.rs`
  centralizes the "what counts as a skill on disk" primitive.
- **ADR-0010 — presentation state as arguments** is *accepted*: `UpdateService::run`
  receives a `live: bool` computed by the caller; the `is_live` query was
  removed from the `UpdateReporter` trait.
- **ADR-0011 — monotonic overall progress scale** is *accepted*: `0-35` clone,
  `35-60` checkout, `60-100` skills checked, with `sync_found` extending the
  total.
- [ADR-0012](adr/ADR-0012-skill-dependencies.md) is accepted and implemented:
  dependency analysis, readiness checks, `tome doctor` and consent-checked
  package-manager installation.

## Testing

Unit tests live next to the module they exercise. The service layer has direct
unit coverage for file installation, source-based removal, invalid source
handling and dependency readiness. Public CLI integration tests cover add, list,
export, remove, update and doctor flows, including Git/file update regressions,
sparse checkout and dependency diagnostics.

The current quality gate is:

```bash
cargo gc fmt -- --check
cargo gc clippy --all-targets -- -D warnings
cargo gc test
git diff --check
```
