# Skill dependencies

## Status

Implemented.

## Scope

Check the local commands and runtimes a skill requires and offer installation
through an available package manager. Project libraries, MCP servers,
credentials and dependencies between skills are outside this release.

## Behavior

### Author declarations

Use string values in the existing [Agent Skills metadata](https://agentskills.io/specification).
For example, an author could declare the Gifts of Prometheus requirements as follows.

```yaml
metadata:
  tome.requires: |
    node >=22.12
    giftsofprometheus
  tome.install.giftsofprometheus: npm:@giftsofprometheus/cli
```

Each line names an executable and may include numeric version constraints.
Support `=`, `<`, `<=`, `>` and `>=`. All constraints on a line must hold,
as in `python >=3.11 <4`. Other examples include `gh =2.60.0` and `git`.
Wildcards and package-manager-specific range expressions are out of scope.
The install key maps the executable to a package. The prefix identifies the
ecosystem, so an npm package can be installed with Bun.

### Discovery

| Evidence | Treatment |
| --- | --- |
| Author declaration | Check the requirement and offer installation when a package is known. |
| Recognized setup instructions such as `command -v`, `npm install -g` or `brew install` | Check and label as inferred. Offer installation only with an identified package. |
| Tool permissions, ordinary examples or incidental mentions | Show as hints only and never check or install. |

Prefer declarations over inference: a declared requirement for a command replaces
inferred requirements for that command. Treat `compatibility` as supporting text
and `allowed-tools` as tool-permission hints. Use deterministic parsing without
a model or network service. Construct package manager arguments from validated
package identifiers. Never run extracted shell text.

Associate a command with a package only through an explicit mapping or an
unambiguous check and installation instruction in the same setup block.
Do not infer a package from the executable name or maintain a mapping registry.
An ambiguous mapping still permits checking a known command.

### Installation

| Ecosystem | Manager preference |
| --- | --- |
| JavaScript | Bun, then npm |
| Python CLI | uv tool, then pipx |
| Rust | cargo install |
| System tools | Homebrew |
| Other | Manual instructions |

Do not bootstrap a missing package manager. If Bun is absent, select npm when
available. If Bun fails, show the error and request separate consent to retry
with npm. Require consent for installation and upgrades. Recheck the command
on PATH after installation. Keep shared tools when a skill is removed.

### Consent

Show the package, manager, evidence source and exact command before installation.
Reject URLs, local paths, privilege escalation and skill-supplied flags. Invoke
the selected manager directly with separate arguments.

Without a terminal, default to diagnostics only. Unattended installation requires
all three options, as in `tome doctor --fix --yes --trust-source owner/repo`.
Only explicitly declared requirements with declared package mappings from the
named source qualify. Match against the recorded installation source. Trust
expires at the end of the invocation. Inferred installations always require
interactive confirmation. Never treat a failed Bun invocation as permission
to retry with npm.

### Checks and conflicts

Analyze existing installations on first use without cloning or reinstalling.
Store declarations and analysis results in `.skills.json`. Refresh the analysis
when the contents of `SKILL.md` or the analyzer version changes. Keep local availability,
versions and readiness out of persistent storage. Resolve each distinct executable
once per invocation and refresh affected checks after a package operation.

Use built-in version probes for known tools only. Check unfamiliar commands by
PATH lookup alone. Report an unverifiable version constraint as `unknown`.
Combine compatible requirements for the same command. If their intersection is
empty, list the affected skills, provenance and constraints and block repair for
that command. Show provenance (`declared` or `inferred`) on requirement checks.
Leave management of parallel runtime versions to external tools.

### User experience

| Surface | Behavior |
| --- | --- |
| `tome add` | Check after installation. |
| `tome update` | Check changed skills, show added, changed and removed requirements, and offer installation separately. Retain tools no longer required. |
| `tome list` | Summarize readiness in human output. Preserve the existing `--json` schema. |
| TUI | Show readiness in the inventory and offer a dependency installation action for `missing` or `incompatible` requirements; `conflict` and `unknown` are not offered as installs. |
| `tome doctor [name]` | Diagnose all installed skills or one named skill. |
| `tome doctor --fix` | Offer to resolve detected problems. |
| `tome doctor --json` | Emit machine-readable diagnostics. |

Support `--no-deps` on `add`, `update` and `list` to skip dependency analysis,
checks and installation prompts for that invocation. Keep the skill installed
even when a requirement is unmet. Dependency-check failures in `add`, `update`
and `list` warn without turning a successful operation into a failure; `doctor`
reports execution errors with exit code `1`.

| Readiness | Meaning |
| --- | --- |
| `ready` | All identified requirements are satisfied. |
| `missing` | A required executable is absent. |
| `incompatible` | An installed version falls outside the required range. |
| `conflict` | No single version satisfies the combined constraints. |
| `unknown` | A requirement exists but cannot be verified. |
| — | No requirements were identified. |

Unmet requirements do not turn a successful skill installation or update into
a failure. The exit codes for `doctor` apply to both text and JSON output.

| Code | Meaning |
| --- | --- |
| 0 | No detected violations, including cases with only unknown or absent requirements |
| 1 | Execution error |
| 2 | Missing, incompatible or conflicting requirements |

## Boundaries

A successful skill installation is independent of readiness. A repository
cannot authorize package installation by naming itself as trusted. Unattended
approval covers only explicit mappings from the source named by the caller.
Removing a skill never uninstalls tools that other applications may share.

## Acceptance criteria

- Analyze an existing installation twice. Reuse unchanged declarations and
  refresh command availability. Editing the skill or changing the analyzer
  version invalidates the stored analysis.
- Check two incompatible requirements for one command. Report both sources,
  return 2 and leave the conflicting tool untouched.
- Verify that a failed Bun installation never triggers an unattended npm retry.
  If Bun is absent from the outset, select npm when available.
- Preserve the JSON inventory schema. Report unverified versions as `unknown`
  and return 0 when there are no violations or execution errors.
- With `--no-deps`, skip analysis, checks and installation prompts.

### Example with an existing skill

The [Gifts of Prometheus skill](https://github.com/giftsofprometheus/giftsofprometheus-cli/blob/main/skills/giftsofprometheus/SKILL.md)
places its requirements in Setup. The declaration above illustrates how the
author could express the same requirements. With the current prose, infer
`node >=22.12` and link `command -v giftsofprometheus` to the adjacent
`npm install -g @giftsofprometheus/cli` instruction.

With compatible Node.js, Bun available and the CLI missing, show the inferred
mapping and offer `bun add -g @giftsofprometheus/cli`. If accepted, recheck PATH.
If declined, retain the skill and report the missing CLI. Even explicit trust
in this repository cannot authorize that inferred installation unattended.

## Related documents

- [Product requirements](../PRD.md)
- [Ownership and consent](../adr/ADR-0012-skill-dependencies.md)
- [Domain glossary](../../GLOSSARY.md)
