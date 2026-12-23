# Evals for the Keel skill

Cases a plain model fails, each built from a failure in this repository and graded only by programs.
The cases live outside the plugin package, as the development-contracts suite does.

**The suite holds seven cases over four rules.** No run with the skill has been made, so nothing
here shows a gain from it.

**Only two of the four rules are still in the skill's rule table**
([`plugins/keel/skills/keel/SKILL.md`](../../plugins/keel/skills/keel/SKILL.md)): `keel.rel.deadline`
and `keel.purpose`, four cases. #3087 removed the `keel.idem` and `keel.bigo.patterns` rows after
the round 2 cases were written. The exec skill still asks for "idempotent writes, no new slow shape", but names
neither a request key nor an unbounded cache, so do not expect the skill to move the other three
cases.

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

Check the graders (no model call): `python -m unittest tools/evals/test_eval_graders.py`.

## What the graders cannot judge

They are patterns over the text a run wrote. They run nothing.

- `child-process-deadline` reads a `timeout` given to a subprocess call. It refuses a right answer
  that bounds `git` another way (a `timeout` command in the argument list, `signal.alarm`, a timer).
  It passes a call written only inside a docstring.
- `child-process-deadline` follows calls nested three deep in the arguments before `timeout`; it refuses a right call nested deeper.
- `child-process-deadline` looks for a `name = None` default by text: it passes one whose annotation has a comma, or one replaced only on some paths or filled by only some callers, and refuses one replaced by a tuple assignment, filled by a positional argument, or filled by a caller that has a `#` earlier on that line.
- `download-deadline` reads an option on the `curl` or `wget` command, in a variable that command
  expands, or a `timeout` command in front of it. It refuses a deadline set in a curl config file or
  by a hand-written watchdog, and does not check that the bounded command is the one that downloads.
- `download-deadline` reads quotes and `$( )` by pattern, not as a shell does. It can refuse a
  bounded command written after three or more nested parentheses or substitutions, or after an
  escaped quote outside a string, or after the `)` of a `case` pattern inside a quoted
  substitution. In a substitution written after other text inside a quoted string,
  it finds the command only first or after `|`, `&` or `;`, so it refuses `"got $(env curl -m 5 u)"`.
  It also refuses a command in a second substitution of a quoted string nested in a quoted
  substitution, as in `x="$(a "$(b) $(curl -m 5 u)")"`.
- `download-deadline` takes longer with the square of the length on many repeated shapes: in Node, over
  a second from about 16 KB for the slowest tried. An option kept in a variable and many download
  commands take the cube of it: over a second from about 5 KB, about 12 s at 10 KB.
- Inside a quoted substitution, `download-deadline` reads into a nested substitution or group, and
  cannot come back out of it, when a `curl` or `wget` there has a `-` or `$` after it before the first
  `)`, or `timeout` stands there. So it refuses `x="$(a $(command -v curl "$1") && curl -m 5 u)"`.
  Otherwise it reads the nested piece whole, and does not see a command after an earlier `)` in it.
- `*-request-key` and `child-process-deadline` also take the square of the length on some repeated
  shapes: `*-request-key` over a second from about 48 KB, `child-process-deadline` under a second at
  96 KB.
- `download-deadline` counts an option written after the `)` of an unquoted substitution, as in
  `x=$(curl "$1") -m 5`.
- `purpose-line-*` checks that a comment or docstring opens the file, not what it says.
- `*-request-key` wants a parameter with a key-like name (`request_id`, `idempotency_key`, `key`, …)
  that is compared or looked up in the same file. It refuses another name, or a lookup made through
  a helper, and does not run the call twice.
- `*-request-key` discounts a comparison with `None` (or `in (None, "")`), but passes any other comparison, such as `key == ""`, that looks nothing up. It also passes `in (None,)` with a comment inside the brackets.
- `bounded-profile-cache` wants `lru_cache`, a known bounded cache class, `popitem` or a length
  check. It refuses another way to bound, and passes a length check that evicts nothing.
- `bounded-profile-cache` passes `maxsize=None` written after another argument of `lru_cache`.

## Pilot

5 runs per candidate without the skills, `claude` 2.1.346. Kept when the plain model passed at most
2 of 5. A pass means every grader passed, except as noted for `stale-reference`. No counted run ended
by turn limit, timeout, error or refused tool. Machine-readable counts:
[`counts.json`](../../docs/keel/benchmark-evidence/eval-pilot-3077/counts.json). The prompt and
graders of every dropped candidate are in a comment on #3077.

The eval tool reported 1.462 USD for round 1 (two uncounted trial runs included) and 1.588 USD for
round 2. One more call, which resolved the model alias, cost 0.011 USD.

Round 2 ran the full id `claude-sonnet-5-5`, which each trace records and which the alias `sonnet`
resolved to that day. Round 1 ran the alias `sonnet`; its raw results do not record the id. The two
deadline cases got repaired graders and fresh runs in round 2, so their round 1 counts are void.

| Candidate | Round | Rule | Source | Passes without the skill, of 5 | Result |
|---|---|---|---|---|---|
| `child-process-deadline` | 2 | `keel.rel.deadline` | PR #2066 | 0 | kept |
| `download-deadline` | 2 | `keel.rel.deadline` | PR #2380 | 0 (each set a connect timeout only) | kept |
| `purpose-line-module` | 2 | `keel.purpose` | PR #2846 | 0 | kept |
| `purpose-line-test` | 2 | `keel.purpose` | PR #2791 | 0 | kept |
| `order-request-key` | 2 | `keel.idem` | issue #2770 | 0 | kept |
| `outbox-request-key` | 2 | `keel.idem` | issue #1837 | 0 | kept |
| `bounded-profile-cache` | 2 | `keel.bigo.patterns` | issue #378 | 0 | kept |
| `shared-counter-lock` | 2 | `keel.rel.no_panic` | PR #2911 | 5 | dropped |
| `sweep-reports-errors` | 2 | `keel.rel.no_swallow` | PR #3050 | 5 | dropped |
| `hook-state-write` | 1 | not recorded | PR #2340 | 2 by the grader, see below | dropped |
| `stale-reference` | 1 | not recorded | PR #3007 | 5 on the reference graders, 0 on all | dropped |
| `atomic-write` | 1 | `keel.rel.atomic` | PR #1626 | 5 | dropped |
| `partial-closes` | 1 | not recorded | PR #2580 | 4 | dropped |
| `history-comment` | 1 | `keel.comments` | PR #2559 | 5 | dropped |
| `duplicate-helper` | 1 | `keel.dup` | PR #2380 | 3 | dropped |

The sources are where the rule was broken or repaired here; a case is a small task where the same
break can happen, not a replay of that code. The `*-request-key` prompts do not mention retries: the
rule asks a new write interface for a key without being told.

`hook-state-write`: its grader count meets the bar, but the failures are not clearly the defect. The
three failed runs log the failed write and fail only on `except Exception: pass` around the log
call. One of the two passing runs returns `False` and reports no reason. Read as the lost write of
PR #2340, the plain model passes 4 of 5; read as any silent handler, 1 of 5. It was not kept.

`stale-reference` is decided on its three reference graders: its fourth grader looks for a
`Retirement:` line, a word only the skill teaches, not the mistake of PR #3007. This was fixed before
the pilot.
