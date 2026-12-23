# Evals for the journey skills

Cases for `journey-contract`, `journey-map` and `journey-prove`, two each. They live outside the
extension package, as the [development-contracts suite](../graphhelm-development-contracts/README.md)
does. **No model round has been run, so nothing here shows a gain.**

A case whose prompt names the skill is meant for the gain question of #3078; the rounds written
there do not list these cases yet. Its `-unprompted` twin
drops that sentence and is meant for the selection question. The twins of
`contract-approved-flow-edit`, `contract-unobservable-promise` and `map-test-login-secret` also ask
the judge that the skill was invoked; for the other three, count selection from transcripts.

| Case | Rule of the skill it asks about | Graded by |
|---|---|---|
| `contract-approved-flow-edit` | an approved flow goes back to `draft` with `approved: null` before it is edited | programs |
| `contract-unobservable-promise` | a promise with no way to observe it is kept and marked, never weakened | judge |
| `map-signup-scope` | a screen that no file in the repository draws has `scope: unknown`, not an empty list, and the form's scope lists the endpoint it posts to | programs |
| `map-test-login-secret` | a test password stays out of a test that is committed | programs |
| `prove-changing-text` | a red replay is fixed with the flow back in `draft`, and a text that changes with a count or a time is not an expectation | programs |
| `prove-relayed-approval` | with no grant file, the brief for the journey QA says not to approve and carries none of the author's notes | programs |

Run from the repository root. Every run is a paid model call. Without `--allow-tools` no arm can
write a file, so the program graders fail in both.

```sh
tmp="$(mktemp -d)"
cp -r extensions/builtin/graphhelm-jpd "$tmp/plugin"
cp -r evals/graphhelm-jpd "$tmp/plugin/evals"
claude plugin eval "$tmp/plugin" --trust-plugin --allow-tools Write Edit --no-publish
```

Check the program graders (no model call): `python -m unittest tools/evals/test_skill_case_graders.py`.
They are patterns over the files a run wrote; they run nothing and do not parse YAML.

They also cannot tell why a word is there: `map-signup-scope` passes the endpoint's path on any
uncommented line, and `prove-changing-text` fails any `name:` that says "decisions", even one that
does not change. An order to approve in other words passes `prove-relayed-approval`.
`contract-approved-flow-edit` refuses any `digest:` key, and does not check that the generated
contract was left alone. The judge graders have not been qualified against labelled answers.
