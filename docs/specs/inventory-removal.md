# Inventory removal

## Status

Implemented.

## Scope

Remove one or more tracked skills directly from the interactive inventory.
This specification owns Manage mode and its behavior after a removal.

## Behavior

1. Open `tome list` with no marks. Space toggles a mark. Show checkboxes and
   the marked count once a mark exists. The footer indicates the removal scope.
2. With list focus, `x` or Delete immediately removes all marked skills,
   including hidden marks. Without marks it removes the focused tracked skill.
   There is no confirmation screen or soft delete. The same inventory displays
   dependency readiness and offers `i` for dependency installation when
   [dependency checks](skill-dependencies.md) are enabled.
3. Validate all targets before changing disk or manifest. Removing a subset
   marks remaining entries from the same source partial, preventing automatic
   reinstallation on update.
4. Reload the inventory with the query intact. Keep the focused name if it
   survives, otherwise focus the nearest surviving row. Close marked-only view
   and show `Removed N skill(s)` until the next keypress. Exit with a plain
   message if the inventory is empty.

## Boundaries

Tracked entries missing on disk remain removable. Untracked rows are read-only.
Bulk marking skips them and individual attempts display a notice. While editing
the filter, `x` types a character and Enter leaves the filter. Reports, plain
output and JSON never offer deletion. The separate `remove` command retains
its review and confirmation rules.

## Acceptance criteria

- Mark across filters and press Delete. The marked set alone disappears from
  both disk and the manifest. The query survives and marked-only view closes.
- With no marks, press `x` on a tracked row and verify focus after reload.
  Repeat on an untracked row and verify its directory survives.
- Remove a stale entry and verify that the manifest no longer lists it.
- Remove one of two skills from a repository. A subsequent update leaves
  the removed skill absent. A full add can restore complete tracking.

## Related documents

- [Terminal lists](terminal-lists.md)
- [Installation selection](install-selection.md)
- [Skill dependencies](skill-dependencies.md)
- [File transactions](../ARCHITECTURE.md#remove)
