# `graphhelm keel check`: a diff against its card

`graphhelm keel check` is the command that runs Keel's scope counter on a real change (#1330). The
counter itself is `core/policy/src/keel.rs` (`classify_write`, `check_card`, and `check`, which
joins them with the scope rule). The rules and their version are in
`extensions/builtin/graphhelm-development-contracts/policies/keel.yaml` (version `1.3.0`).

```sh
graphhelm --json keel check --diff origin/main..HEAD --card card.json --body pr-body.md [--repo <dir>]
```

The merge command, `tools/reached-tests/merge_if_green.py` ([DELIVERY.md](../process/DELIVERY.md)
§5), runs this check itself on the head it is asked to merge, and merges nothing when the check
refuses or could not run; the refusal says how to repair it. The owner's mark override does not skip
it. It uses the `graphhelm` on `PATH` (so the rules are that program's), fetches the head into
`--repo` (default: the current directory) without writing a ref, compares it with `origin`'s base
branch as it is then, and passes the pull request body as `--body`. The card is that body; when it
holds none, the one committed at `.graphhelm/cards/issue-<N>.json` on the head. No card is owed for
docs, or for at most 5 changed lines outside docs with no change that lines do not show: a move out of
or between files outside docs, a mode change (of a doc too), a binary, or a file outside docs with no
changed line (the [Stop gate](#the-stop-gate)'s rule).

A JSON card is refused (exit 2) until `--body` supplies the pull request body; a markdown card is the body.

- `--diff` is a git range, `<base>..<head>` or `<base>...<head>`; both mean the same thing. The
  command diffs from `git merge-base <base> <head>` to `<head>` in `--repo` (default: the current
  directory), with fixed `a/` and `b/` prefixes and rename detection, so commits that reached the
  base after the branch was cut are never charged to it.
- `--card` is optional. Without it, the scope rule does not run and only the surface counts are
  reported.
- `data.cardGuidance` gives the proportional card obligation inferred from the changed paths:
  `summary_only` for docs, `bounded_code` for code and user-visible work, or `expanded` for an
  invariant. Its `required` list names the expected card parts (`journeys` is also required for
  user-visible work). Its `journeys` list contains only approved journeys whose screens touch the
  changed paths, using the flow IDs accepted by `journey replay`. `fulfilled` is always `false`:
  this field is guidance, not evidence that a
  card, test, or journey proof exists. It is advisory and does not change the exit code or the
  existing count-only behavior.
- A card path ending in `.md` is read as prose, for example a saved PR body: the lines
  `Promise:`, `Scope:`, `Proof:` and optionally `Exported:` (list items and bold are fine; list
  fields take the backticked items. A list may continue on following lines when the field value is
  empty, as in `Scope:` followed by one backticked path per bullet. A missing `Promise`, `Scope`
  or `Proof` is an input error
  naming it, so the scope rule never runs on a half card.

## The card

The card is JSON, with the shape `schemas/keel-card.schema.json` in the same package. It is the
card of [`docs/process/DELIVERY.md`](../process/DELIVERY.md) §2 written down:

```json
{
  "promise": "graphhelm keel check refuses a diff that touches a path outside its card",
  "scopePaths": ["core/policy/src/keel.rs", "apps/cli/src/commands/keel.rs", "apps/cli/tests"],
  "proof": "cargo test -p graphhelm-cli --test cli keel_check::",
  "exportedSymbols": ["check", "Card"],
  "allowance": { "newModule": 1, "newType": 2, "newPublicFn": 2, "newDependency": 0, "newTest": 4 }
}
```

`promise`, `scopePaths` and `proof` are required. A scope path names a file or a directory; paths,
not globs. `exportedSymbols` lists the public symbols the change adds. `allowance` is extra surface
declared at planning time: it is added to `keel.yaml` `surface` and capped by `maxAllowance`.

## What it checks

| Rule | Blocks? |
|---|---|
| `keel.scope.path_outside_card`: a changed path (added, edited, deleted or renamed, either side) is not a scope path and not under one | Yes, when a card was given and the path was read plainly. A quoted or escaped path that the checker does not decode is a warning. |
| `keel.scope.protected_path_unnamed`: a changed file (added, edited, deleted, mode only, or either side of a rename) is on `protectedPaths` of `.graphhelm/keel-guard.json` at the merge base (an entry ending in `/` covers what is below it and the path without the slash, where a link or a submodule may stand; ASCII case is ignored; a list that is not empty covers `.graphhelm/keel-guard.json` whether it names it or not) and the body does not hold its exact path as a whole path (exact case, forward slashes; no letter, digit, `_`, `-`, `.`, `@`, `/` or `\` beside it, a sentence's full stop aside). Text inside an HTML comment (`<!-- ... -->`) names nothing, and a comment that is never closed hides the rest of the body. Read from the same text as the identity line; with no body read it is not checked. No list at the base: not checked. Costs one git process. | Yes |
| `keel.scope.protected_list_unread`: git failed or ran out of time reading that list. Run the check again. | Yes |
| `keel.scope.protected_list_unreadable`: the list at the base is not a JSON object with an array under `protectedPaths`, so no protected file is checked. An object without that key, such as `{}`, is read as no list and gives no warning. | No (warning): a block would also stop the change that repairs it |
| `keel.card.scope_empty`, `keel.card.scope_not_a_path` | Yes |
| `keel.card.scope_too_wide`, `too_many_symbols`, `too_large` | No (warning) |
| `keel.card.identity_line_missing` (path `/card`): a markdown card (a pull request body) has no filled identity line (the form is in `docs/process/DELIVERY.md` §4), absent or still a template. Read from the markdown card or from `--body <file>`; a JSON card alone is not read (see `keel.card.body_unread`). | Yes, when the text came through `--body`; a warning for a markdown card read without `--body`, which the machine cannot tell from a card file that is not a body |
| `keel.card.body_unread` (path `/card`): the card is a JSON file and no `--body <file>` was given, so the identity-line, skills-line and declared-skills rules did not run on any pull request body. A markdown card is the body and never raises it. | Yes: the check is refused (exit 2) until it has read a body; the reviewer reruns it with `--body`. The Stop hook does not refuse for it, since no pull request exists yet. |
| `keel.card.skills_line_missing` (path `/card`): a markdown card (a pull request body) has no filled skills line (`Skills: <names>`, or a `Skills usadas` / `Skills used` heading with a name under it), absent, empty or still a template. Read the same way as the identity line. | No (warning); the reviewer treats it as a finding on a pull request body |
| `keel.card.skill_not_loaded` (path `/card/skills/<name>`): a skill named on the card's skills line has no `skill.loaded` record made by the lane the identity line's `[ref]` names (the ref equals the record's actor id, the lane credential id, which is what was seen on a real execution; equality with the evidence session or agent id is also accepted but was not seen to occur, so a ref of the session form such as `local_<8hex>` can match nothing and then only `keel.card.identity_ref_unknown` is reported) in this task. "This task" is named with no clock, by what the task records carry, and the claim is chosen in this order: (1) the lane's newest `task.claimed` before the lane's `task.pr_opened` whose `headSha` names the range head (full or at least 7 leading characters), among the claims that name an issue the body closes (`Closes #N`, `Fixes #N`, `Resolves #N`), or no issue; when the body closes nothing, every claim is eligible; a claim for another issue is never this task's claim, even when it is the newest one; other pull requests the same lane opened between that claim and this one do not end the task, since one claim can lead to several pull requests; (2) else the lane's earliest claim whose `issue` is one the body closes; (3) else, when every claim of the lane names an issue and none is one the body closes, no load counts and every declared skill is reported, even when a `task.pr_opened` names the head; (4) else the lane's newest claim. The start reaches back to the first record of the session of the lane's newest `skill.loaded` record before that claim, since a lane loads its skills just before it claims, but never back past the lane's previous claim of another task (loads made before it were made for that task, so a lane that loaded, claimed issue 1, then claimed issue 2 with nothing loaded in between is reported); a later claim of the same lane belongs to a later task and does not move the start. With no claim, it starts at the first record of the session of the lane's newest `skill.loaded` record. No commit time bounds anything: a branch cut from or rebased onto a newer base is younger than its own claim. Evidence results are paired to events by the evidence id each result carries, not by position. An event without `actor.id` makes the history incomplete and the skills line is reported unobserved, quietly. Limits: a session that loads one skill for two tasks leaves one record (the recorder is idempotent per session and skill), so the second task can warn; there is no upper bound, so loads made for a later task count for the earlier one; a claim or pull request record without `issue` or `headSha` falls back to the lane's newest claim (so a claim with no `issue` after a claim for another issue is taken as this task's, and step (3) does not apply); a closing keyword counts only as a whole word (`prefix #12` closes nothing). Names match exactly, or a bare name matches a namespaced record (`keel` is `keel:keel`). A ref that is missing, or that no event of the execution carries, gives one `keel.card.identity_ref_unknown` warning (path `/card/identity`) and no per-skill warning. The Runtime is read with `--runtime-url`, `--runtime-token-file`, `--runtime-execution` or `GRAPHHELM_RUNTIME_URL`, `GRAPHHELM_TOKEN_FILE`, `GRAPHHELM_EXECUTION_ID`; a lane credential also needs `GRAPHHELM_ACTOR=<lane>`, without it the Runtime refuses and the list is unobserved. With no binding, a list that cannot be read completely in 20 seconds, or an execution that has events but not one `skill.loaded` record (its host never ran the recorder), nothing warns: `data.skillsObserver` says `unobserved` with an `OBSERVER_MISSING` reason, and the check passes. | No (warning) |
| `keel.diff.unparseable`: a non-empty diff with no `+++` line, unless every line belongs to a whole block that renames a file unchanged (`similarity index 100%`, `rename from`, `rename to`), changes its mode (`old mode`, `new mode`), or both. A quoted or escaped path, an empty, `.` or `..` path part, a copy, or a binary content change there is still refused. | Yes |
| `keel.test.weakened`: a file that existed at the base, a Python, TypeScript or JavaScript test by its path or any `.rs` file (Rust unit tests stand beside the code), whose diff adds more skips than it removes, or removes more assertions than it adds. Also such a file renamed to a name that is not judged (whatever it held: a rename does not carry the whole file), or whose diff git shows as binary (`-diff` in `.gitattributes`). The name at the base decides; a file that gets a judged name only now is a new test file. One finding per file, under its head path, renamed or not (a deleted file under its old one). The forms are [below](#keeltestweakened-the-closed-lists). A line `Weaker test: <path>: <why>` of the body, outside any HTML comment, clears the file; a `\| Test \| <path> ...` row of a deletion record clears its removed assertions, never a skip; it also clears a deleted file or one renamed out of the judged names, and names the same path as the line: the head path of a rename. Read only when a body is read, from the diff the check already holds. | Yes |
| `keel.rel.no_panic`, `keel.rel.no_swallow`, `keel.rel.deadline`, `keel.names`, `keel.names.no_bare_flag`: line rules on added production lines | Yes |
| `keel.rel.no_swallow` over a `catch` block (TypeScript, JavaScript): an empty one, `.catch(() => {})`, `.catch(() => undefined)`, or a block whose only statement is `return`, `return null` or `return undefined`, on one line or several, comments aside; the added line is the one with the `return`. A block that does anything else passes. Not seen: `return false`, `[]`, `{}` or `''`, `.catch(() => null)`, Python `except: return None`, and a `return` more than 8 lines below its `catch`. Also not seen: a change that only removes the other statements and leaves a `return` that was already there; a `return` below `/*` in a regular expression or in the later lines of a template string, which read as a comment; and one below a comment that never closes. Refused though it is a comment: a `catch` written in one that opened more than 8 lines above it on lines with no leading `*`. A `catch` is the statement when a `}` or nothing comes before it, so a method named `catch` passes unless it follows another member's `}`. A comment does not handle the error; `keel-allow` does the excusing. | Yes |
| `keel.purpose`: a new Rust or Python source file, outside tests, whose first line is not a comment. A byte-order mark is ignored. A shebang, a Python coding line (`-*- coding .. -*-`, or a `#` comment that starts `coding:`, `coding=`, `encoding:`, `encoding=` or `vim:`) and a Rust inner attribute (over one line or several) may come first; a Python string there, in any quotes, with or without an `r` or `u` prefix, counts. Not judged: what the line says (any comment passes), and a file that opens with a `#[cfg(test)]` item. | Yes |
| `keel.comments`: an added line that is a `//` comment (Rust, TypeScript, JavaScript) or a `#` comment (Python) and whose text is one of these forms; nothing else is refused. **Rust, TypeScript and JavaScript, ending in `;`**, with no two plain words side by side outside a string: `return;`, `break;`, `continue;`; a `let`, `const`, `var`, `use`, `import`, `return`, `pub` or `export` statement of one word, or holding `=`, `(`, `::` or `{`; one call or macro call with its chain and nothing after it; a name followed by ` = `, ` += ` or ` -= `; any of these after `if (..)`, `await`, `throw` or `new`. **Ending in `{`**: a `fn` or `function` header with `(`; a line that starts `if`, `while`, `match`, `for` or `} else` and holds `(`, `==`, `!=`, `&&` or `\|\|`; a `struct`, `enum`, `trait`, `impl`, `mod`, `class` or `interface` header of one name, or of `X for Y`, `X extends Y`, `X implements Y`. Before a `fn`, `function` or block header, only `export`, `default`, `pub`, `pub(crate)`, `pub(super)`, `abstract`, `unsafe` and `async` are skipped, in any order. **Rust, TypeScript and JavaScript, with no `;`** (a sentence has none either, so fewer shapes): `return`, `await` or `throw` of one whole call, also after `new`; `return` of `true`, `false`, `null`, `undefined` or one word holding `(`, `.` or `[`; a `let`, `const` or `var` binding, also after `export` or `pub`, whose value is one word or closed as in Python below; a name followed by ` = `, ` += ` or ` -= ` and a value as in Python below; one call with its chain that does not end in `()`, on a dotted or `::` name, a macro, or ending in `?` (`foo(bar)`, `O(n)` and `store.close()` pass). `////` and `##` lines are plain comments, and a line inside a multi-line string that looks like a comment is read as one. **Python**: a `def name(..):`, `class Name:` or `class Name(..):` header; `import` and `from .. import` of single names; `return` of `True`, `False`, `None`, one word holding `(`, `.` or `[`, or one whole call; one call with its chain, also after `await` or `raise`; `if`, `elif` or `while` whose condition is one word holding `.`, `_`, `(` or `[`, a whole call, a comparison, or one word `is None` / `is not None`; an assignment (` = `, ` += `, ` -= `) whose value is all digits or ends in a bracket or quote with no two plain words side by side, or is any one word assigned to a dotted name. A sentence shaped exactly like one of these is refused (`return early;`). **Not seen, so the reviewer reads it**: doc comments and `/* */` comments; `if x:` and `x = y` with bare names, `else:`, `try:`, `for` and `with` headers in Python; a statement without its `;` in Rust and TypeScript in any other shape (`foo(bar)`, `x.clear()`); a line ending in `,`, `)` or `}` there (`if x { return; }`); a call with more after it (`a() + b();`); a header whose generics hold a space. A call whose turbofish holds `->` (`// foo::<fn() -> u8>();`) is not seen. | Yes |
| `keel.types.boundary`: an added TypeScript or JavaScript line that starts with `export` and holds the word `any` after `: < \| & , [ ( = ?`, `=>`, `...`, `as`, `extends`, `satisfies`, `keyof`, `readonly`, `is` or `in`, and before punctuation that can follow a type, `as`, `extends`, `satisfies`, `is` or the end of the line (after `as`, also before `+ - * / % ^ !=`, `instanceof`, `in`, or a `<` followed by a space, `=` or `<`, so JSX text such as `as any - none` is refused too). So comments, strings, longer identifiers, property and method names, `const any` and `function any` are not read, nor is a line that opens `export {`. Refused though no type is there: a value, an enum member or a destructured name `any` in those positions, and `any` inside a regular expression or between commas in JSX text. Not seen: a line of a signature that does not itself start with `export`, `any` inside a template literal type, and anything on the line after a quote that opens no string (in a regular expression, an apostrophe in JSX text). A line inside a comment opened on an earlier line is read as code. | Yes |
| `keel.rel.atomic`: an added `fs::write(` call (also `std::fs::` and `tokio::fs::`, not `my_fs::`) under `apps/cli/src`, outside `*tests.rs` and `#[cfg(test)]` items, when the tree has `commands/atomic.rs`. Other ways of writing (`File::create`, `OpenOptions`, an imported `write`) are not read. | Yes |
| `keel.deps`: a line added to a `core/**/Cargo.toml` that names `graphhelm-cli` or `graphhelm` (as a key, a `package =` or a dependency's own table header) or holds a path through a folder named `apps` (either slash) outside a `#` comment. An app crate of another name taken from the workspace table is not seen, and neither is `dependencies = { graphhelm-cli = { workspace = true } }` written on one line. | Yes |
| `keel.deps.fewer`: a new dependency named neither in the card nor in the body, or a manifest that cannot be read. The closed list is [below](#keeldepsfewer-the-closed-list). | Yes |
| `keel.surface.<kind>_over_budget`, `keel.body.oversized_change` | No while `surfaceEnforcement: signal` (the shipped value) |
| `keel.journey.no_fresh_capture`: the card names a journey, its scope touches a screen's scope path (equal, under, or containing), and that screen's newest capture is not fresh at the range head | No (warning) |
| `keel.journey.contract_unreadable`: a journey the card names has no readable contract at `.graphhelm/journeys/<id>.json` | No (warning) |

The diff rules read git's text diff: a file that a git attributes file marks `binary` or `-diff`
shows no added lines, so no line rule or surface count reads it (`keel.deps.fewer` reads the
trees). The check overrides the reader's git
settings for colour, path prefixes, quoting, relative paths, context, algorithm, submodule form and
rename limit in the diff.

A Rust, TypeScript or JavaScript line that starts with `//` and holds `*/` may close a block comment
opened above. The check scans the head file from its first line and, if a block comment is open on
that line, the line rules read the code after `*/`. The scan ignores `/*` inside a string, including a
Rust string or a template literal that runs over several lines. It does not parse regular expressions
or `${..}` inside a template, and it reads Rust nested block comments as one level. Such text can
open, close or hide a comment for the scan, so a line of comment may be judged as code, or code after
`*/` may be skipped.

A card may name journeys in an optional `journeys` array (in a markdown card, a `Journeys:` line).
`keel check` then folds those contracts at the range head; pass `--events <dir> --execution <id>
--keyring <dir> --key-id <id>` (all four together) to read the run's screen captures, or every
touched screen is reported as having no capture read.

## `keel.test.weakened`: the closed lists

Each form is counted as a whole word, on added and removed lines, after string literals are emptied
and comments removed: a commented-out assertion counts as removed, a form inside a string does not
count. A skip form inside a new test added to an old file counts like any other.

| Language | Skips | Assertions |
|---|---|---|
| Rust | `#[ignore`; `#[cfg_attr(` with `ignore` on the same line | `assert!`, `assert_eq!`, `assert_ne!`, `assert_matches!`, `prop_assert!`, `prop_assert_eq!`, `prop_assert_ne!`, `#[should_panic` |
| Python | decorators `skip`, `skipIf`, `skipUnless`, `expectedFailure` (with or without `unittest.`), `pytest.mark.skip`, `pytest.mark.skipif`, `pytest.mark.xfail`; the three marks on a `pytestmark` line; `pytest.importorskip(`, `self.skipTest(`, `pytest.skip(`, `pytest.xfail(`, `raise SkipTest`, `raise unittest.SkipTest` | the `assert` statement, `self.assert…(`, `self.fail(`, `pytest.raises(` |
| TypeScript, JavaScript | `it`, `test` or `describe`, with or without `.concurrent`, followed by `.skip`, `.todo`, `.only`, `.fails`, `.skipIf`, `.runIf`; `xit(`, `xtest(`, `xdescribe(`, `fit(`, `fdescribe(` | `expect(`, `assert(`, `assert.` |

Not seen, so the reviewer reads it: a looser expected value with the same number of assertions; code
inside multi-line strings and block comments of several lines, which is read as code; assertions
inside a helper, which count once, where the helper is; an attribute or a `pytestmark` list written
over several lines; `t.skip()`; a commented-out `#[test]`; a rename between two judged names that
the runner no longer collects.
Assertions moved to another file read as removed there, so that file needs the line.

## `keel.deps.fewer`: the closed list

The rule reads whole manifests from git's trees at the merge base and at the head, never diff
lines.

1. **Files.** Every file named `Cargo.toml`, `package.json` or `pyproject.toml`, at any depth, test
   fixtures included. No other file.
2. **Changed.** A manifest is changed when the head holds at its path content the base did not hold
   there: added, edited or moved to that path. With no changed manifest the rule reports nothing.
3. **Parsing.** The whole file, as TOML 1.1 or JSON. A byte-order mark is ignored. A listed key that
   holds another type declares nothing.
4. **Cargo names.** The keys of `dependencies`, `dev-dependencies`, `build-dependencies`,
   `dev_dependencies` and `build_dependencies`, at the top and under each `target.<name>`, and the
   keys of `workspace.dependencies`. An entry with `package = "x"` is `x`. An entry with
   `workspace = true` declares nothing: the workspace table is read where it is written.
5. **npm names.** The keys of `dependencies`, `devDependencies`, `peerDependencies` and
   `optionalDependencies`. A value `npm:x@1` is `x`.
6. **Python names.** The leading name of each string in `project.dependencies`, each
   `project.optional-dependencies` group, each `dependency-groups` group and
   `build-system.requires`; the keys of `tool.poetry.dependencies`, `tool.poetry.dev-dependencies`
   and each `tool.poetry.group.<name>.dependencies`, without `python`.
7. **One name.** Letter case is ignored; `-` and `_` are one in Cargo; `-`, `_` and `.` are one in
   Python. Cargo, npm and Python names are kept apart.
8. **New.** A name a changed manifest declares at the head is new unless a manifest of the same
   kind declares it as a dependency at the base, or a package has it as its own name
   (`package.name`, `name`, `project.name`, `tool.poetry.name`) in any manifest at the base or in
   a changed one at the head. So none of these is new: a moved manifest, a name moved between
   tables, a new version, a name the workspace or another manifest already has, a name removed and
   added back, an own crate.
9. **Named.** The name is a word of the `--card` file or the `--body` file. A card that is JSON is
   read as its strings, keys included, with the escapes resolved. A final `.` and a version after
   `@` are dropped, and item 7 applies. `/` joins a word (`serde/derive` does not name
   `serde`). With neither file, every new name is refused. A new name is reported once, and no
   `keel-allow` excuses it: naming it is the answer. Whether the reason is good is the reviewer's.
10. **Cannot be read.** A changed manifest that does not parse at the head is refused. One that does
    not parse at the base declares nothing, so the change that repairs it is asked for its names. A
    manifest that is not UTF-8, or is longer than 1 MiB, counts as one that does not parse. If git
    cannot list a tree or give a manifest, the check is refused. The rule has 20 seconds; when they
    are over, the check is refused. Git is started a fixed number of times, whatever the number of
    manifests: two tree listings and one `git cat-file --batch`.
11. **Not seen.** Requirements files, `setup.py`, `setup.cfg`, `Pipfile`, `go.mod` and every other
    file; lockfiles and indirect dependencies; `[patch]`, `[replace]`, `overrides`, `resolutions`,
    `bundleDependencies` and other `tool.*` tables; a new source, version or feature of a name
    already had; a name that is also a package of the repository (a new manifest can give itself
    that name). A name the card or body mentions for another reason counts as named.

## Output and exit codes

The reply is the standard CLI envelope. `data` holds the whole report: `policyVersion`,
`cardDeclared`, `changedPaths`, `surface`, `classification` (every charge, with path, line and
symbol), `findings` and `refused`. Each finding is also a diagnostic whose `code` is the rule id:
`error` when it blocks, `warning` when it is a signal.

The report also carries a local `recommendation`, bound to the resolved commit named by the range
head. It gives the caller a suggested next step; it does not route a task or write a Runtime
transition.
When the check is refused, `step` is `implement`, `findingIds` lists the blocking rule ids, and
`paths` lists their known paths. When the check is valid, including when it has warnings only,
`step` is `review` and those lists are empty. `applied` is always `false`: this is guidance for the
caller, not a task transition. Input and tool errors return the input error envelope and never
recommend review.

`--route-proposal <binding.json>` explicitly submits the verdict as a sealed pending graph
proposal. It requires `--events`, `--execution`, `--keyring`, and `--key-id` and a key in
`GRAPHHELM_EVENTS_KEY`. The bounded JSON file contains `expectedHead` (the full resolved
commit SHA), `execution`, `task`, `node`, and two Graph Draft objects: `implementDraft` and
`reviewDraft`. The node must belong to that execution. A blocking check selects the former;
a valid pass, including warnings only, selects the latter. The signal evidence contains the
checked head, task, node, and blocking finding IDs and paths. The reply reports admission in
`data.routeProposal`; `recommendation.applied` stays false. Submission does not approve or
publish the draft. Without this option, checks and capture reads do not submit proposals.

The supervised route is check, proposal, explicit approval, then a fresh status read. A blocked
check may propose an implementation draft; after it is approved and applied, rerun the check
against the corrected commit before proposing review. The operator approves each exact proposal.
Nothing is approved or applied automatically.

`surface` puts the counts beside the card: `changedFiles`, `newFiles`, `newTestFiles`, `newTests`,
`newModules`, `newPublicSymbols`, `newDependencies`, `cardScopePaths`, `cardExportedSymbols`, and
`undeclaredPublicSymbols` (public symbols the diff adds that the card does not name; reported,
never refused).

Inside `classification`, `totals` is what the diff **spent** per kind and `budget` is what it was
**allowed** to spend (the `keel.yaml` `surface` plus any card `allowance`). `budget` is a limit,
not a charge: `budget.newPublicFn: 4` with `totals.newPublicFn: 0` means nothing was spent out of
four allowed. A kind is over budget only when its `totals` value exceeds its `budget` value, and
then a `keel.surface.<kind>_over_budget` finding names both numbers.

| Exit | Meaning |
|---|---|
| 0 | Nothing blocks. Warnings may be present. |
| 2 | A finding blocks. `ok` is false and the report is still in `data`. |
| 3 | Input error `GHCLI031_KEEL_CHECK_INPUT`: the range is not a range, git failed, or the card is not a card. |

## Reading offline review verdicts

`graphhelm --json keel verdict --head <full-sha> --reviewer <session-identity> --comments <snapshot.json>`
reads a local snapshot only. It makes no GitHub request and cannot authorize or perform a merge.
The snapshot shape is strict JSON with exactly one top-level `comments` array; each item has only
`id` and `body` string fields:

```json
{
  "comments": [
    {
      "id": "comment-123",
      "body": "Session: codex-review · Head: 0123abcd\n\n**APPROVE** (reviewed checks passed)"
    }
  ]
}
```

The requested head must be a 40-character hexadecimal SHA. The reviewer must equal the session
identity exactly. A comment matches only when it has exactly one identity line signed by `<reviewer>`, with the head
as its first eight SHA characters (the format is in [DELIVERY.md](../process/DELIVERY.md) §4), and
a body line starts with one of `APPROVE`, `APPROVE-WITH-RISK`, or `BLOCK` (optionally wrapped in
`**`) followed by a word boundary, `:`, or `|`. Malformed identity lines do not match.
Matching BLOCK comment ids are listed in `data.matchingBlockIds`; the reader does not claim a BLOCK
was answered.

The reader refuses snapshots over 1 MiB, more than 500 comments, ids over 128 printable ASCII
bytes or duplicate ids, and bodies over 64 KiB. Unknown JSON fields and malformed JSON are input
errors. A successful result with an empty `data.verdicts` array means no comment matched both the
requested reviewer and head; it says nothing about merge authorization or whether a merge occurred.

## Proving new tests: `--prove-new-tests`

A test that is green before the change proves nothing (`keel/KEEL_EXEC.md`). `--prove-new-tests` checks that for every new
Rust `#[test]` the counter charges (#1333):

```sh
graphhelm --json keel check --diff origin/main..HEAD --card card.json --body pr-body.md --prove-new-tests   [--prove-target-dir <dir>] [--prove-timeout-secs 900]
```

1. The base and the head are checked out as two detached worktrees under a fresh directory in the
   system temporary directory. The user's checkout is never written. Both worktrees and that
   directory are removed, by exact path, when the command ends.
2. The head's test code is put into the base tree: a changed file under a test path (`tests/`,
   `*_test.rs`, ...) is copied whole; a test inside a production file (an inline `mod tests`) is
   grafted alone, with its module's `use` lines, into a `#[cfg(test)] mod keel_prove_graft` appended
   to the base's copy of that file.
3. Each test runs once per side: `cargo test -p <package> <--lib|--bins|--test <name>> -- <test name>`,
   bounded by `--prove-timeout-secs` (the build included; the process tree is killed on timeout).
   Every run shares one target directory (`--prove-target-dir`, else `CARGO_TARGET_DIR`, else
   `graphhelm-keel-prove-target` in the temporary directory), with a `parent` and a `head`
   subdirectory: each crate builds once per side, and cargo cannot take one checkout's build as
   fresh for the other.

Each test is reported in `data.testProof.proofs` with `name`, `path`, `line`, `parent` and `head`
(`outcome` and the `detail` line that shows it) and `verdict`:

| Parent | Head | Verdict | Signal |
|---|---|---|---|
| failed | passed | `earned` | none |
| did not compile | passed | `unproven` | `keel.test.unproven`; the compiler line is in `parent.detail` |
| passed | passed | `green_on_parent` | `keel.test.green_on_parent` |
| any | failed or did not compile | `red_on_head` | `keel.test.red_on_head` |
| timed out, not found, ignored, not run | | `unproven` | `keel.test.unproven` |

All three signals are warnings; none changes the exit code. A parent compilation failure alone
cannot establish that the production subject is new: an inline graft can omit a sibling test
helper. The reviewer reads `parent.detail` and treats that experiment as unproven. A TypeScript or Python test the diff adds is listed as `unproven`
unless `--prove-command` names how to run one test and write a JUnit report, for example
`--prove-command "npx vitest run {file} -t {name} --reporter=junit --outputFile={report}"`
(pytest: `pytest {file} -k {name} --junitxml={report}`). `{file}`, `{name}` and `{report}` are
replaced (shell-quoted) and the line runs under `sh -c` in each worktree: the parent gets the
head's whole test file and a root `node_modules` is linked into both trees. Only the report
decides, never the exit code or console text: the `<testcase>` whose `name` is exactly the test's
name is `failed` (`<failure>`/`<error>`), `ignored` (`<skipped>`) or `passed`. No report, or no
such testcase, is `not_run`, so a runner that cannot start on the parent never earns the proof. The verdict table above then applies as for Rust. A setup failure (a revision that does
not resolve, a worktree that cannot be added) is input error `GHCLI031_KEEL_CHECK_INPUT`, exit 3.

Cleanup is by exact path. The two worktrees live in `keel-prove-<pid>-<nanos>/parent` and `/head`
under the temporary directory; on every exit the prover runs `git worktree remove --force` on each
of those two paths (also when an add failed halfway) and deletes the directory. It never runs
`git worktree prune`. A run killed before it can clean up (Ctrl-C, a killed terminal) leaves its
records; the next run removes only stale `parent` and `head` records under its own scratch root,
again one exact path at a time, and leaves any record whose directory still exists, since another
run may own it. If manual recovery is necessary, use `git worktree list --porcelain`, confirm that
each missing directory belongs to your interrupted `keel-prove-*` run, and remove only that exact
path with `git worktree remove --force <path>`. Never run `git worktree prune`: it removes every
prunable record, including worktrees owned by other sessions.

The pathogen suite `tools/pathogens/src/keel_prove.rs` runs the prover for real on a two-commit
crate: a tautological test and a test that asserts its own mock are refused as
`keel.test.green_on_parent`, and a real regression test beside the same fix passes.

## Limits

The counts come from a line grammar over the diff, not a parser; the limits are the ones
`keel.rs` and `keel.yaml` name. The scope rule reads paths from the diff headers. It does not
decode git's quoted form for unusual file names, so such a path is a warning to check by hand.
The test prover finds a test's name on the first added `fn` line after its `#[test]`, its crate by
the nearest `Cargo.toml` with a `[package]`, and grafts an inline test by counting braces; a test
it cannot place is `unproven` with the reason, never silently dropped.
The pathogen suite `tools/pathogens/src/keel_scope.rs` holds two specimens the check must refuse:
an edit to a file the card does not list, and an extra test file added outside the card.

## The Stop gate

The `graphhelm` plugin runs `plugins/graphhelm/hooks/keel_stop_hook.py` on the host's `Stop` event.
When the branch changes more than five lines outside docs since its merge base with `main`, or
makes a change that lines do not show (a move out of or between files outside docs, a mode change, a
binary, or a tracked file outside docs with no changed line), the
turn may not end until a card exists at `.graphhelm/keel-card.json` (ignored by git); when the
`graphhelm` CLI is on `PATH`, that card must also pass `keel check` on `<merge-base>..HEAD`. The
hook blocks at most once in a row (`stop_hook_active`) and lets the turn end when it cannot run.

`Stop` fires for the main agent only, so the plugin runs the same hook on `SubagentStop` for a Keel
author (`keel:keel-author`, `graphhelm:keel-author`). No other subagent is matched. A refused author
is sent back once with the reason; the next stop goes through.

The payload's `cwd` may be the parent's checkout, so the gate does not take it for the author's
worktree. It reads `agent_transcript_path` and judges each checkout where an `Edit`, `Write`,
`MultiEdit` or `NotebookEdit` call changed a file outside docs that is part of that checkout's
change. The size counted is that of the whole branch change, as on `Stop`.

File names are read as git prints them: UTF-8 whatever the locale, and with `-z`, so accents, spaces
and quotes neither hide a file nor turn the gate off.

Each failure lets the author finish. That direction is chosen on purpose: a subagent that cannot
finish is worse than a missed check, and review and merge still follow. An exception inside the hook
also writes one line to stderr, `keel gate: <error type>; this stop was not checked`, which the
host's hook log shows only with debug logging on:

| Failure | What happens |
|---|---|
| No `graphhelm` on `PATH` | The check is skipped. A missing card still sends the author back, since that needs no program. |
| `keel check` fails (exit other than 0 or 2, a card it cannot parse included) | The author finishes. |
| `keel check` passes its 60 s limit, a `git` call fails, or the hook raises | The author finishes, with the stderr line. |
| Payload not JSON, `stop_hook_active` or the transcript path absent | The author finishes. |
| Transcript missing, unreadable or over 64 MiB | The author finishes. |
| The hook cannot start, or passes the host's 80 s limit | The author finishes. |

Limits:

- An author that changes files only through a shell command is not seen.
- The host writes the transcript asynchronously, so an edit made just before the stop may not be in
  it yet.
- In a session started with `--agent keel:keel-author`, the host's internal agents (prompt
  suggestions, `/btw`) fire `SubagentStop` under that name too. Not observed.
- The `SubagentStop` telemetry records a child once, so for an author sent back the recorded stop
  time is that of its first stop, not of the one that ended it.
- A host that runs subagents with `SubagentHandback` (Claude Code auto mode) delivers the report
  before `SubagentStop` fires, so its caller may already hold the first report when the gate sends
  the author back. Whether the send-back then reaches the author or changes what the caller gets is
  unobserved. A `PreToolUse` deny on `SubagentHandback` would act earlier; this gate does not use it.
  No real host run of this gate has been observed.
- It ships with the `graphhelm` plugin. The `keel` plugin alone has no Stop gate, for a subagent or
  the main agent. Codex runs no hook from it.
- The transcript line shape is observed on Claude Code, not documented. If it changes, the gate
  finds no edit and the author finishes.

## The edit gate

Before the Stop gate, `plugins/graphhelm/hooks/keel_pretool_hook.py` runs on `PreToolUse` for
`Edit`, `Write` and `MultiEdit`. When the edit targets a file outside docs and the branch's code
change plus the lines the edit writes pass five, the edit is denied until
`.graphhelm/keel-card.json` exists. Writing the card is always allowed; a hook failure allows the edit.

Inside a GraphHelm execution (`GRAPHHELM_EXECUTION_ID` bound), each refusal by the Stop or
PreToolUse lock is also recorded as a `keel.blocked` signal on the bound node
(`plugins/graphhelm/hooks/keel_record.py`), so the Studio's Keel box shows that a step was stopped.
Recording is best effort and never changes the lock's decision.
