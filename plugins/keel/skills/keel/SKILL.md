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

Keel is how code is built here. It is a pattern, not a review style: every agent that plans,
writes, reviews or merges code follows it, and every rule the machine can measure without doubt
blocks the merge.

Load this file, then the file for your step:

| Step | File | Who loads it |
|---|---|---|
| Plan | [`keel/KEEL_PLAN.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_PLAN.md) | the planner, before any code |
| Execute | [`keel/KEEL_EXEC.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_EXEC.md) | the implementer, while writing and proving |
| Review | [`keel/KEEL_REVIEW.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_REVIEW.md) | the single blind reviewer |
| Merge | [`keel/KEEL_MERGE.md`](https://github.com/stabem/GraphHelm/blob/main/keel/KEEL_MERGE.md) | the approving reviewer, at the merge |

An orchestrator that starts a subagent for a step passes it this file and that step's file, and
nothing of its own reasoning. The reasons behind the rules live in
[`docs/keel/KEEL_SPEC.md`](https://github.com/stabem/GraphHelm/blob/main/docs/keel/KEEL_SPEC.md); no rule is written in two places.

## What Keel optimises

1. **Read cost.** An agent should answer a task by reading one card and the few files it names.
   A file too big to read whole and a change spread over too many small files both waste it.
2. **Correct behaviour for the user.** A change is done when an observer proves the promise a
   user can see, and leaves a receipt anyone can replay.
3. **Code that stays cheap to change.** No duplicate, no dead code, no hidden coupling, nothing
   slower than the data needs.

## The values

Each rule has an id, a mechanism and a status. `blocks`: the mechanism refuses the change.
`warns`: it reports and refuses nothing. `review`: the blind reviewer judges it. A test holds this
table to the rule ids `graphhelm keel check` can emit.

| Id | Value | The rule | Mechanism | Status |
|---|---|---|---|---|
| `keel.deep` | Deep modules | A module has a small interface and does its work inside. Do not split a body into many tiny functions or layers: every hop is a file or a symbol the model has to open. | review | review |
| `keel.purpose` | Read cost | Every new Rust or Python source file outside tests starts with one line saying what it is for, so an agent can decide relevance without reading the file. Refused: a new one whose first line is not a comment (or, in Python, a string); what it says is the reviewer's. | `graphhelm keel check` (new files) | blocks |
| `keel.comments` | Read cost | No commented-out code: git holds history. Refused: an added `//` or `#` line outside tests, not a doc comment, in one of the forms `docs/keel/KEEL_CHECK.md` lists (whole calls, statements, assignments, headers); other code passes, and the reviewer reads it. | `graphhelm keel check` (added lines) | blocks |
| `keel.slice` | Cohesion | A feature's code, types and tests live together in a folder named after the feature, so one search finds all of it. | review | review |
| `keel.dead` | No dead code | A private Rust function or type that nothing reaches is deleted, not kept "for later". | `cargo clippy -- -D warnings` (`dead_code`), in the reached test plan | blocks |
| `keel.deps` | Dependency direction | Dependencies point inward: a line added to a `core/**/Cargo.toml` never names the CLI crate (`graphhelm-cli`, `graphhelm`) or an `apps/` path. | `graphhelm keel check` (lines added to `core` manifests) | blocks |
| `keel.names` | Searchable names | A name says what the thing does. No `Manager`, `Util`, `Helper`, `Service`, `Common` or `Misc`. | `graphhelm keel check` (added lines) | blocks |
| `keel.names.no_bare_flag` | Searchable names | A call never passes a bare `true`, `false` or `None` whose meaning lives in the callee: use an enum, a named argument or two named functions. | `graphhelm keel check` (added lines) | blocks |
| `keel.types.boundary` | Explicit types | An added TypeScript or JavaScript line outside tests that starts with `export` has no `any` where a type can stand (not seen in a template literal or after a quote in a regular expression); a value named `any` there is refused too. | `graphhelm keel check` (added lines) | blocks |
| `keel.deps.fewer` | Fewer dependencies | A small amount of own code beats a new dependency. A name new to the repository's `Cargo.toml`, `package.json` and `pyproject.toml` files is named in the card or the body, with the reason (the reviewer judges it). `docs/keel/KEEL_CHECK.md` holds the closed list of what is read. | `graphhelm keel check` (whole manifests at base and head) | blocks |
| `keel.rel.no_panic` | Reliability | Production code does not panic, `unwrap` or throw an uncaught error: every failure that can happen becomes a result with a code and a reason. `expect` is allowed on an invariant the code proves, with a message naming that invariant. | `graphhelm keel check` (added lines) | blocks |
| `keel.rel.deadline` | Uptime | Every call that leaves the process (network, disk wait, child process, lock) has a deadline. | `graphhelm keel check` (added lines) | blocks |
| `keel.rel.no_swallow` | Reliability | No error is ignored in silence: it is handled, or it travels up with its reason. | `graphhelm keel check` (added lines) | blocks |
| `keel.rel.no_impossible` | Reliability | No handling for a case that cannot happen. Guard what can fail, and let the type system rule out the rest. | review | review |
| `keel.rel.atomic` | Reliability | In a tree with `apps/cli/src/commands/atomic.rs`, no added line under `apps/cli/src` outside tests calls `fs::write(`: write through the shared atomic writer, so a crash leaves the old file, never half of the new one. | `graphhelm keel check` (added `fs::write(` lines under `apps/cli/src`) | blocks |
| `keel.scope` | Write surface | A change touches only the paths its card lists. A changed file that `.graphhelm/keel-guard.json` lists under `protectedPaths` at the base is named by its exact path in the pull request body, outside any HTML comment; a list that is not empty covers its own file, and an entry ending in `/` covers the path without the slash. | `graphhelm keel check` (`--card`, and the body) | blocks |
| `keel.card` | Write surface | A card names at least one path and no glob, and a pull request body is read and carries a filled identity line. The card's size bounds, the skills lines and an identity line whose ref no record names (`keel.card.identity_ref_unknown`) are reported only. | `graphhelm keel check` | blocks |
| `keel.diff` | Write surface | A diff in which the check finds no file header is refused, never passed unread. | `graphhelm keel check` | blocks |
| `keel.surface` | Read cost | New modules, types, public functions, tests and dependencies stay within the budget of the shipped policy. | `graphhelm keel check` | warns |
| `keel.body` | Read cost | One file does not gain more lines in one change than the shipped policy allows. | `graphhelm keel check` | warns |
| `keel.invariant` | Proof | A change under a path the policy declares an invariant is pointed out. | `graphhelm keel check` | warns |
| `keel.journey` | Correct behaviour for the user | A change to a journey's screen names the journey and has a fresh, green replay of it. | `graphhelm keel check` | warns |
| `keel.test` | Proof | A new test fails on the parent commit and passes on the change. | `graphhelm keel check --prove-new-tests` | warns |
| `keel.semantic` | Correct behaviour for the user | What a screen says is true and agrees with every other screen that shows the same thing; the checklist is in `KEEL_REVIEW.md`. | journey `text` checks (#1781), review | review |
| `keel.proof.reads_screen` | Proof | A journey over a screen asserts the text and value the user reads, not only that the flow runs; see `KEEL_EXEC.md`. | review | review |
| `keel.test.intent` | Proof | A test's expected value comes from the intent (issue, copy, user report), never copied from the code's current output. | review | review |
| `keel.test.weakened` | Proof | A pull request that adds a skip to a test file that already existed, or removes more assertions from a file than it adds, says why in the body: `Weaker test: <path>: <why>`. Judged: Python, TypeScript and JavaScript test files by their path, and every Rust file. | `graphhelm keel check` (the body) | blocks |
| `keel.audit.sha` | Proof | An audit, review or live run names the commit it observed; a run during which that commit changed is not evidence. | review | review |
| `keel.flow.self_report` | Proof | A delivery-flow step that should have run on its own and did not (workaround, stale record, uncaught check, failed tool) gets its own issue at once, after a search for a duplicate; see `KEEL_EXEC.md`. | review | review |

## Model roles

The strongest model decides, the middle one builds, the strongest checks and the cheapest reads.

- **Read wide: the scout.** A read or search over many files goes to a read-only agent on the
  cheapest model that returns paths and line numbers; the builder opens only those lines. The
  author's tool list cannot spawn the scout, so reading wide is done before the author is briefed:
  whoever briefs the author sends the scout first when the change needs more than the files the
  card names, and puts the scout's paths and line numbers in the brief. The author opens those lines.
- **Build: the author.** The author writes the change inside the card's paths.
- **Check: the blind reviewer**, on the strongest model, who did not write the change.
- **Advisor.** When the session has an advisor configured, the builder consults it at three
  moments: before the plan is fixed, when the same error comes back a second time, and before
  reporting the work done. With no advisor configured, this rule asks nothing. The Keel installer
  turns it on in a project (`advisorModel` in the project's `.claude/settings.json`, opt out with
  `--no-advisor`); the scout never calls it.
- **The advisor line.** Every author and reviewer report carries one line, exactly one of
  `Advisor: consulted (<moments>)`, `Advisor: not available` (the tool is not in the agent's tool
  list; checked, not assumed) or `Advisor: available, not consulted (<reason>)`. The author's line
  is in the PR body; the reviewer's is in the verdict comment. The reviewer checks that the PR body
  carries it (`keel/KEEL_REVIEW.md`).
- **The skills line.** The author's PR body and the reviewer's verdict comment each carry one line
  `Skills: <the skills loaded, in order>`, equal to the Skill calls the agent made. The line in the
  verdict comment lists the skills loaded up to that comment; the final report lists all of them.
  The reviewer compares each line with the calls made up to that point (`keel/KEEL_REVIEW.md`).
- **One report.** An agent reports once, when the task is done or blocked. It waits for its own
  background commands inside its turn and never ends the turn to wait.

## The orchestrator's rules

- **The main checkout is read-only history.** The orchestrator never runs `git reset`,
  `git checkout -- <paths>` or any other command that rewrites history or the tree in the main
  checkout. To read or deploy what landed, it runs `git fetch` and uses a worktree at the fetched
  sha. Before any command in the main checkout it reads `git status -sb`; ahead of the remote or
  dirty means another writer is there: it leaves the checkout alone and says so.
- **The identity line names a session.** The orchestrator reads its own session name from the host
  at each brief, never from memory or a summary. Wrong is a line whose name *is* a role
  (`Session: keel-author <task>`); an agent handed one says so in its report and still uses it.
  A session name with the agent's role in parentheses after it (`Session: <session name> [ref]
  (keel-author subagent)`) is the required form, not an error.
- **The brief names only what exists.** Before the brief, the orchestrator checks that every symbol
  and file it names exists on the base the author will cut from (the remote branch, not the local
  checkout).
- **Read-only work goes to the scout.** An audit, a census, a "where is X" or a triage of issues
  writes nothing: it goes to `keel-scout`. A Keel orchestrator never briefs `general-purpose` for
  work that writes nothing.
- **A mechanical task still goes to the author, on the cheapest model.** A task with no judgement
  in it (only a pull request body, only a commit message, a rebase with no conflict) goes to
  `keel-author`, started with the cheapest model as the per-call model override. The brief says why.
- **One brief carries one promise.** A request with two promises is two briefs and two pull
  requests, even when the files are few. The orchestrator splits before the brief, not after the run.

## After a BLOCK

The fix goes to a fresh author, briefed with the pull request number and the BLOCK comment, when
the first author's run ended above 100 thousand tokens of context; a smaller run may be resumed.
A resumed agent carries its whole context into every call.

## The card's paths

The card's paths are written before the code, one per line, and travel in the pull request body;
"the files in the diff" is not a card, because a card derived from the diff cannot fail the scope
check. When the plan lists more paths than the check's limit, or the check answers "surface over
budget", the change is split before code, or the body carries one line saying who decided not to
split and why (`keel/KEEL_PLAN.md`, `keel/KEEL_REVIEW.md`).

## After each merge

The orchestrator writes a handoff: what landed, what is open, the next task and where the rules
live. It then prints one notice line telling the owner to continue in a new session, or to compact
this one. The notice is not a question: the orchestrator does not wait for an answer, and it does
not run `/compact` or start a session itself, which are the owner's acts.

## Talking to GraphHelm

- **State goes through the GraphHelm MCP tools.** Read the run with `status`, `briefing`, `tasks`,
  `events` and `evidence`, never by scripting the CLI or HTTP for the same answer. The reply is
  already structured, and the server already knows the Runtime and the actor.
- **Task records** (`claimed`, `pr_opened`, `review_verdict`, `merged`) go through the MCP
  `signal` tool with `lane: <you>` and `credentialFile: <project>/.graphhelm/events.agent.<you>.token`
  (#1407). `tools/task-record/task_record.py --lane <you> <step> … --dry-run` builds the exact
  signal (its content-derived id and key, and for `merged` the GitHub-confirmed merge SHA the
  Runtime cannot check offline). The Runtime refuses a record signed by anyone but the lane.
- **The CLI is for work on the machine:** builds and the slot (`graphhelm workspace slot`,
  `tools/reached-tests/run_reached.py`), `graphhelm keel check`, setup and anything that runs for
  minutes or touches local files.
- When the MCP server is not connected, use the CLI with `--json` and say so.

## Force and exceptions

- A rule marked `blocks` blocks the merge. A rule marked `review` is checked by the reviewer
  against this table.
- An exception is written in the code, next to what it excuses: the rule id, the reason, and an
  expiry date or issue. The blind reviewer accepts or refuses it, and the list can only shrink.
  Each mechanism prints the exceptions it honoured once it lands (#1404 is the first).
- There is no penalty beyond the block. An agent that breaks a rule fixes the change.
- A rule that is wrong is fixed in its own pull request, never worked around in a feature.

## In other projects

Planned, not built yet: `graphhelm setup` will install this file and the `keel/` folder in a
project, and a project will switch a single rule off in its Keel configuration, with a reason,
while the check reports every rule it skipped. The values are the same everywhere. Until then,
a project without these files follows the `keel` skill's digest.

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
