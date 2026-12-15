# Terminal lists

## Status

Implemented.

## Scope

Browse, search and select hundreds of skills in a bounded terminal window.
This specification owns the shared keys, terminal requirements and output
channels. Individual commands determine the effect of accepting a selection.

## Behavior

| Mode | Used by | Outcome |
| --- | --- | --- |
| Browse | Long interactive operation reports | Inspect results and close. |
| Manage | Interactive `list` | Show readiness, mark and remove inventory entries, and request dependency installation. |
| Select | Multi-skill add, untargeted remove, interactive update and export | Return the selected skill identities. |
| Review | Interactive `remove` confirmation | Confirm the complete deletion set or cancel. |

Automatic browsing requires terminal stdin, stdout and stderr. Explicit
interactive update and export require terminal stdin and stderr, allowing
stdout redirection. Both require a defined `TERM` other than `dumb`. Render
the picker on stderr. Plain and JSON inventory output bypass the browser.
Keep redirected reports complete and line-oriented. Show short reports inline
and long interactive reports in Browse after a summary.

### Navigation and search

| Key | Action |
| --- | --- |
| Arrows, `j` / `k`, PgUp / PgDn, Home / End | Move by row, page or endpoint. |
| `/` | Focus search. All whitespace-separated terms must match, ignoring case, across name, description, source, version, status or readiness. |
| Backspace, Ctrl-U, Alt-Space | Delete the last character, clear the query or insert a space. |
| Esc in search | Keep the query and return to navigation. |
| Space in Select or Manage | Toggle the focused eligible row, including while searching. |
| `a` / `n` in Select or Manage | Mark or clear all eligible matches, including offscreen rows. Preserve marks outside the filter. |
| Tab in Select or Manage | Switch between all matches and marked matches. Retain hidden marks and count them. |
| `x` / Delete in Manage | Remove the marked set, or the focused removable row when nothing is marked. |
| `i` in Manage | Request dependency installation for the focused skill when readiness is `missing` or `incompatible`. |
| `d` then Esc | Open scrollable details and return. |
| `q` / Esc in navigation, Ctrl-C during search | Close or cancel the current interaction. |

In search, printable letters such as `q`, `a` and `x` edit the query. Arrows
and paging still move the cursor. Enter in Manage search returns to navigation.
In Select search it accepts the marked set or chooses the focused match if
nothing is marked. In navigation Enter accepts a nonempty selection, closes
Browse or Manage, and cancels Review.

### Display

Order skill lists by source and name. Show the focused skill's metadata,
readiness, counts, current range and context-sensitive key hints. Distinguish no
matches from no marks. Recalculate the viewport on resize, keep the cursor
visible, account for Unicode display width and sanitize control characters.
Allow inspection of truncated text in details. Below 24 columns or 11 rows show a
resize hint and allow cancellation only.

## Boundaries

Browse never mutates skills. Closing a report cannot undo completed work.
Review search never changes the deletion set. Only `y` confirms it. Use `b`
to return to the preceding picker with choices intact when available. The
installation action is limited to Manage mode and follows
[skill dependencies](skill-dependencies.md) consent rules.
Restore the original screen, cursor, attributes and terminal mode on exit,
cancellation and errors.

## Acceptance criteria

- With 500–1,000 rows, navigate across pages, filter by several fields and
  review hidden marks. Bulk actions affect matching rows beyond the viewport.
- Check wide Unicode and control characters at 120×40, 80×24 and 40×12.
  Shrink below the minimum, resize back and cancel without leaking terminal state.
- Redirect interactive export to a file. Only selected install commands reach it.
- Filter a removal review to one match. Enter cancels. In a separate run,
  confirming with `y` removes the full reviewed set.

## Related documents

- [Installation selection](install-selection.md)
- [Inventory removal](inventory-removal.md)
- [Skill dependencies](skill-dependencies.md)
- [Product requirements](../PRD.md)
