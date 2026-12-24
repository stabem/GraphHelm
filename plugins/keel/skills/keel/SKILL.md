---
name: keel
description: "Use before any code work in a project that follows Keel: the values every step applies (read cost, end-to-end proof, cheap-to-change code) and which step file to load next."
---

How to use this skill:

- First run: if the project has no `KEEL.md` at its root, install Keel into it with
  `python <this plugin>/setup/keel_setup.py <project root>` (the plugin folder is two levels above
  this skill's folder). It copies `KEEL.md` and the `keel/` step files into the project, offline. Run
  again later, it replaces a Keel file the project never edited (one equal to a past bundled version)
  with the bundled copy and says `updated <name>`; a file the project changed, or one newer than this
  plugin knows, is kept. It adds a marked pointer line to `CLAUDE.md` and `AGENTS.md`. It also sets
  `advisorModel` in the project's `.claude/settings.json` and keeps any value already there; pass
  `--no-advisor` to skip that write, or `--advisor <model>` to choose the model.
- Read the project's own `KEEL.md` at its root when one exists, and the `keel/` step files it names.
  Before that step has run, read https://github.com/stabem/GraphHelm/blob/main/KEEL.md and the step
  files under https://github.com/stabem/GraphHelm/blob/main/keel/. The text below is the bundled copy.
- In the text below, `keel/KEEL_PLAN.md`, `keel/KEEL_EXEC.md`, `keel/KEEL_REVIEW.md` and
  `keel/KEEL_MERGE.md` are this plugin's `keel-plan`, `keel-exec`, `keel-review` and `keel-merge`
  skills, and `KEEL.md` is its `keel` skill. `docs/keel/KEEL_SPEC.md` exists only in the GraphHelm
  repository.
- If the `graphhelm` CLI is on PATH, run `graphhelm keel check --diff <base>..<head> --card <card>`
  for the rules marked as measured. If it is not, the reviewer checks those rules by reading and says
  so in the review.
- Nothing here needs a GraphHelm Runtime, MCP server, task records or journeys. Where the text names
  them, they apply only inside GraphHelm: elsewhere, prove the promise with the project's own test
  runner.

<!-- keel source: KEEL.md (generated; edit the source, then run tools/keel-plugin/sync_keel_plugin.py) -->

# KEEL

Keel is how code is built here: every agent that plans, writes, reviews or
merges code follows it, and every rule the machine can measure without doubt blocks the merge.

Load this file, then the file for your step:

| Step | File | Who loads it |
|---|---|---|
| Plan | [`keel/KEEL_PLAN.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_PLAN.md) | the planner, before any code |
| Execute | [`keel/KEEL_EXEC.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_EXEC.md) | the implementer, while writing and proving |
| Review | [`keel/KEEL_REVIEW.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_REVIEW.md) | the single blind reviewer |
| Merge | [`keel/KEEL_MERGE.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_MERGE.md) | the approving reviewer, at the merge |

An orchestrator passes a step's subagent this file and the step's file, none of its own
reasoning. Why the rules exist:
[`docs/keel/KEEL_SPEC.md`](https://github.com/stabem/GraphHelm/blob/main/docs/keel/KEEL_SPEC.md); no rule is written in two places.

## What Keel optimises

1. **Read cost.** One card and the files it names answer a task; a file too big to read whole or
   a change spread over many small files wastes it.
2. **Correct behaviour for the user.** Done means an observer proved the promise a user can see
   and left a receipt anyone can replay.
3. **Cheap to change.** No duplicate, dead code, hidden coupling or needless slowness.

## The values

Status `blocks`: the mechanism refuses the change. `warns`:
it reports and refuses nothing. `review`: the blind reviewer judges it. A test holds this table to
the rule ids `graphhelm keel check` (below: `keel check`) can emit. What each check reads:
[`KEEL_CHECK.md`](https://github.com/stabem/GraphHelm/blob/main/docs/keel/KEEL_CHECK.md).

| Id | Value | Rule | Mechanism | Status |
|---|---|---|---|---|
| `keel.deep` | Deep modules | Small interface, work inside. Do not split a body into many tiny functions or layers. | review | review |
| `keel.purpose` | Read cost | A new Rust or Python source file outside tests starts with one line saying what it is for. Refused: a first line that is no comment (or Python string); the reviewer judges the text. | `keel check` (new files) | blocks |
| `keel.comments` | Read cost | No commented-out code: git holds history. Refused: an added non-doc `//` or `#` line outside tests in a form `KEEL_CHECK.md` lists; the reviewer reads the rest. | `keel check` (added lines) | blocks |
| `keel.slice` | Cohesion | A feature's code, types and tests share a folder named after it. | review | review |
| `keel.dead` | No dead code | A private Rust function or type that nothing reaches is deleted. | `cargo clippy -- -D warnings` (`dead_code`), in the reached test plan | blocks |
| `keel.deps` | Dependency direction | Dependencies point inward: a line added to a `core/**/Cargo.toml` never names the CLI crate (`graphhelm-cli`, `graphhelm`) or an `apps/` path. | `keel check` (`core` manifests) | blocks |
| `keel.names` | Searchable names | A name says what the thing does. No `Manager`, `Util`, `Helper`, `Service`, `Common` or `Misc`. | `keel check` (added lines) | blocks |
| `keel.names.no_bare_flag` | Searchable names | No bare `true`, `false` or `None` argument whose meaning lives in the callee: use an enum, a named argument or two named functions. | `keel check` (added lines) | blocks |
| `keel.types.boundary` | Explicit types | An added TypeScript or JavaScript line outside tests that starts with `export` has no `any` where a type can stand (`KEEL_CHECK.md`: what is read). | `keel check` (added lines) | blocks |
| `keel.deps.fewer` | Fewer dependencies | A little own code beats a new dependency. A name new to the repository's `Cargo.toml`, `package.json` or `pyproject.toml` files is named, with the reason, in the card or body; the reviewer judges it (closed list: `KEEL_CHECK.md`). | `keel check` (whole manifests, base and head) | blocks |
| `keel.rel.no_panic` | Reliability | Production code never panics, `unwrap`s or throws uncaught: each failure is a result with code and reason. `expect` only on an invariant the code proves, named in its message. | `keel check` (added lines) | blocks |
| `keel.rel.deadline` | Uptime | Every call that leaves the process (network, disk wait, child process, lock) has a deadline. | `keel check` (added lines) | blocks |
| `keel.rel.no_swallow` | Reliability | No silent errors: handle each, or pass it up with its reason. | `keel check` (added lines) | blocks |
| `keel.rel.no_impossible` | Reliability | No handling for a case that cannot happen. Guard what can fail; the type system rules out the rest. | review | review |
| `keel.rel.atomic` | Reliability | In a tree with `apps/cli/src/commands/atomic.rs`, no added line under `apps/cli/src` outside tests calls `fs::write(`: use the shared atomic writer. | `keel check` (added lines) | blocks |
| `keel.scope` | Write surface | A change touches only its card's paths. A changed file on `protectedPaths` of `.graphhelm/keel-guard.json` (at base) has its exact path in the PR body, outside HTML comments (`KEEL_CHECK.md`: coverage). | `keel check` (`--card`, and the body) | blocks |
| `keel.card` | Write surface | A card names at least one path and no glob; a PR body is read and has a filled identity line. Only reported: the card's size bounds, the skills lines and an identity line whose ref no record names (`keel.card.identity_ref_unknown`). | `keel check` | blocks |
| `keel.diff` | Write surface | A diff with no file header is refused, never passed unread. | `keel check` | blocks |
| `keel.surface` | Read cost | New modules, types, public functions, tests and dependencies stay within the shipped policy's budget. | `keel check` | warns |
| `keel.body` | Read cost | One file gains no more lines in one change than the shipped policy allows. | `keel check` | warns |
| `keel.invariant` | Proof | A change under a path the policy declares an invariant is pointed out. | `keel check` | warns |
| `keel.journey` | Correct behaviour for the user | A change to a journey's screen names the journey and has a fresh, green replay of it. | `keel check` | warns |
| `keel.test` | Proof | A new test fails on the parent commit and passes on the change. | `keel check --prove-new-tests` | warns |
| `keel.semantic` | Correct behaviour for the user | Screen text is true and agrees across screens; checklist in `KEEL_REVIEW.md`. | journey `text` checks (#1781), review | review |
| `keel.proof.reads_screen` | Proof | A screen journey asserts the text and value read, not only that it runs; see `KEEL_EXEC.md`. | review | review |
| `keel.test.intent` | Proof | Expected values come from intent (issue, copy, user report), never from current output. | review | review |
| `keel.test.weakened` | Proof | A PR adding a skip to an existing test file, or removing more assertions from a file than it adds, says why in the body: `Weaker test: <path>: <why>` (files judged: `KEEL_CHECK.md`). | `keel check` (the body) | blocks |
| `keel.audit.sha` | Proof | An audit, review or live run names the commit it observed; if that commit changed during the run, it is not evidence. | review | review |
| `keel.flow.self_report` | Proof | A delivery-flow step that should have run on its own and did not (workaround, stale record, uncaught check, failed tool) gets its own issue at once, after a duplicate search; see `KEEL_EXEC.md`. | review | review |

## Model roles

Strongest model decides and checks, middle one builds, cheapest reads.

- **Read wide: the scout.** A wide read or search goes to a read-only, cheapest-model agent
  returning paths and lines. The author cannot spawn it: when the change needs more than the
  card's files, whoever briefs the author sends the scout first and puts its paths and lines in
  the brief; the author opens only those.
- **Build: the author**, inside the card's paths.
- **Check: the blind reviewer**, on the strongest model, who did not write the change.
- **Advisor.** With an advisor configured, the builder consults it at three moments: before the
  plan is fixed, when the same error comes back a second time, and before reporting the work done.
  With none, nothing is asked. The scout never calls it.
- **The advisor line.** Every author and reviewer report carries exactly one of
  `Advisor: consulted (<moments>)`, `Advisor: not available` (the tool is not in the agent's tool
  list; checked, not assumed) or `Advisor: available, not consulted (<reason>)`: the author's in
  the PR body, the reviewer's in the verdict comment (checked: `keel/KEEL_REVIEW.md`).
- **The skills line.** The author's PR body and the reviewer's verdict comment each carry one line
  `Skills: <the skills loaded, in order>`, equal to the agent's Skill calls. The verdict's lists
  those loaded up to that comment, the final report all (`keel/KEEL_REVIEW.md`).
- **One report.** An agent reports once, when done or blocked. It waits for its background
  commands inside its turn, never ending the turn to wait.

## The orchestrator's rules

- **The main checkout is read-only history.** The orchestrator never runs `git reset`,
  `git checkout -- <paths>` or any other command that rewrites history or the tree there. To read
  or deploy what landed: `git fetch` and a worktree at that sha. Before any command there,
  `git status -sb`; ahead or dirty means another writer: leave it alone and say so.
- **The identity line names a session.** The orchestrator reads its session name from the host
  at each brief, never from memory or a summary. Wrong is a line whose name *is* a role
  (`Session: keel-author <task>`); an agent handed one says so in its report and still uses it. A
  session name with the agent's role in parentheses after it (`Session: <session name> [ref]
  (keel-author subagent)`) is the required form, not an error.
- **The brief names only what exists.** The orchestrator first checks that every symbol and file in it
  exists on the author's base (the remote branch, not the local checkout).
- **Read-only work goes to the scout.** An audit, a census, a "where is X" or a triage of issues
  writes nothing: it goes to `keel-scout`. A Keel orchestrator never briefs `general-purpose` for
  work that writes nothing.
- **A mechanical task still goes to the author, on the cheapest model.** A task with no judgement
  (only a PR body or commit message, a rebase with no conflict) goes to `keel-author`,
  started with the cheapest model as the per-call model override. The brief says why.
- **One brief carries one promise.** Two promises are two briefs and two PRs, even when
  the files are few. The orchestrator splits before the brief, not after the run.

## After a BLOCK

When the first author's run ended above 100 thousand tokens of context (a resumed agent carries it
all into every call), the fix goes to a fresh author briefed with the PR number and the
BLOCK comment; a smaller run may be resumed.

## The card's paths

Written before the code, one per line, in the PR body; "the files in the diff" is not a
card. Over the check's path limit or "surface over budget": split
before code, or one body line says who decided not to and why (`keel/KEEL_PLAN.md`).

## After each merge

The orchestrator writes a handoff (what landed, what is open, the next task, where the rules
live), then one notice line: the owner continues in a new session or compacts this one. It is no
question: do not wait, and do not run `/compact` or start a session; those are the owner's acts.

## Talking to GraphHelm

- **State goes through the GraphHelm MCP tools.** Read the run with `status`, `briefing`, `tasks`,
  `events` and `evidence`, never by scripting CLI or HTTP.
- **Task records** (`claimed`, `pr_opened`, `review_verdict`, `merged`) go through the MCP
  `signal` tool with `lane: <you>` and
  `credentialFile: <project>/.graphhelm/events.agent.<you>.token`
  (`tools/task-record/task_record.py --lane <you> <step> … --dry-run` builds the exact
  signal). The Runtime refuses a record not signed by the lane.
- **The CLI is for work on the machine:** builds and the slot (`graphhelm workspace slot`,
  `tools/reached-tests/run_reached.py`), `keel check`, setup and anything that runs for
  minutes or touches local files.
- When the MCP server is not connected, use the CLI with `--json` and say so.

## Force and exceptions

- `blocks` rules block the merge; the reviewer checks `review` rules against this table.
- An exception is written in the code, next to what it excuses: the rule id, the reason, and an
  expiry date or issue. The blind reviewer accepts or refuses it, and the list can only shrink.
  Each mechanism prints the exceptions it honoured once it lands.
- No penalty beyond the block: the agent fixes the change.
- A wrong rule is fixed in its own PR, never worked around in a feature.

## In other projects

Planned, not built yet: `graphhelm setup` will install this file and `keel/`, and a project will
switch one rule off in its Keel configuration, with a reason, the check reporting each rule
skipped. The values are the same everywhere. Until then, a project without these files follows
the `keel` skill's digest.

## If in doubt

| Situation | Skill |
|---|---|
| New task, no plan yet | task-plan |
| Writing code for a claimed task | implement |
| Proving a journey | journey-prove |
| Asked to review a PR | blind-review |
| Got a BLOCK on your head | implement (same branch) |
| Approved and you are the reviewer | merge |
| Unsure what the next step is | graphhelm-work (asks GraphHelm next) |
| Unsure about the whole flow | graphhelm-guide |
