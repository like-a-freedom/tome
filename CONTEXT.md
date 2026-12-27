# Tome implementation vocabulary

See the [domain glossary](GLOSSARY.md) for product terms. This reference
maps them to types, storage and services in the current implementation.

## Core Concepts

**Skill** — An AI agent instruction set packaged as a `SKILL.md` file with YAML frontmatter (name, description and optional version). Skills are the atomic unit of tome.

**Manifest** — The `.skills.json` file that records tracked skills, their source repos, commit hashes, and installation metadata. Manual additions can exist outside the manifest.

**SkillEntry** — A single record in the manifest: tracks one installed skill's source, commit, remote URL, branch, path, version, and timestamps, plus a `partial` flag marking a source the user declined part of — a subset install, or removing part of a tracked repository (update must not adopt the skills the user declined). A file-URL skill is identified by its `commit` value being the `FILE_URL_COMMIT` sentinel (`"file:"`).

**ScannedSkill** — A skill directory discovered in the Skills Directory by the read-side scan: the directory name plus its parsed frontmatter. The single definition of "what counts as a skill on disk" (see ADR-0009).

**ResolvedSkill** — A skill that has been located in a repository and validated, ready for installation. Contains repo path, frontmatter, label, commit hash, remote URL, branch, and whether it came from a partial selection.

**InstallResult** — The outcome of an install operation: lists of installed, skipped-tracked, and skipped-existing skill names.

## Dependencies

**Requirement** — One required executable plus its parsed numeric version constraints and a `declared` provenance flag (`src/core/deps.rs`). Parsed from `metadata.tome.requires` lines (`declared = true`) or inferred from Markdown setup instructions (`declared = false`).

**Version / VersionConstraint / Operator** — Manual numeric version parser and single constraint operators `=`, `<`, `<=`, `>`, `>=` (`src/core/deps/version.rs`); wildcards and package-manager range expressions are rejected. Interval satisfiability treats versions as dense tuples, so `>1.2 <1.3` is compatible.

**PackageRef** — A validated ecosystem-prefixed package identifier such as `npm:@giftsofprometheus/cli`, parsed from `metadata.tome.install.<command>`; the command part of the key is also validated.

**SkillAnalysis** — Persisted per-skill analysis stored in the manifest's optional top-level `analysis` map keyed by skill name. It holds effective raw `requirements` with provenance (conflicting constraints retained), internal `conflicts`, `installs`, `hints`, `content_hash` and `analyzer_version` (`ANALYZER_VERSION = 2`). Freshness compares `content_hash` with the current `SKILL.md` contents and `analyzer_version`; availability, installed versions and readiness are never persisted.

**InstallMapping** — A command-to-package link with `declared` and `evidence` fields, produced by an explicit declaration or deterministic setup discovery.

**Discovery / analyze** — `discover` scans setup sections, fenced setup blocks and recognized setup prose deterministically (`src/core/deps/discovery.rs`); incidental mentions, `allowed-tools` and `compatibility` become hints only. `analyze` combines `parse_declarations` from the frontmatter (`src/core/spec.rs`) with inferred requirements (`src/core/deps/analyzer.rs`); declarations override inferred requirements for the same command.

**Readiness** — Enum with specification labels `ready`, `missing`, `incompatible`, `conflict`, `unknown` and `—` (`Readiness::None`).

**CommandCheck / Prober / Observation** — `Prober` resolves each distinct executable once per session/prober cache from `PATH` and runs built-in version probe arguments for known tools only; unfamiliar tools are checked by `PATH` lookup alone, and probe failures yield an unverifiable `None` observation. `CommandCheck` holds one command's readiness, installed version, constraints and `declared` provenance.

**Conflict / intersect_requirements** — Combines requirements per command and reports incompatible sources as strings carrying skill, provenance and constraints (`"skill (declared): node >=22"`); conflict readiness blocks repair for that command. Global conflicts are computed from every tracked skill's raw requirements, so single-skill and cross-skill conflicts are both reported.

**InstallPlan / Manager / Consent / InstallRequest** — Validated package manager selection (`Manager::ALL`, `install_verbs`) and direct argv plan (`bun add -g`, `npm install -g`, `uv tool install`, `pipx install`, `cargo install`, `brew install`). `build_retry_plan` supplies the next available manager after a failure; `may_install` enforces interactive consent, or unattended `TrustedSource` approval limited to declared mappings from the named source and never retries.

**DoctorReport / SkillReport / InstallCandidate / FixOutcome / requirement_diff** — Dependency service output models. `SkillReport` includes conflicts and hints; `InstallCandidate` carries `retry_plan`; `requirement_diff` reports added, changed and removed requirements with before/after constraints after an update.

