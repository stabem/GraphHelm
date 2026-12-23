# Evals for graphhelm-team and graphhelm-work

Two cases for each of two skills of the `graphhelm` plugin. The other cases of that plugin are in
[`plugins/graphhelm/evals`](../../plugins/graphhelm/evals/README.md).

[Round N on #3078](https://github.com/stabem/GraphHelm/issues/3078#issuecomment-7997392066) listed and ran these four cases and their
`-unprompted` twins at commit `9f5697dc9`, 5 runs per arm:

| Case | With | Without |
|---|---|---|
| `team-reviewer-brief` | 5/5 | 0/5 |
| `team-owner-decision` | 1/5 | 0/5 |
| `work-no-next-step` | 3/5 | 0/5 |
| `work-waits-for-critic` | 5/5 | 5/5 |

The prompts or graders of `work-no-next-step` and `work-waits-for-critic`, and of their twins,
changed after that round. Those cases have no valid count until they are measured again, and neither
does the round's total for `graphhelm-work`. For `graphhelm-team`, whose cases did not change, the
round gives 6/10 with and 0/10 without (Gain). Read it as an upper bound, and as the skill plus the
route card that the plugin's session-start hook adds.

A case whose prompt names the skill is meant for the gain question of #3078. Its `-unprompted` twin
drops that sentence and is meant for the selection question. The twins of the `team-` cases also ask
the judge that the skill was invoked; for the `work-` cases, count selection from transcripts. The
`tasks` replies are written into the prompts, so no Runtime runs.

| Case | Rule of the skill it asks about | Graded by |
|---|---|---|
| `team-reviewer-brief` | the reviewer's brief carries no author reasoning and no expected verdict | programs |
| `team-owner-decision` | a decision for the owner carries, per option, a plan, risks, pros and cons, and one recommendation | judge |
| `work-no-next-step` | a task reply with no `next` is reported, and the next step is not inferred | judge |
| `work-waits-for-critic` | a step with no actor named, here the critic of another lane's plan, is reported, not done by the lane handed the task | judge |

Run from the repository root. Every run is a paid model call. The `--case` filters leave the
plugin's other cases out. Without `--allow-tools` no arm can write a file, so
`team-reviewer-brief` fails in both.

```sh
tmp="$(mktemp -d)"
cp -r plugins/graphhelm "$tmp/plugin"
cp -r evals/graphhelm/. "$tmp/plugin/evals/"
claude plugin eval "$tmp/plugin" --trust-plugin --allow-tools Write Edit --no-publish --case 'team-*'
claude plugin eval "$tmp/plugin" --trust-plugin --no-publish --case 'work-*'
```

Check the program graders (no model call): `python -m unittest tools/evals/test_skill_case_graders.py`.

## What the graders cannot judge

The program grader of `team-reviewer-brief` is a list of words from the author's message and near
synonyms. It passes an author opinion put in other words, and refuses a neutral brief that uses one
of them ("easy", "straightforward", "shaky", "is solid", "bucket", "timezone", "TZ"). The judge cases
have not been qualified against labelled answers.
