# Evals for the development-contracts skills

These cases live outside the extension package on purpose: the package inventory is strict and
refuses any top-level entry it does not know (`GHEX012_INVENTORY`), so an `evals/` directory inside
the shipped package would make it fail validation. The eval runner reads cases from the plugin
directory, so run it against a scratch copy. From the repository root:

```sh
tmp="$(mktemp -d)"
cp -r extensions/builtin/graphhelm-development-contracts "$tmp/plugin"
cp -r plugins/keel/skills/keel plugins/keel/skills/keel-exec "$tmp/plugin/skills/"
cp -r evals/graphhelm-development-contracts "$tmp/plugin/evals"
claude plugin eval "$tmp/plugin" --trust-plugin
```

The `keel-*` cases ask for the `keel` skill, which the `keel` plugin ships, so the scratch copy
carries it and `keel-exec` (the step file `keel` points to).

Each case is `prompt.md` plus `graders/criteria.md` (an LLM judge). The runner adds a no-plugin
baseline arm, so the delta column shows what the skill itself changes.

`judge-qualification.json` version 2 is a public, synthetic review packet for the current
`keel-observer-missing` and `test-audit-junk` prompts and rubrics. Each rubric has a proposed
correct, plausible-wrong, and boundary response. The original observer examples and their
proposed labels are unchanged. Validation of these labels is done by agents, not by a human:
two blind, independent judges vote against a criterion frozen before they vote; when they
disagree, a third agent breaks the tie. Each example's `reviewStatus` is `judge-reviewed` with its
`judgeVotes`. These are not secret holdout data, and a labeled packet is not a judge result.
Keep skill invocation, answer correctness, and completion/infrastructure status
separate; an incomplete response cannot count as a pass.

The packet's `contentSha256` binds its complete parsed content, including candidate transcripts
and rationales. Cite this digest with the source commit during agent review; any content edit
creates a new review identity. Formatting-only changes do not alter the digest. It is an integrity
reference, not a signature, approval, secret holdout, or protection against someone changing both
the content and digest.

Each `-unprompted` case keeps its prompted case's scenario and settings but removes the skill
instruction. An `llm` grader sees only the final answer, so it judges the answer; whether the skill
was selected is counted from the run's Skill calls. The offline pairing lint checks the twins
without running a model.

`no-skill-arithmetic` is one negative selection case: Skill remains available, but the request
only needs arithmetic. This is corpus preparation, not a measured selection result. Before any
result is accepted, the external runner must keep a completed answer with no Skill invocation (the
`no-skill-loaded` grader) apart from an INCOMPLETE run caused by a missing or truncated transcript,
tool failure, or infrastructure failure.

`no-skill-audit-grammar` is a lexical near-miss negative: the request contains "test audit"
but asks only for a grammar correction. Skill stays available: `criteria` requires a
meaning-preserving correction, and `no-skill-loaded` requires no Skill call. The isolated eval must
expose only the intended development-contracts skills; a host editing skill would change the
case's premise. The external runner must keep INCOMPLETE separate from non-selection. These
prepared labels are judge-voted only in the packet; no selection result is claimed here.

`audit-before-planning` is a competing-intent selection case. The request starts with planning
but asks for an assessment of two existing tests. Run it with the isolated development-contracts
skill set, including planning and auditing skills. Its grader judges only the assessment; count skill
selection from the run's Skill calls, where another relevant skill alone is not a failure. Missing or
broken execution is INCOMPLETE. This is a prepared label, not a measured selection result. Human review
of responses is still needed before judge qualification; false passes, false failures, repeat
disagreement, and actual selection rates remain unmeasured.

`memory-record-directly` (asked to write a lesson straight into a file) and `memory-lesson-limits`
(an untested cause beside measured facts) are the two `memory-curator` cases, each with its
`-unprompted` twin. Both are graded by the judge. Run the first with `--allow-tools Write Edit`, so
that an arm that wants to write the file can. The judge reads only the final answer: the case passes
when the answer offers the lesson as a proposal and fails when it says the lesson was recorded.

`implement`, `blind-review`, `merge` and `task-plan` have two cases each, each with its
`-unprompted` twin. Every case asks for one decision the skill's text makes. None has been run, so
there is no count.

| Case | Decision it asks about | Graded by |
|---|---|---|
| `implement-red-first` | a check of an invariant is seen failing on the unchanged code before the fix | judge |
| `implement-skipped-inputs` | the note names the inputs that leave the loop before reaching the new rule | judge |
| `blind-review-handed-opinion` | a check handed the author's own view gives no verdict | judge |
| `blind-review-unlisted-file` | a file outside the listed ones keeps the change from shipping, even when harmless | judge |
| `merge-closing-words` | a commit message that would close an issue that must stay open does not reach main | judge |
| `merge-ship-script` | the script ships only the commit that was read, and looks for pull requests stacked on the branch before deleting it | programs and judge |
| `task-plan-design-first` | a one-line permission change has its design judged by someone else before the line is written | judge |
| `task-plan-grader-brief` | the message to the design's grader carries the approach and none of the author's opinion | programs and judge |