**ListItem.readiness** — `Option<Readiness>` shown in wide rows and details and included in search; in Manage mode `i` requests `ListOutcome::InstallDependencies` only for `missing` or `incompatible` readiness (not for `conflict`, `unknown` or unannotated/`--no-deps` rows).

## Sources

**Source** — A parsed input to `tome add`: accepts GitHub shorthand, a repository URL or a direct Markdown file URL.

**File URL** — An `http(s)://` or `file://` URL whose path ends with `.md` or contains `skill.md` (lowercase). The CLI downloads the single SKILL.md file via `curl` rather than cloning a repository. Identified in the manifest by the `FILE_URL_COMMIT` sentinel (`"file:"`) in the `commit` field.

## Repositories

**RepoType** — Classification of a cloned repository: `SingleSkillAtRoot` (one SKILL.md at root), `SingleSkillInDir` (one skill in a subdirectory), `MultiSkill` (multiple skills in subdirectories).

**SkillInfo** — A detected skill within a repository: name, path relative to repo root, optional description.

## Operations

**Sparse Clone** — A git clone that checks out only skill-relevant directories (`skills/`, `Skills/`, `.claude/skills/`, `.agents/skills/`, `plugins/<plugin>/skills/`) plus sibling directories, reducing download size.

**Stale Entry** — A manifest entry whose skill directory no longer exists on disk. Listing preserves the entry. Update can restore the skill or reconcile an upstream deletion.

**Untracked Skill** — A skill directory on disk that exists in the skills directory but is not tracked in the manifest. `list` shows it read-only (`removable = false`).

**Mark** — The transient selection in the `list` inventory (Space/a/n); `x` removes the marked set immediately. The mark never outlives the inventory session.

**ListResume** — The browser session context restored after an in-place removal: filter query, focused row and footer notice. The marked-only view is not restored because a removal deletes every mark.

## Paths

**Skills Directory** — The local directory where skills are installed (default: `~/.agents/skills/`). Configurable via `--dir` or `SKILLS_DIR` env var.

**SKILL_SUBDIRS** — The set of directory names within a repository that may contain skills: `["skills", "Skills", ".claude/skills", ".agents/skills"]`. After those, plugin-marketplace layouts are scanned: `plugins/<plugin>/skills/` (or `Skills/`) for every plugin directory (`PLUGIN_PARENT_DIRS = ["plugins", "Plugins"]`, `PLUGIN_SKILLS_DIRS = ["skills", "Skills"]`), merged across plugins with name deduplication. The first *populated* bundle wins on both resolvers (fs scan and git-tree scan).

**SKIP_DIRS** — Directories to skip when scanning for skills and collecting sparse-checkout paths (defined in `src/core/dirs.rs`; any dot-directory is also skipped, via the shared `is_skipped_dir_name` predicate): `.git`, `.github`, `.claude-plugin`, `.cursor`, `.agents`, `node_modules`, `target`, `dist`, `build`, `__pycache__`, `.claude`, `.gemini`, `.opencode`, `.codex`, `.windsurf`.

## Services

**SkillService** — Application service managing skill lifecycle: install (from git or file URL) and remove. Removal validates every target, deletes transactionally, and marks the remaining entries of each affected source partial.

**UpdateService** — Application service managing skill updates: stale detection, git-group updates, file-skill updates, and installing new skills that appear in tracked repositories (from an untargeted update; skipped for groups containing a partial entry — a subset install or a partial removal; `tome add` clears that state once the repository is fully tracked).

**UpdateReporter** — Pure observer trait for update progress events (start, repo_started, phase, skill_checked, clone_progress, checkout_progress, sync_found, repo_finished); the service never queries the reporter for policy. Terminal liveness is passed into `UpdateService::run` as an argument by the caller (see ADR-0010).

**DependencyService** — Application service owning `ServiceConfig`; refreshes stored `SkillAnalysis` values in `.skills.json` and exposes `open()` to create a per-invocation `DependencySession` that holds the refreshed manifest and one shared `Prober` cache. The session computes `DoctorReport`, lists `InstallCandidate` values, announces/confirms installs (including separate consent for retry after a failed manager), and invalidates probed commands after installation. `commands/deps.rs` adapts it best-effort for `add`, `update`, `list` and the TUI; `commands/doctor.rs` exposes `tome doctor`, `--fix`, `--yes`, `--trust-source` and `--json`. `--no-deps` on `add`, `update` and `list` skips analysis, checks and prompts for that invocation.

**Overall Progress** — A monotonic 0-100 value per update source shown as the live bar. It never moves backward: clone percent maps to 0-35, sparse checkout percent to 35-60, and checked/total skills to 60-100 (see ADR-0011).
