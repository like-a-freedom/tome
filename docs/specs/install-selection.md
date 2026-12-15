# Installation selection

## Status

Implemented.

## Scope

Choose skills from one repository without accidentally installing a large
collection. This specification owns the initial selection and its effect on
future updates. The shared picker owns navigation and filtering.

## Behavior

| Input | Result |
| --- | --- |
| One discovered skill | Install directly. |
| 2–20 skills | Open Select with every skill marked. |
| 21 or more skills | Open Select with nothing marked. |
| `owner/repo@skill-name` or `--path <dir>` | Resolve the requested skill directly. |

A mark belongs to the underlying skill, independent of its position in the
viewport. Show the selected count, matching count and available shortcuts.
Changing a filter preserves marks outside it. Confirm the full marked set,
including hidden marks. In the search field, Enter with no marks selects the
focused match and continues. With list focus, Enter requires a nonempty set.

A subset picked interactively or by an explicit selector makes the source
partial. A later add that tracks every installable skill clears that restriction.
Only an untargeted update of a fully tracked source can adopt new skills.

## Boundaries

Cancellation leaves the installation unchanged. A missing target or a path
without a valid skill must fail. An empty selection never means install all.
The size threshold applies only to installation, never to removal or update.

## Acceptance criteria

- With 20 skills, all start marked. With 21 or 429, none start marked.
- In a collection of 429, select two skills through different searches.
  Confirming installs exactly those two, even when only one is visible.
- Filter to zero matches with no marks. Neither Space nor Enter installs anything.
- After a subset install, add a new upstream skill. A full update skips it.
  After the entire repository is tracked, a subsequent new skill is adopted.

## Related documents

- [Terminal lists](terminal-lists.md)
- [Product requirements](../PRD.md)
