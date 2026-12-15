# Tome product requirements

## Status

Implemented. [Skill dependencies](specs/skill-dependencies.md) cover
readiness checks, `tome doctor` and consent-checked package-manager
installation.

## Scope

Developers using several coding agents need one inventory of skills, a way to
update selected sources and control over which skills stay installed. Authors
need to distribute a skill and its supporting files from a repository. Agents
and scripts need predictable output and a built-in usage reference.

Tome manages one skills directory. The default is `~/.agents/skills/`.
Override it with `--dir <path>` or `SKILLS_DIR`. Agents read this directory
directly. See [installation and usage](../README.md#install).

## Behavior

### Commands

| Command | Contract |
| --- | --- |
| `add <source>` | Install a skill or selection. Use `--path <dir>` to target a directory, `--force` to replace an existing entry or path, and `--no-deps` to skip dependency checks. |
| `list` | Show tracked, stale and untracked skills. Use the inventory browser in an interactive terminal, `--plain` for a table or `--json` for machine output. `--no-deps` skips dependency checks. |
| `update [name]` | Refresh all tracked sources or one skill. Use `--interactive` instead of a name to select exact keys, `--verbose` for per-skill results, and `--no-deps` to skip dependency checks. |
| `doctor [name]` | Diagnose readiness for all skills or one skill. Use `--fix` to offer installation, `--yes` with `--trust-source` for unattended declared installs, and `--json` for machine output. Exit `0` when clear, `2` for missing, incompatible or conflicting requirements, and `1` on execution errors. |
| `remove [target]` | Resolve a skill, source label or URL. Without a target, select tracked skills interactively and review them. Only an explicit target permits `--force` to bypass confirmation. |
| `export` | Print install commands sorted by skill name. Use `--interactive` to export a subset, with picker output on stderr. |
| `skill [topic]` | Print the embedded manual or its `commands`, `tui` or `workflows` reference without fetching files. An unknown topic fails and lists valid topics. |

### Installation and updates

- Accept GitHub shorthand (`owner/repo`, `owner/repo@skill-name`), Git URLs
  including local `file://` repositories, and direct Markdown file URLs.
  Repository installs copy the skill directory, including bundled scripts,
  references and assets. A direct download supplies one file.
- Discover root and top-level skills, supported bundle directories and
  agent-specific layouts as described in [design decisions](DESIGN.md#sources-and-discovery).
  Use sparse checkout by default. Both add and update accept `--no-sparse`.
- Use [installation selection](specs/install-selection.md) for multi-skill
  repositories. Skip tracked names and existing paths unless forced.
- Group Git updates by remote. Compare Git revisions or direct file content.
  Restore missing local skills when the source still supplies them. Check the
  committed tree before treating a missing checkout path as an upstream deletion.
- Only a full update of a fully tracked source adopts newly discovered skills,
  pinned to the same source revision. A subset install or partial removal
  preserves the user's selection until a later add tracks the complete source.
  Named and interactive updates never expand the selected set.

### Skill dependencies

Follow the [skill dependencies contract](specs/skill-dependencies.md). `add`,
`update` and `list` report dependency readiness unless `--no-deps` is passed.
`update` shows added, changed and removed requirements with constraints and
offers installation separately. `doctor` diagnoses all skills or one named
skill, can offer consent-checked installation, and exposes machine-readable
JSON and exit codes `0`/`1`/`2`. The TUI inventory shows readiness and offers
`i` to install `missing` or `incompatible` requirements.

### Skill and inventory contracts

A skill requires a `SKILL.md` with YAML frontmatter. Tome reads `name`,
`description` and optional `version`. The name must be a safe single directory
component of at most 50 UTF-8 bytes. A missing version displays as unspecified.
Other metadata such as authors, tags, platforms, license, repository and
documentation links can accompany a skill. The current parser ignores these
fields. Agents decide when to load instructions and resources.

```markdown
---
name: systematic-debugging
description: Investigate failures and verify fixes.
version: "1.0.0"
---
Reproduce the failure before changing the implementation.
```

The manifest records ownership. With no manifest, `list` rebuilds from valid
skill directories. Those entries are tracked with an unknown source. With an
existing manifest, additional manual skills are untracked and read-only.
Missing directories produce stale entries that survive listing. Malformed
manifests produce an error. See the [manifest contract](DESIGN.md#manifest).

`list --json` returns an array. Each row has string fields `name`, `version`,
`source` and `description`, plus boolean `tracked`. An empty inventory returns
`[]`. Diagnostics stay off stdout.

### Removal and recovery

The [inventory](specs/inventory-removal.md) supports immediate removal.
The separate `remove` command requires confirmation unless explicitly forced.
Both operate on manifest keys. Validate every target before deleting anything.
Stage changes until the manifest is saved. Roll back on a fatal error. Updates
can commit successful skills while reporting failures with a nonzero exit.
See [transaction behavior](ARCHITECTURE.md#remove).

## Boundaries

Tome provides no agent-specific mirroring, format translation, marketplace,
ranking, telemetry, session memory, server API or durable backup service.
Concurrent mutations and crash recovery are outside the transaction guarantee.
Git operations require the Git CLI. Direct downloads use curl. Local repositories
allow offline use. The CLI does not execute bundled skill scripts or shell text
extracted from dependency hints; package managers own tool installation.

## Acceptance criteria

- Install from a local repository and a direct Markdown URL in isolated directories.
  Validate required fields, preserve bundled files for the repository and reject
  unsafe names. A failed replacement retains the previous installation.
- Exercise full, partial and targeted updates after adding an upstream skill.
  Only the eligible full update adopts it. Reject an unexpected skill rename
  without losing the installed copy.
- Compare a missing manifest, malformed manifest, stale entry and manually added
  directory. Verify ownership in JSON and retain untracked paths on removal.
- Verify selection, filtering, deletion, confirmation and redirected output
  against the [terminal lists contract](specs/terminal-lists.md).
- Export a subset and verify the order and clean stdout. Request each manual
  topic offline and verify that an unknown topic fails.
- Check readiness and installation behavior against the
  [skill dependencies contract](specs/skill-dependencies.md).
- Keep one installed copy per skill name and collect no telemetry. The original
  performance targets are under five seconds per skill installation and under
  ten seconds for a full update. These are goals without a defined benchmark.

## Related documents

- [Specification index](specs/README.md)
- [Design decisions](DESIGN.md)
- [Architecture](ARCHITECTURE.md)
- [Domain glossary](../GLOSSARY.md)
