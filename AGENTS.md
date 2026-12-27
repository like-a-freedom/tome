# tome

## Code Navigation Rules

ALWAYS use octocode MCP tools before reading files directly:
- Use `semantic_search` to find relevant code by meaning
- Use `view_signatures` to understand file structure
- Use `graphrag` to explore dependencies between files
- Use `structural_search` for AST-level pattern search (replaces grep/rg)

NEVER:
- Run grep, rg, find to locate code — use semantic_search instead
- Read entire files to understand structure — use view_signatures instead
- Guess file locations — use graphrag overview first

WORKFLOW for any task:
1. graphrag overview → understand project structure
2. semantic_search → find relevant files
3. view_signatures → inspect structure of found files
4. Read only specific sections if needed

Minimal CLI for managing AI agent skills in a centralized `.agents` directory.

## Build

```bash
cargo build              # debug build
cargo build --release    # release build (stripped, LTO=thin, ~1 MB)
```

## Test

```bash
cargo test               # all unit tests
cargo test integration   # integration tests (requires git)
```

## Quality gate (mandatory)

Before claiming work is complete, **always** run:

```bash
cargo clippy --all-targets   # zero warnings required
cargo test                   # all tests must pass
cargo fmt -- --check         # formatting must be clean
```

All three must pass clean before any commit or PR.

### Documentation

Use `context7` MCP to query library documentation (e.g. crossterm, clap, serde).
For deep research, use `keenable` CLI for web sources and `giftsofprometheus` CLI alongside it when AI engineering talks and transcripts are relevant. Follow the `keenable-cli` and `giftsofprometheus` skills for usage.

## Run

```bash
cargo run -- add owner/repo
cargo run -- add owner/repo@skill-name
cargo run -- add owner/repo --no-sparse
cargo run -- add owner/repo --no-deps
cargo run -- add file:///path/to/local/repo
cargo run -- list
cargo run -- list --json
cargo run -- list --plain --no-deps
cargo run -- remove skill-name
cargo run -- update
cargo run -- update --verbose
cargo run -- update my-skill
cargo run -- update --no-sparse
cargo run -- update --no-deps
cargo run -- doctor
cargo run -- doctor my-skill --json
cargo run -- doctor --fix
cargo run -- doctor --fix --yes --trust-source owner/repo
cargo run -- export
cargo run -- skill
cargo run -- skill tui
SKILLS_DIR=/path/to/skills cargo run -- list
```

## Code style

- Rust edition 2024, 2018+ module style (no `mod.rs`)
- All functions return `anyhow::Result<T>` with `.context()` for errors
- Named constants for all numeric literals (no magic numbers)
- Unit tests in `#[cfg(test)] mod tests` blocks within each source file
- Shared test helpers in `src/testutil.rs` (lib) and `tests/common/mod.rs` (integration)
- Integration tests in `tests/integration.rs`
- `clap` derive for CLI args, `serde` for serialization

## Architecture

```ascii
main.rs → lib.rs::run() → commands/{add,list,remove,update,export,skill,doctor,deps}
                           services.rs → services/{skill_service,update_service,deps_service}
                                         ServiceConfig (shared paths)
                           core/{spec,manifest,git,git_sparse,repo_detect,commit,dirs,install,parse_source,scan,deps}
                           core/deps/{analyzer,discovery,install,probe,version}
                           skill.rs + skill/ (embedded agent manual, include_str!)
                           output.rs (shared format/print functions)
                           fs.rs (temp dirs, directory copy)
                           progress.rs (compact update status)
                           style.rs (ANSI helpers, box-drawing)
                           tui.rs (browse/manage/select/review modes)
```

Key design decisions in `docs/DESIGN.md`, full architecture in `docs/ARCHITECTURE.md`.

## Project scope

- GitHub public repos only (v1)
- File URL support: `file:///path/to/local/repo`
- SKILL.md format only, no translation
- `.agents/skills/` as single source of truth, `.skills.json` manifest
- `.agents/skills/` bundle support: sparse-checkout fetches nested `.agents/skills/` when present
- `Skills/` directory support: detects `Skills/<agent>/<skill-name>/SKILL.md` with deduplication across agents
- Plugin-marketplace support: detects `plugins/<plugin>/skills/<skill-name>/SKILL.md` (and `Plugins/`, inner `Skills/`) with deduplication across plugins, after the bundle directories above
- Top-level skill directories: detects `skill-name/SKILL.md` at repo root
- `tome update` uses compact crossterm progress in interactive terminals and stays line-based in non-TTY output
- `tome export` outputs `tome add` commands for all tracked skills (sorted alphabetically)
- `tome update` installs skills that newly appear in tracked git repositories, pinned to the source commit; targeted `tome update <name>` does not sync new repo skills; sources installed with a partial skill selection (subset picked in the picker, `@skill-name`, `--path` on a multi-skill repo, or removing part of a tracked repo) are never auto-expanded until a later `tome add` tracks every skill in that repository
- `tome skill [topic]` prints the embedded agent manual (core SKILL.md plus `commands`, `tui`, `workflows` references) — progressive disclosure, shipped inside the binary
- `tome doctor [name]` diagnoses skill command/runtime dependencies; human output is problems-only (declared problems grouped by command with their fix command, inferred problems in a short separate section, healthy skills in one summary line), `--fix` installs approved fixes and reports a tally plus remaining problems with manual fix commands, `--yes --trust-source owner/repo` authorizes unattended declared installs, and `--json` is machine-readable (hints truncated); exit codes are 0 (clear), 2 (missing/incompatible/conflicting) and 1 (execution error)
- Skill dependency declarations use `metadata.tome.requires` and `metadata.tome.install.<command>`; combined declarations, inferred setup evidence, conflicts and hints are stored in `.skills.json` under `analysis`, while availability, versions and readiness are recomputed per invocation
- `add`, `update` and `list` accept `--no-deps` to skip analysis, checks and prompts; the TUI inventory shows readiness and `i` offers installation for `missing` or `incompatible` requirements
- Package managers are invoked with validated direct arguments and explicit consent (Bun before npm, uv before pipx, cargo, brew); shell text from skills is never executed
- No telemetry, no server, no configuration beyond `.skills.json`

## Local Cargo commands

- For local Rust builds, checks, tests, and lints that call Cargo directly, use the `cargo gc` CLI (for example, `cargo gc build`, `cargo gc check`, `cargo gc test`, and `cargo gc clippy`). Preserve the documented arguments and use project-specific wrappers where required.
