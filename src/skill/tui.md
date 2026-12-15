# tome terminal browser

## Modes

- **Browse** — read-only reports (update and removal results).
- **Manage** — the `list` inventory: show readiness, mark and remove in place,
  and install dependencies for the focused skill.
- **Select** — install, remove, update `--interactive`, and export pickers.
- **Review** — deletion confirmation for `tome remove`.

## Keys

| Key | Action |
| --- | --- |
| Arrows / j / k, PgUp / PgDn, Home / End | Move through rows or details |
| / | Focus the filter; every word must match name, description, source, version, status or readiness |
| Esc in filter | Back to the list, keeping the query |
| Ctrl-U / Alt-Space in filter | Clear the query / type a space |
| Space | Toggle the focused mark (Select, Manage); works while the filter is focused |
| a / n | Mark / clear every match, including rows outside the viewport (list focused, not the filter) |
| Tab | Show only marked rows; hidden marks are kept and counted |
| x / Delete (Manage) | Remove marked rows now; the focused row when nothing is marked (list focused, not the filter) |
| i (Manage) | Offer dependency installation for the focused skill when readiness is missing or incompatible |
| d, then Esc | Full scrollable details, then back |
| Enter | Picker: continue. Manage/Browse: close. Manage filter: leave the filter |
| q / Esc / Ctrl-C | Close or cancel; Ctrl-C also works while searching |
| y / b (Review) | Confirm removal / back to selection |

## Manage specifics

- Checkboxes and `N marked` appear once something is marked.
- Footer shows `x: remove N marked | n: clear`, or `Removed N skill(s)` after a
  removal; the notice clears on the next keypress.
- Untracked rows refuse marks with a notice — tome removes only what it owns.
- After a removal the list reloads in place, keeping the filter and the cursor;
  the marked-only view closes because every mark was deleted.
- Wide rows and details show dependency readiness. `i` prompts with the package,
  manager, source, evidence and exact command; ready, conflict, unknown or
  unannotated (`--no-deps`) rows show a notice instead of installing.

## Review specifics

- Lists the entire deletion set; searching never narrows it. Only `y` removes.

## Limits

- Below 24 columns or 11 rows the browser shows a resize hint and accepts only
  cancellation.
