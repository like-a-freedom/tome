# ADR-0012: Delegate skill dependency installation to package managers

## Status
Accepted and implemented on 2026-12-15.

## Context
A skill can be installed while a command it requires is missing. Several skills
and unrelated applications may share the same command.

## Decision
Tome automatically checks local commands, runtimes and version requirements
when installing, updating or listing skills, and through `tome doctor`. Author
declarations take precedence over hints from `compatibility`, `allowed-tools`
and deterministic analysis of Markdown. Tome distinguishes inferred
requirements from declared ones. Discovery requires no language model or
network service.

Tome asks for explicit consent before invoking a package manager and never
executes arbitrary commands copied from skill text. For npm packages, prefer
Bun, then npm. An unavailable Bun permits automatic selection of npm. A failed
Bun installation requires fresh consent before retrying with npm; an unattended
run never retries. The package manager owns the installation. Removing a skill
leaves its dependencies in place. Conflicting requirements list every affected
skill, provenance and constraint, and block repair for that command.

Keep requirements, conflicts, install mappings and hints in the skill manifest.
Recompute readiness on each invocation because the environment can change
independently of the skill. Unattended consent applies only to declared
dependencies and package mappings from a source explicitly trusted for the
current invocation. This limits the effect of blanket approval when a user
manages skills from multiple sources.

## Consequences
Dependency checks cover local executables only. Project libraries, MCP servers,
credentials and dependencies between skills are outside the initial scope.
Missing or incompatible tools leave the skill installed. See the
[dependency design](../specs/skill-dependencies.md)
for the author and user interfaces.
