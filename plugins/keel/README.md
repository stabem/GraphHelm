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

`hooks/hooks.json` declares one `PreToolUse` hook on `Bash`, `PowerShell`, `Agent`, the edit tools and merge tools. A call to the
`Agent` tool that starts a Keel agent (`keel-author`, `keel-reviewer`, `keel-scout`, `keel-journey-qa`,
bare or prefixed `keel:` or `graphhelm:`) is refused, from any caller, unless its brief has a
`Session:` line whose name is not a Keel role name; the role goes in parentheses after the name. Any
other agent type is never refused. For shell commands it refuses, for the
plugin's own agents only (`keel:keel-author`, `keel:keel-reviewer`, `keel:keel-scout`, and
`graphhelm:keel-author` and `graphhelm:keel-reviewer` from the graphhelm plugin), a shell command
that holds a heredoc, runs `sleep` or `Start-Sleep` (also behind `timeout <duration>`), or runs `git stash` with anything but `list` or
`show`. The refusal names the rule and the allowed form. The host tells the hook who is calling with
the `agent_type` field of its input, which is absent in a main session; a main session, any other
agent and the scout's neighbours are never refused. These rules spawn nothing, and a failure or a
timeout lets the command through and says so; the merge guard below has its own failure rule. Claude Code only; the Codex plugin runs no hook from
this directory. `keel-journey-qa` is not bound. The graphhelm plugin ships a byte-identical copy of
`keel_agent_lock.py` because a plugin cannot read a sibling plugin's files.

## Merge guard (hook)

A project asks for it with `"requiredMark": "<status name>"` in `.graphhelm/keel-guard.json`. There a
commit is merged only when that commit status is `success` on the exact head the command names. It holds
for every caller. It is a seat belt for sessions that follow the process, not a wall.

**Matched.** The command text, with continued lines joined and quotes, backslashes and backticks removed,
holds on one line the word `pr` and later the word `merge`; or `pulls/.../merge`; or `mergePullRequest`
or `enablePullRequestAutoMerge`; or `gh pr` followed by a word that starts with `$`, `@` or `%`. Quoted
text is not exempt: to write these words, put them in a file and pass its path. A merge tool whose name
ends in `merge_pull_request` or `auto_merge` is matched too (a `disable` tool is not).

**Accepted**, the one shape: `gh pr merge <number> --squash --match-head-commit <40 hex>`, then in any
order, each at most once, `-R owner/name` (or `--repo`), `--delete-branch`, `--subject <text>`,
`--body <text>`. It stands alone, or after one `cd <literal path> &&`. Windows PowerShell 5.1 has no
`&&`: run it alone, in the project's folder or with `-R`. A text in double quotes holds no `$`,
backtick or `\"`.

**Judged.** The folder is the session's, or that of the one leading `cd`. A repository is named by `-R`
or `--repo` after `gh` or `pr`, by `GH_REPO=`, or by `repos/<owner>/<name>/pulls/`. The mark is asked for
when the folder's checkout (`origin/main` or the working copy) or a named repository (its default branch)
asks for it. Then an accepted command passes only with the green mark, and every other matched command and
merge tool is refused. Refused too, in any project: a folder that does not exist, any other `cd`,
`pushd` or `Set-Location`, a repository named any other way (a URL, `.git`, a variable), a guard file
that cannot be read, and a GitHub answer that does not arrive. With the file proven absent, a matched
command passes untouched. A 404 proves it only when the repository itself answers.

**Not seen**: a merge whose words are not spelled out in the command text, as in
`python -c "run(['gh','pr','merge','5'])"`, the same with `node -e`, a script file, a gh or git alias, or
words built at run time (`gh $p $m 5`); a merge tool under any other name; and a host that runs no hook from this plugin. Stopping those
takes the forge's own branch protection.
