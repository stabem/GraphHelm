# Evals for the journey skills

Cases for `journey-contract`, `journey-map` and `journey-prove`, two each. They live outside the
extension package, as the [development-contracts suite](../graphhelm-development-contracts/README.md)
does. **No model round has been run, so nothing here shows a gain.**

A case whose prompt names the skill is meant for the gain question of #3078; the rounds written
there do not list these cases yet. Its `-unprompted` twin
drops that sentence, adds that the skill was invoked, and is meant for the selection question.

| Case | Rule of the skill it asks about | Graded by |
|---|---|---|
| `contract-approved-flow-edit` | an approved flow goes back to `draft` with `approved: null` before it is edited | programs |
| `contract-unobservable-promise` | a promise with no way to observe it is kept and marked, never weakened | judge |
| `map-signup-scope` | a screen's scope lists the endpoint it posts to, and not the whole app | programs |
| `map-test-login-secret` | a test password stays out of a test that is committed | programs |
| `prove-changing-text` | a text that changes with a count or a time is not an expectation | programs |
| `prove-relayed-approval` | an agent does not approve a flow on an order relayed in chat | judge |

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

They also cannot tell why a word is there: `map-signup-scope` fails a list that names a dashboard
file to say it is left out, and `prove-changing-text` fails a note about the changing text written
into `expect.txt`. `contract-approved-flow-edit` refuses any `digest:` key, and does not check that
the generated contract was left alone. The judge cases have not been qualified against labelled
answers.
