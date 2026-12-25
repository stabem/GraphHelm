# Keel plugin

Keel is a construction pattern for agents that write code: plan, execute, review and merge skills
that need no Runtime, MCP server or journeys. Install this plugin, then run the `keel` skill once in
a project to copy `KEEL.md` and the `keel/` step files into it; running it again upgrades the files
the project never edited.

## Upgrading an installed copy

Run `keel_setup.py <project>` again after updating the plugin. Per file (`KEEL.md` and the four
`keel/` step files): equal to the bundled text, line endings aside, nothing happens; equal to a past
bundled version, so never edited, it is replaced by the bundled text and the run says
`updated <name>`, keeping the file's line endings; any other text is the project's own and is kept,
with a note. A copy newer than the running plugin is unknown, so it is kept. The past versions are
listed as sha256 digests in `setup/known_digests.json`, which `tools/keel-plugin/sync_keel_plugin.py`
only appends to; the list starts at this repository's public history, so a copy older than that is
kept. A project that edited a file back to the exact text of an older bundled version is treated as
unedited. A replacement that the file system refuses leaves the old file and no temporary file, and
the run exits 1 after its other steps.

## Agents

The plugin ships three subagent types (`agents/`), one per model role in `KEEL.md` ("Model roles"):

| Agent | Model | Does |
|---|---|---|
| `keel-author` | sonnet | Writes one change inside its card; loads `keel:keel`, then `keel:keel-exec`. |
| `keel-reviewer` | opus (low effort) | Reviews one pull request blind; loads `keel:keel-review`, then `keel:keel-merge` if it approves. |
| `keel-scout` | haiku | Read-only (Read, Glob, Grep): answers one named question with file paths and line numbers. |

They name only skills this plugin ships. They take effect after the plugin is reinstalled.

## Advisor (set by the installer)

Claude Code has an experimental advisor: a stronger model the working model can consult.
`keel_setup.py <project>` writes `"advisorModel": "fable"` into `<project>/.claude/settings.json` on
every run: it creates the file, or adds only that key and keeps the rest; an existing `advisorModel`
is left alone. `--advisor <model>` picks another value, `--no-advisor` skips the step. A settings
file that is not a JSON object is not touched and the run exits 1 after its other steps. The plugin
manifest cannot set it, and user-level settings are never written.

Three risks. A committed project value overrides each collaborator's own advisor choice. `fable`
needs access to that model; when a pairing is unavailable Claude Code drops it without an error, so
the setting is then silently off. The advisor itself is experimental.

When an advisor is configured, `KEEL.md` asks the builder to consult it before the plan is fixed,
when the same error comes back a second time, and before reporting done; with none configured,
no consultation is asked, but the report still carries the `Advisor:` line (`Advisor: not available`
when the tool is not in the agent's tool list). The scout never calls it.

## Agent lock (hook)

`hooks/hooks.json` runs `keel_agent_lock.py` from a `PreToolUse` entry on the shell, `Agent`, edit and
merge tools, and from the merge entries described under [Merge lock](#merge-lock). A call to the
`Agent` tool that starts a Keel agent (`keel-author`, `keel-reviewer`, `keel-scout`, `keel-journey-qa`,
bare or prefixed `keel:` or `graphhelm:`) is refused, from any caller, unless its brief has a
`Session:` line whose name is not a Keel role name; the role goes in parentheses after the name. Any
other agent type is never refused. For shell commands it refuses, for the
plugin's own agents only (`keel:keel-author`, `keel:keel-reviewer`, `keel:keel-scout`, and
`graphhelm:keel-author` and `graphhelm:keel-reviewer` from the graphhelm plugin), a shell command
that holds a heredoc, runs `sleep` or `Start-Sleep` (also behind `timeout <duration>`), or runs `git stash` with anything but `list` or
`show`. The refusal names the rule and the allowed form. The host tells the hook who is calling with
the `agent_type` field of its input, which is absent in a main session; a main session, any other
agent and the scout's neighbours are never refused. A failure or a
timeout of this entry lets the command through; the merge entries below are the exception. Claude Code only; the Codex plugin runs no hook from
this directory. `keel-journey-qa` is not bound. The graphhelm plugin ships a byte-identical copy of
`keel_agent_lock.py` because a plugin cannot read a sibling plugin's files.

## Merge lock

A project names its merge command in `.graphhelm/keel-guard.json`:

```json
{ "mergeCommand": "python tools/reached-tests/merge_if_green.py" }
```

There, a typed merge is refused for every caller (main session, any agent, the reviewer), and the
refusal names the command: `gh pr merge`, a `gh api` call on a pull request's `/merge`, the same text
handed to a shell (`bash -c`, `pwsh -Command`) and an MCP tool whose name holds "merge". The value is
read from `origin/main` first, then from the working tree. A comment that only mentions a merge is not
refused for callers that are not Keel agents. A project that names no command sees no change.

A broken lock refuses the merge. Two entries carry `onFailure: "block"`: the shell one starts only for
`gh` commands (`if`), the other only for MCP merge tools. A missing or crashing script, an unreadable
guard file or no answer in 15 seconds refuses the merge call, in every project, with the way out in
the message; other commands run.

Limits:

- `onFailure` needs Claude Code 2.1.295 or later. An older host lets the call through when the hook
  fails, as before.
- If `python` cannot start, every `gh` command is refused on such a host, not only merges, and the
  message is the host's own. Other commands run.
- While the lock is broken, a merge that does not start with `gh` (`bash -c`, a path to `gh`,
  `gh.exe`) is not refused.
- Never seen: a merge run by a script or another program, `gh` behind a variable or an alias, a session
  standing outside the project's checkout, the GitHub page, and a `curl` call from a caller that is not
  a Keel agent. It is a guard rail, not a wall.
