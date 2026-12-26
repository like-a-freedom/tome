# tome commands

## add

`tome add <source> [--path <dir>] [--force] [--no-sparse] [--no-deps]`

- `source`: `owner/repo`, `owner/repo@skill`, or `file:///path` to a local repo
  or SKILL.md.
- Multi-skill repos open a picker in a TTY; up to 20 skills start preselected.
  Choosing a subset marks the source partial.
- `--path` installs from a subdirectory; on a multi-skill repo it is a partial
  selection.
- `--force` overwrites an existing skill directory.
- Clones are sparse by default; `--no-sparse` fetches the full repo.
- Summarizes dependency readiness after installation; `--no-deps` skips checks.

## list

`tome list [--json | --plain] [--no-deps]`

- TTY: the Manage browser — mark with Space, remove with x, install missing
  dependencies for the focused skill with i when readiness is missing or
  incompatible.
- `--plain`: full table plus dependency readiness on stderr. `--json`: array of
  {name, version, source, tracked, description}.
- Rebuilds the manifest from disk when missing; reports stale entries without
  deleting them.
- `--no-deps` skips dependency analysis and checks.

## remove

`tome remove [name] [--force]`

- No name: TTY picker, then review — `y` confirms, `b` back, Enter cancels.
- `name`: a skill, `owner/repo`, or URL; resolves to every matching manifest key.
- `--force` skips confirmation and requires a name.
- Removing part of a source marks the remaining entries partial, so update
  cannot re-adopt the removed skills.

## update

`tome update [name] [--interactive] [--verbose] [--no-sparse] [--no-deps]`

- Refreshes tracked skills; one clone per git remote group.
- Adopts newly appeared repo skills only for fully tracked sources, and only
  when updating everything; a targeted update never adopts.
- `--interactive` picks exact skills; `--verbose` lists every result.
- Shows added, changed and removed dependency requirements and offers
  installation separately; `--no-deps` skips dependency changes.

## doctor

`tome doctor [name] [--fix] [--yes --trust-source owner/repo] [--json]`

- Diagnoses local command and runtime requirements for all installed skills or
  one named skill. Human output is problems-only: healthy skills collapse into
  one summary line, declared problems are grouped by command with the exact
  install command as the fix, and inferred problems (guessed from skill text)
  get a short separate section. `--json` emits the full diagnostics, including
  hints (truncated). Readiness values: ready, missing, incompatible, conflict,
  unknown, —.
- `--fix` installs what it can and reports one line per result plus a tally;
  anything not installed (declined, failed, no known mapping) is listed again
  afterwards with its manual fix command. Interactive runs show package,
  manager, source, evidence and exact command, then ask for confirmation per
  candidate. `--yes` with `--trust-source owner/repo` installs only declared
  mappings from that source without prompting; inferred mappings always require
  interactive confirmation and unattended runs never retry a failed manager.
- Exit `0` when clear, `2` for missing, incompatible or conflicting
  requirements, and `1` on execution errors.

## export

`tome export [--interactive]`

- Prints sorted `tome add` commands for tracked skills.
- `--interactive` exports only the picked subset; picker output stays on
  stderr, so redirected stdout contains only commands.

## skill

`tome skill [commands|tui|workflows]`

- Prints this embedded manual; an unknown topic fails and lists the topics.

## Global

- `--dir <path>` or `SKILLS_DIR` override the skills directory.
- Interactive features need TTY stdin and stderr and `TERM` other than `dumb`.
