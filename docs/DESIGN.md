# Tome design decisions

[Product requirements](PRD.md) define user-visible behavior. This document
explains the design constraints behind it. The [architecture](ARCHITECTURE.md)
maps those constraints to the implementation.

## Storage and agent integration

One directory holds the installed skills and their manifest. This avoids
duplicate copies drifting between agents. Each agent must be configured to
read the chosen directory. Tome provides no agent-specific symlink farms,
format converters, hosted registry or telemetry.

Tome preserves the [Agent Skills](https://agentskills.io/specification)
directory layout. It validates the fields it consumes and a safe installation
name. Optional metadata outside that model passes through with the file.
The [YAML parser decision](adr/ADR-0002-single-yaml-parser.md) documents the
preprocessing step. Runtime activation and resource loading belong to agents.

## Sources and discovery

GitHub shorthand expands to an HTTPS Git remote. Explicit repository URLs
go through the Git CLI, including local repositories. This reuses the user's
Git configuration and avoids linking a second Git implementation. Direct
Markdown file URLs use curl and have no Git history.

Include a root `SKILL.md` when present. Use the first populated bundle among
`skills/`, `Skills/`, `.claude/skills/` and `.agents/skills/`. Fall back to
plugin-marketplace layouts (`plugins/<plugin>/skills/`, merged across plugins),
then to top-level skill directories only when no bundle is populated.
Support `Skills/<agent>/<skill>/SKILL.md` with deduplication across agents.
The [repository resolver](adr/ADR-0007-repo-geometry-resolver.md)
keeps discovery consistent across installation and updates. Sparse checkout
reduces transfer. A full checkout can recover tracked paths outside the
sparse selection.

## Manifest

A disk-backed JSON map keeps ownership inspectable without a database. The
key is the installed skill name. The following example illustrates one
partially tracked Git source.

```json
{
  "skills": {
    "debugging": {
      "source": "example/tools",
      "path": "skills/debugging",
      "updated": "2026-12-15T08:00:00Z",
      "version": "1.0.0",
      "description": "Investigate failures",
      "commit": "a1b2c3d",
      "branch": "main",
      "remote": "https://github.com/example/tools.git",
      "partial": true
    }
  }
}
```

The optional `partial` flag defaults to false. It prevents automatic expansion
of a source after a subset install or partial removal. Direct file entries use
a `file:` commit marker. Local Git repositories retain their Git revision.
A rebuilt entry can have an unknown source, so ownership alone does not prove
that a skill can be fetched again.

The [read-side scan](adr/ADR-0009-read-side-skill-scan.md) supplies a consistent
view of valid skill directories. Missing and malformed manifests have different
recovery rules in the [product requirements](PRD.md#skill-and-inventory-contracts).

## Failure isolation

Stage filesystem changes and replace the manifest atomically to protect the
previous installation on handled errors. Skip existing paths unless replacement
is explicitly requested. Replacing a symlink changes the link itself and leaves
its target intact. Clean up temporary downloads and clones. The
[transaction description](ARCHITECTURE.md#remove) defines rollback limits.

## Skill dependencies

[Skill dependencies](specs/skill-dependencies.md) extend the manifest with an
optional top-level `analysis` map keyed by skill name. Each skill analysis keeps
effective requirements with `declared`/`inferred` provenance, conflicting
constraints, install mappings, supporting hints, a content hash and the analyzer
version. Local availability, versions and readiness remain transient and are
recomputed per invocation. Deterministic setup discovery recognizes explicit
declarations, setup sections/blocks and setup prose; incidental mentions,
`allowed-tools` and `compatibility` are hints only. Declarations override
inferred requirements for the same command.

Installation is delegated to available package managers only after explicit
consent, with Bun before npm and uv before pipx; a failed manager requires a
separate interactive retry consent and unattended runs never retry. Conflicting
requirements list every affected source with constraints and block repair for
that command. Tome validates package identifiers and invokes managers with
direct arguments, never shell text extracted from a skill.
