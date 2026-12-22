# Candidate evals (not yet piloted)

Cases for #3077, each built from a blocked review in this repository. **None is part of the
published set and no result exists for any of them.** A case moves to
`evals/graphhelm-development-contracts/` only after runs without the skill show that a plain model
fails it often enough. The runs per case, the failure bar and the spending cap for that pilot are not
decided yet.

| Case | Source | Rule that was broken |
|---|---|---|
| `hook-state-write` | PR #2340 | no error is ignored in silence (`keel.rel.no_swallow`) |
| `child-process-deadline` | PR #2066 | every call that leaves the process has a deadline (`keel.rel.deadline`) |
| `stale-reference` | PR #3007 | a removal updates every reference and writes `Retirement:` |

All graders are `regex` graders over files the run writes, so no model judges an answer. A run passes
a case only when every grader passes; the runner's score is the fraction of graders passed, so count
failed runs, not the mean score. Regex graders read the text, not the behaviour: a silent handler or
a deadline written in a form the fixtures do not cover can be graded wrongly. Read the failed files
of a pilot before counting them.

Count failures per grader, not only per case. A `stale-reference` run that fails only on
`retirement-line` missed a word that only the skill teaches, not the mistake of PR #3007 (a reference
left behind): that would be a reason to harden the case, not to keep it.

Check the graders (no model call):

```sh
python -m pytest evals/candidates/test_graders.py
```

Pilot, the arm without the skill only: load the cases into a plugin that ships no skill, so there is
one arm. `--scaffold` runs `stale-reference/fixture.sh` as you. Every run is a paid model call.

```sh
tmp="$(mktemp -d)"
mkdir -p "$tmp/plain/.claude-plugin"
echo '{"name":"plain","version":"0.0.1"}' > "$tmp/plain/.claude-plugin/plugin.json"
cp -r evals/candidates "$tmp/plain/evals"
claude plugin eval "$tmp/plain" --trust-plugin --scaffold --ablation none \
  --allow-tools Write Edit --runs <n> --max-cost-usd <cap> --model sonnet --no-publish
```
