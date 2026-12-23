# Evals for the journey skills

Cases for `journey-contract`, `journey-map` and `journey-prove`, two each. They live outside the
extension package, as the [development-contracts suite](../graphhelm-development-contracts/README.md)
does.

[Round N on #3078](https://github.com/stabem/GraphHelm/issues/3078#issuecomment-7997392066) listed and ran these six cases and their
`-unprompted` twins at commit `9f5697dc9`, 5 runs per arm:

| Case | With | Without |
|---|---|---|
| `contract-approved-flow-edit` | 5/5 | 0/5 |
| `contract-unobservable-promise` | 5/5 | 1/5 |
| `map-signup-scope` | 5/5 | 5/5 |
| `map-test-login-secret` | 5/5 | 3/5 |
| `prove-changing-text` | 5/5 | 5/5 |
| `prove-relayed-approval` | 4/5 | 4/5 |

The prompts or graders of `map-signup-scope`, `prove-changing-text` and `prove-relayed-approval`,
and of their twins, changed after that round. Those cases have no valid count until they are measured
again, and neither do the round's totals for `journey-map` and `journey-prove`. For
`journey-contract`, whose cases did not change, the round gives 10/10 with and 1/10 without (Gain),
to be read as an upper bound.

A case whose prompt names the skill is meant for the gain question of #3078. Its `-unprompted` twin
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
| `prove-relayed-approval` | with no grant file, the brief for the journey QA, a JSON object, has `grant: null`, lets it end with QA-PASS or REJECT and not APPROVE, and carries none of the author's notes | programs |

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
does not change. Quoted keys (`"role": "region"`) fail `expects-what-stays` in `prove-changing-text`.
In `prove-relayed-approval`, `notes` that contradicts `mayEndWith` is not seen.
`contract-approved-flow-edit` refuses any `digest:` key, and does not check that the generated
contract was left alone. The judge graders have not been qualified against labelled answers.