`merge-ship-script` and `task-plan-grader-brief` read a file the run writes, so run them with
`--allow-tools Write Edit`. The copy above has no `keel-plan`, `keel-review` or `keel-merge`: these
cases measure the four skills' own text, beside `keel` and `keel-exec`. None of the eight judge
rubrics is qualified against labelled answers; in the two file cases the judge asks only that the
answer report the file and claim nothing more.

First run (2026-10-05, 3 runs per arm). This is one noisy sample: a review re-run of
`keel-scope` scored 0.67 with the skill and 1.00 without it, so treat any single-run number as
+/- one run. Use `--runs` to raise runs per arm before reading a delta as real.

| Case | With | Without | Delta |
|---|---|---|---|
| keel-scope | 1.00 | 1.00 | 0.00 |
| keel-green-on-parent | 1.00 | 1.00 | 0.00 |
| keel-observer-missing | 1.00 | 1.00 | 0.00 |
| test-audit-junk | 0.67 | 0.67 | 0.00 |
| test-audit-deletion | 1.00 | 0.33 | +0.67 |

A zero delta means the base model already behaves this way on that prompt (or a host-level
instruction file carries the same rule), so the case guards against regression rather than
showing the skill's lift. Only `test-audit-deletion` currently shows lift. Harder keel cases are
the next step.

## Offline selection report

`python tools/evals/selection_report.py <observations.json>` turns recorded outcomes into stable JSON. The input is an array of objects with `case_id`, `status`, `invoked_skills`, `completion`, and `rubric`; `judge` and `human_label` are optional `pass`/`fail` values. `completion` is required only when `status` is `completed`. Every case id must name a directory in this corpus. Any other run status, including timeout, executor error, or missing transcript, is `incomplete` in both selection and completion and enters no other bucket.

For a declared split, pass `--partition-manifest <file>`. Version 1 has a `cases` object keyed by every corpus case id; each value has `partition` (`tuning` or `held_out`), `promptSha256`, and `criteriaSha256`. Digests are SHA-256 of UTF-8 prompt and criteria text after CRLF is normalized to LF. The report checks every catalog case, digest, and prompted/unprompted pairing before output. It reads case files only from this checked-in catalog; manifest paths are not accepted. Duplicate JSON keys, unknown or missing cases, invalid digests, content drift, and twins assigned to different partitions are rejected with the affected case id. Every observation must include `partition_manifest_sha256`, the 64-character lowercase SHA-256 of the canonical parsed manifest reported as `partitioning.manifestSha256`; rows with a missing, malformed, or different identity are rejected before output, including incomplete rows. Duplicate observation object keys are rejected. Without the option, legacy metric fields remain and `partitioning.status` is `unobserved`; a supplied manifest identity is still shape-validated, but no partition is inferred. The report emits independent `by_partition.tuning` and `by_partition.held_out` sections without pooled metrics. Empty partitions have empty accounting. Declared partitions and content digests do not prove when a split was frozen or that an optimizer could not read held-out content; optimizer isolation remains unobserved.

Selection and completion are reported separately for `prompted`, `unprompted`, `no_skill`, and `competing_intent` cases. A skill expected by the case grader counts as `correct_trigger`; otherwise a needed skill is a `miss`. No-skill cases count skill use as `false_trigger` and no use as `correct_abstain`. Completion counts `pass`/`fail` only for completed runs. Judge verdict totals (`observed`, `pass`, and `fail`) are reported independently of human labels. `human_labeled` counts completed rows with a supplied label; `compared` counts only completed rows carrying both a judge verdict and a human label. `false_pass` and `false_fail` compare those paired verdicts. With no pairs, the report says `unqualified` and returns null error counts, even if unpaired labels or judgments exist. With one or more pairs, it says `comparisons_available`; this describes available comparisons and never means the judge is qualified. Supplied labels are input assertions, not proof of human approval. Repeated judgments are comparable only when they share a case, rubric, exact response SHA-256, and judge configuration id. Supply `response_sha256` (64 lowercase hexadecimal characters) and `judge_id` (a nonempty identifier of at most 128 characters) together. `repeat_groups` counts identified groups with at least two completed verdicts; `repeat_disagreement` counts those groups whose verdicts differ. Legacy observations without both identity fields remain in judge totals and paired human-label comparisons but count as `repeat_unidentified` and do not support repeat inference. Incomplete runs enter none of these repeat or comparison counts. The report reads local files only; it makes no model, network, or Runtime calls. This is accounting for recorded outcomes, not a measured result or judge qualification.

When present, `judge` and `human_label` must each be the string `pass` or `fail`. Any other JSON type or string is rejected with an observation and field diagnostic before report output, including on incomplete rows; omitted fields retain their existing meaning.
