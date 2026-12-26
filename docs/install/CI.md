# GraphHelm in your CI

GraphHelm's checks run where the agent runs. This file runs them again on the server, on every
pull request: [`tools/ci-template/graphhelm-check.yml`](../../tools/ci-template/graphhelm-check.yml),
a GitHub Actions workflow.

## Use it

1. Copy the file to `.github/workflows/graphhelm.yml` in your project.
2. Write the Keel card in the pull request body:

   ```markdown
   Adds sub.

   Promise: sub subtracts two numbers
   Scope:
   - `src/add.py`
   Proof: `python -m pytest`
   ```

3. Commit the journeys you want replayed: `.graphhelm/journeys/<id>.journey.yaml`, the compiled
   `<id>.json` beside it, and whatever their commands run. `graphhelm init` already leaves that
   folder out of its ignore rule.
4. If a journey opens a browser, set `APP_START` in the file.
5. To stop a red pull request from merging, make the `graphhelm` job a required check in your
   branch protection rules.

The file needs no secret and can only read the repository.

## What it does

| Pull request | Result |
|---|---|
| Code change with a card, no blocking finding | pass |
| A blocking finding, such as a changed path outside `Scope:` | fail |
| Code change without a card | fail |
| A change `keel check` classes as summary only, without a card | pass, with the line rules only |
| The same change with a `Promise` or `Scope` line that does not read as a card | pass, with a warning, checked without a card |
| No approved journey | the replay steps show as skipped, with the notice "Nothing to replay" |
| A draft journey | a warning with its name; it is not replayed |
| A journey file that cannot be read, a stale approval or an approved journey that states no purpose | fail |
| A stale compiled contract, or a journey step that no longer holds | fail |

Whether a change owes a card comes from `data.cardGuidance` in the reply of
[`keel check`](../keel/KEEL_CHECK.md). `summary_only` is prose, and also files the check does not count
as code, such as `package.json`, `.html` pages and workflow files: a change to only those owes no
card here. The browser observer is installed only when an approved journey needs it; journeys made only
of commands skip it. A project with `.graphhelm/keel-guard.json` needs a card on
every pull request.

## The version

The file builds GraphHelm from the commit in `GRAPHHELM_REV`. It does not download a published
binary, although [1.0.0](https://github.com/stabem/GraphHelm/releases/tag/v1.0.0) also has
`journey replay`. To upgrade, change that line. The build is cached, but a cache saved by one
pull request is not visible to another, so expect the first run of each pull request to build. The
cache is also saved only when the job passes: after a red run, the next push builds again.

## Limits

- **This file has not run on a hosted runner.** Its `keel check`, journey list, observer install and
  replay scripts were run with bash on Windows, against a sample project. The build step, the Ubuntu
  browser dependencies, `APP_START` and the replay of a browser journey have not been run.
- **Approval is not verified.** The record that the owner approved a journey stays on the owner's
  computer. CI checks that the approval matches the flow's content, not who wrote it. Review every
  change under `.graphhelm/journeys/`.
- **A pull request can change what checks it.** It writes its own card, can delete a journey or set
  it back to draft, and on a `pull_request` run can edit the workflow file. Protect
  `.github/workflows/` and `.graphhelm/` with code owner review.
- Journeys that declare `secrets` cannot be replayed here.
- The identity and skills lines of a card are GraphHelm's own convention. Their absence is a warning.
