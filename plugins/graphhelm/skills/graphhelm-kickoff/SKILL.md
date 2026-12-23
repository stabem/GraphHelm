---
name: graphhelm-kickoff
description: Use when the owner wants to start a brand-new project from zero on GraphHelm and Keel, asks to be grilled about an idea, wants the user journeys and the full project doc written with them before any code, and then wants the build orchestrated and followed in the Studio.
---

# GraphHelm kickoff

Three phases, in order: **grill**, **document**, **build**. Never write product code before the owner accepts the doc.

**You are the orchestrator.** This session grills, writes the doc and directs; it never
implements, reviews or approves itself. Every piece of work goes to an agent
started or resumed with the `graphhelm-team` skill, with truthful own-lane task or review records
that the owner watches in Studio.
For existing code with no journeys, use `journey-map` instead.

## Phase 1: Grill

Interview the owner until the project is unambiguous:

- Ask **one question per turn**, in the owner's language, in small words. It asks for one fact:
  one question mark, no two unknowns joined with "and" or "or", nothing after it (no hint, no extra
  request). The rest waits for the next turn. Put 2-3 concrete options, your recommendation marked,
  before the question when you can; accept a free answer. For an app that reminds people to water
  their plants:
  - Good: "I recommend people at home; office staff is another choice. Who is the app for?"
  - Bad: "Who is it for, and how do they remember today? Tell me also which phone they use."
- Push vague answers ("users", "fast", "simple") to a person, a number or a screen.
- Never ask what the repository or a sensible default answers; state the default.
- Stop when you can write every section of the doc below without guessing. Then read back a
  five-line summary and ask: "Is this right?"

Cover in order:

1. **Problem and who has it.** One sentence each. Who pays, who uses, how they do it today.
2. **The promise.** The one thing a user can do that they cannot do now.
3. **Actors.** Every kind of user and outside system (payment, email, an API).
4. **Journeys.** For each actor, the 3-5 trips through the product they would notice if broken:
   where they start, each screen they see, what they click or type, where they end. Walk each one
   screen by screen with the owner. Ask for the exact button and heading text a user sees.
5. **Risks.** Money, personal data, sign-in, anything irreversible. These pick the Keel card row.
6. **Out of scope.** What the first version will not do.
7. **Stack and hosting.** Recommend one; accept the owner's.
8. **Done for v1.** Which journeys must pass for the first release.
9. **The team.** Once per project, one question each: the authors' model, the reviewers' model,
   how many agents work at once. Offer defaults (`sonnet`, `opus`, 3); the answers are the roster.

## Phase 2: Document

Write into the project (create its folder if needed):

1. `docs/PROJECT.md` with sections: Problem, Promise, Actors, Journeys (one short paragraph and a
   screen list each), Risks, Out of scope, Stack, v1 done, Open questions.
2. `graphhelm init` in the project root (Runtime, MCP entry, Studio).
   Then run the `graphhelm-setup` skill for the project: it wires the MCP, the hooks and the
   instruction block into `AGENTS.md` and `CLAUDE.md`, and adds `KEEL.md` and the `keel/`
   step files when missing (copy them from GraphHelm until setup
   installs them itself). Confirm the GraphHelm MCP `status` tool answers before Phase 3.
3. One flow per journey in `.graphhelm/journeys/<id>.journey.yaml`, schema
   `graphhelm.journey-flow/1`, `status: draft`, `approved: null`. Follow the flow format, id rule
   and canonical form in the `journey-map` skill (GraphHelm JPD package), section (b). Screens
   not built yet take `scope: unknown`; set real `scopePaths` once the code exists.
4. `graphhelm journey validate --all`, fix every finding, then
   `graphhelm journey compile --include-draft`.
5. **Review and approve with blind reviewers, not the owner.** For each flow, spawn one reviewer
   lane with `graphhelm-team` (the roster's reviewer model) that did not write it. Its brief carries only the flow id, `docs/PROJECT.md` and the
   journey format; never your reasoning or the verdict you expect. It checks against the doc: every
   named screen, button and heading is there, nothing out of scope is, risks match, and the path
   ends where the doc says. The author lane writes every
   version of a flow through the Runtime, `POST /v1/journey-flows/<id>/draft` with body
   `{"yaml": "<the flow>"}` and its own scoped agent credential, never by editing the file. The reviewer then either approves with
   `POST /v1/journey-flows/<id>/review` with body `{"checked": "<what it compared>"}`, authenticated with its own scoped agent credential,
   or returns the gaps, you fix them, and a reviewer runs again. The Runtime takes the reviewer
   from the credential and the author from the lane that wrote the current version, refuses
   when no lane wrote it through the draft route or when the reviewer ever wrote any version, and records who approved and what was checked. Ask the owner only
   when the doc and the flow disagree on the product itself (two ways the product could work);
   then ask one short question with your recommendation, update the doc, and review again. The
   owner may still approve or reopen any flow in the Studio's Proof view. Edits after approval
   follow `journey-map` (c2).

## Phase 3: Build

When the v1 flows are approved:

1. **Backlog.** Split the work into issues, smallest user-visible slice first, one journey (or one
   screen of it) per issue. Title and `Summary:` line follow the repository's naming rule if it
   has one (GraphHelm's `docs/process/DELIVERY.md` §1). Put the scaffold (repo, CI script,
   Playwright observer: `graphhelm setup --project <root> --home <home> --install-observer
   playwright`) in the first issue.
2. **Orchestrate from the Studio.** Run `graphhelm studio start` in the project and keep it open
   for the owner. Start one team execution (the GraphHelm MCP `start` tool or the CLI). For each issue,
   bootstrap an author lane with `graphhelm-team` (the roster's author model); withhold the task
   payload until that actual child has an accepted own claim and a matching `task_admit` receipt.
   Missing credentials block dispatch; do not claim as the child or substitute the coordinator.
   After admission it runs `task-plan`,
   `implement` (under `keel`) and `journey-prove`. Then spawn a different reviewer lane for
   `blind-review` after confirming its `review_assigned` record for the current PR and exact head.
   Reviewers never claim the author's issue or use pre-PR `task_admit`; the approving reviewer runs `merge`. Run at most as many lanes at once as the
   roster says; independent issues in parallel, issues on the same screen in order. You only
   assign, unblock and report.
3. **Follow along.** In the Studio: Graph and Lanes show tasks, PRs and agents; Proof shows each
   screen's capture and freshness. A journey with no observer stays `OBSERVER_MISSING`;
   never report it as passing.
4. **Report.** After each merge, tell the owner in one line which journey moved and what is next.
   Ask only for a secret, an account, money or a change to the
   promise; decide the rest and name the default.

On Windows, run commands hidden or in one terminal; never a visible console window per command.

## Done

v1 is done when every "v1 done" journey is approved and its latest replay at `main` is all fresh. Until then, say what is missing.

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
