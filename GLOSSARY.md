# Tome

Tome manages agent skills. Terms for [skill dependencies](docs/specs/skill-dependencies.md) describe implemented behavior. See [implementation vocabulary](CONTEXT.md) for code-level details.

## Inventory

**Skill**:
A set of agent instructions and optional supporting files distributed together.

**Source**:
The repository or individual file from which a **skill** is installed.

**Tracked skill**:
A **skill** recorded in the local inventory. Its source may be unknown after recovery.

**Partial source**:
A **source** for which the user chose to keep only some skills. Routine updates respect that choice.

## Dependencies

**Skill dependency**:
A local command or runtime that a skill needs, including any required version.

**Declared dependency**:
A **skill dependency** that the skill author explicitly identifies in a structured declaration.

**Inferred dependency**:
A possible **skill dependency** suggested by instructions or other clues in a skill. A mention alone does not establish that the tool is required.

**Hint**:
Supporting text that may mention a tool or version without establishing a **skill dependency**, such as `compatibility`, `allowed-tools`, ordinary examples or incidental mentions. Hints are shown as supporting information and are never checked or installed.

**Skill readiness**:
The extent to which the current machine satisfies a skill's known local **skill dependencies**. An installed skill can still lack a required command or a compatible version.

**Dependency conflict**:
A set of requirements for the same command that no single version can satisfy. A missing command alone does not constitute a conflict.

**Trusted source**:
A skill origin explicitly authorized by the user for unattended installation of **declared dependencies** during a single operation. Trust does not extend to **inferred dependencies**.
