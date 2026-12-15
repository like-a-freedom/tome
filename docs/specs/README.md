# Tome specifications

Start with the [product requirements](../PRD.md) for the CLI contract.
Each feature below owns its detailed behavior. The [design](../DESIGN.md)
and [architecture](../ARCHITECTURE.md) explain implementation choices.

| Feature | Status | Owns |
| --- | --- | --- |
| [Terminal lists](terminal-lists.md) | Implemented | Shared modes, keys, rendering and output channels |
| [Installation selection](install-selection.md) | Implemented | Selection defaults and partial sources |
| [Inventory removal](inventory-removal.md) | Implemented | Immediate removal, ownership and inventory refresh |
| [Skill dependencies](skill-dependencies.md) | Implemented | Detection, consent, readiness and repair |

## Conventions

Keep one permanent file per feature with a stable, lowercase, hyphenated name.
Use the same sections in the product requirements and each feature specification.

| Section | Contents |
| --- | --- |
| Status | Distinguish approved behavior from behavior available in the binary. |
| Scope | Identify the user need and which rules this document owns. |
| Behavior | Define observable behavior, defaults and data contracts. |
| Boundaries | State exclusions, failure handling and safety limits. |
| Acceptance criteria | Give verifiable scenarios and expected outcomes. |
| Related documents | Link directly to the owning specification, glossary or decision record. |

Define a shared rule once and link to it from dependent features. Keep
implementation plans independent. Neither document type links to the other.
