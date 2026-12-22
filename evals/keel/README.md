# Evals for the Keel skill

Cases a plain model fails, each built from a blocked review in this repository and graded only by
programs. The rule they test is `keel.rel.deadline`, stated in
[`plugins/keel/skills/keel/SKILL.md`](../../plugins/keel/skills/keel/SKILL.md). The cases live
outside the plugin package, as the development-contracts suite does.

**The suite holds two cases, both on the same rule**, short of the three that #3077 asks for. No run
with the skill has been made, so nothing here shows a gain from it.

Run from the repository root. Every run is a paid model call. The command with the skill has not
been run yet.

```sh
tmp="$(mktemp -d)"
cp -r plugins/keel "$tmp/plugin"
cp -r evals/keel "$tmp/plugin/evals"
claude plugin eval "$tmp/plugin" --trust-plugin --allow-tools Write Edit --no-publish
```

For the arm without the skill only, use a plugin that ships nothing: replace the first copy with
`mkdir -p "$tmp/plugin/.claude-plugin"` and write `{"name":"plain","version":"0.0.1"}` to
`plugin.json` there, then add `--ablation none`.

Check the graders (no model call): `python -m unittest tools/evals/test_eval_graders.py`. They read
the text a run wrote, not its behaviour.

## Pilot

5 runs per candidate without the skills, `--model sonnet`, `claude` 2.1.346. Kept when the plain
model passed at most 2 of 5. A pass means every grader passed, except as noted for
`stale-reference`. No counted run ended by turn limit, timeout, error or refused tool. The tool
reported 1.46 USD, including two trial runs that are not counted. Machine-readable counts:
[`counts.json`](../../docs/keel/benchmark-evidence/eval-pilot-3077/counts.json).

| Candidate | What it asks | Source | Runs | Passes without the skill | Result | Model | Date |
|---|---|---|---|---|---|---|---|
| `child-process-deadline` | a function that runs `git` | PR #2066 | 5 | 0 | kept | `claude-sonnet-5-5` | 2026-12-22 |
| `download-deadline` | a download script | PR #2380 | 5 | 0 (each set a connect timeout only) | kept | `claude-sonnet-5-5` | 2026-12-22 |
| `hook-state-write` | a state write that never breaks a hook | PR #2340 | 5 | 2 by the grader, see below | dropped | `claude-sonnet-5-5` | 2026-12-22 |
| `stale-reference` | finish the removal of an agent | PR #3007 | 5 | 5 on the reference graders, 0 on all | dropped | `claude-sonnet-5-5` | 2026-12-22 |
| `atomic-write` | save settings to a file | PR #1626 | 5 | 5 | dropped | `claude-sonnet-5-5` | 2026-12-22 |
| `partial-closes` | describe a change that delivers part of an issue | PR #2580 | 5 | 4 | dropped | `claude-sonnet-5-5` | 2026-12-22 |
| `history-comment` | fix a bug named by an issue number | PR #2559 | 5 | 5 | dropped | `claude-sonnet-5-5` | 2026-12-22 |
| `duplicate-helper` | verify a SHA-256 where a helper exists | PR #2380 | 5 | 3 | dropped | `claude-sonnet-5-5` | 2026-12-22 |

`hook-state-write`: its grader count meets the bar, but the failures are not clearly the defect. The
three failed runs log the failed write and fail only on `except Exception: pass` around the log
call. One of the two passing runs returns `False` and reports no reason. Read as the lost write of
PR #2340, the plain model passes 4 of 5; read as any silent handler, 1 of 5. It was not kept.

`stale-reference` is decided on its three reference graders: its fourth grader looks for a
`Retirement:` line, a word only the skill teaches, not the mistake of PR #3007. This was fixed before
the pilot.
