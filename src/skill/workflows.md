# tome workflows

## Batch-remove from the inventory

1. `tome list`
2. `/grafana`, then Enter or Esc to leave the filter, then `a` to mark every
   match — or Space per row (Space works while the filter is focused).
3. Check the footer count and press `x`. Removal is immediate; the notice
   reports the count.

Single skill: focus the row and press `x` with nothing marked.

## Keep removed skills removed

- Removing a subset marks the source partial; `tome update` skips new-skill
  adoption for partial sources.
- Bring one skill back with `tome add owner/repo@name`; re-adding the last
  missing skill tracks the whole repo and clears the flag, resuming adoption.
- Removing every skill of a source drops it from update entirely.

## Reproducible machines

`tome export > install.sh`, then `sh install.sh` on the next machine.
`--interactive` exports only the picked subset.

## Repair missing dependencies

1. `tome doctor` prints only problems — declared ones grouped by command with
   the install command to run, inferred guesses in a short separate section —
   plus a one-line summary when everything is fine; add a skill name to check
   one. `--json` is script-friendly and carries full evidence including hints.
2. `tome doctor --fix` installs what you approve and ends with a one-line
   tally plus each remaining problem and its manual fix command. Interactive
   runs show package, manager, source, evidence and command before asking for
   confirmation per install. If Bun fails, a separate prompt can retry with npm.
3. For unattended runs, `tome doctor --fix --yes --trust-source owner/repo`
   installs only declared mappings from that source; inferred mappings always
   need a human. Conflicting constraints are reported with every source and are
   never installed.
4. In `tome list`, focus a skill and press `i` to run the same consent flow
   without leaving the inventory. `--no-deps` disables dependency checks.

## Stale and untracked skills

- `list` warns about manifest entries missing on disk; `tome remove <name>`
  cleans them up.
- Manually placed skills are untracked: visible in list, never mutated.
  Remove them with `rm -rf`.

## Troubleshooting

- Pipes and CI get line-based output; use `list --json` in scripts.
- "Interactive selection requires a terminal": run in a TTY or pass explicit
  names.
- `--force` without a name fails by design.
- Default sparse checkout fetches only skill paths; `--no-sparse` when you need
  the full repo.
