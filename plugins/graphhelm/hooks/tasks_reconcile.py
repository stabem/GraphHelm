"""Reconcile finished GitHub PRs with sealed Runtime task records.

Runs on every Stop of a bound lane (`lane_stop_hook.py` -> `graphhelm tasks reconcile`). Besides
recording merges, closes and releases, it heartbeats the lane's open pre-PR claims (#1147): a live
lane needs no reminder to say it is alive, and the Runtime alone decides whether a heartbeat is due
(`validate_heartbeat`: one per 300 s); its refusal is reported, never retried or pre-empted here.

It also runs with no lane at all (#1628): a hidden scheduled task calls it every few minutes as
`--lane graphhelm --adopt-opened`, so the board follows GitHub even when no lane ever stops again.
As `graphhelm` it records merges and closes of every lane's PR, and `--adopt-opened` records the
`task.pr_opened` a lane forgot for an open PR whose `Closes #N` names that lane's open claim (signed
with that lane's own credential file; a lane without one is reported, never impersonated with the
shared token). A PR from another repository is never adopted (#3199): anyone can write `Closes
#N` there. `--log` appends the reply to a file, for `pythonw` which has no console.

A write the Runtime answers with an HTTP error costs that record, not the run (#3027): the reply
lists it under `refused` (kind, taskId, pr, status, code) and the run exits 1 when any is listed.

The CLI embeds this file, so it also works from an installed GraphHelm binary.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import os


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect is never followed: it would carry the bearer token to wherever the answer points."""

    def redirect_request(self, *_):
        return None


def _urlopen(request, timeout):
    return urllib.request.build_opener(_NoRedirect).open(request, timeout=timeout)


# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
MAX_PRS_PER_STOP = 20
# #1632: `--runtime-timeout` for the scheduled board sync, which can wait on a slow Runtime; the
# Stop hook keeps the short defaults (2 s reads, 3 s writes) when it is not given.
RUNTIME_TIMEOUT = None
# #1687: the whole run's deadline (`time.monotonic()`), set by `--run-budget`. Bounding only each
# request let one scheduled run on a slow Runtime last for hours while every later trigger was
# skipped; now every call gets at most what is left, and a spent budget ends the run.
RUN_DEADLINE = None
DEFAULT_RUN_BUDGET = 240.0


def left(default):
    """The wait one call may take: `default`, never past the run's deadline. A spent budget raises."""
    if RUN_DEADLINE is None:
        return default
    remaining = RUN_DEADLINE - time.monotonic()
    if remaining <= 0:
        raise TimeoutError("run budget exhausted; the records read so far are kept for the next run")
    return min(default, remaining)


def runtime_timeout(default):
    return left(RUNTIME_TIMEOUT if RUNTIME_TIMEOUT is not None else default)


def cursor_path(token_file, lane):
    path = Path(token_file)
    return path.with_name(f"{path.stem}.reconcile.{lane or 'shared'}.cursor")


def rotate(pending, cursor):
    """#1544: the backlog in a stable order, starting after the last PR the previous Stop checked,
    so a window of unreadable or still-open PRs cannot hide the newer ones behind it."""
    pending = sorted(pending)
    after = [pr for pr in pending if pr > cursor]
    return after + [pr for pr in pending if pr <= cursor]


def read_cursor(path):
    try:
        value = int(path.read_text(encoding="utf-8").strip())
    except (OSError, ValueError):
        return 0
    return value if value > 0 else 0


def write_cursor(path, value):
    try:
        path.write_text(str(value), encoding="utf-8")
    except OSError:
        pass  # local state only: a lost cursor restarts the rotation, it never blocks a Stop


def get(url, token, lane=None):
    headers = {"Authorization": "Bearer " + token}
    if lane is not None:
        headers["X-GraphHelm-Actor"] = lane
    request = urllib.request.Request(url, headers=headers)
    with _urlopen(request, timeout=runtime_timeout(2)) as reply:
        return json.load(reply)["data"]


RECORDS_SCHEMA = "graphhelm-reconcile-records/2"
# #1687 review: the cache keeps only the identifiers reconcile() reads, never a task document.
CACHED_FIELDS = ("taskId", "lane", "pr", "repo", "claimSequence")


def records_cache_path(token_file, base, execution):
    """#1687: the task-record identifiers of one execution on one Runtime, kept beside the token."""
    path = Path(token_file)
    key = hashlib.sha256(f"{base.rstrip('/')}\n{execution}".encode()).hexdigest()[:16]
    return path.with_name(f"{path.stem}.reconcile.records.{key}.json")


def cached_form(record):
    """What the cache keeps of one verified record, and what records() returns when it caches."""
    kind, document, event = record
    return (kind, {field: document[field] for field in CACHED_FIELDS if field in document},
            {"sequence": event.get("sequence"), "actor": {"id": event.get("actor", {}).get("id")}})


def load_records(cache, base, execution):
    """The records a previous run verified, the sequence it read up to and the `eventHash` of that
    event. Nothing when absent, unreadable, or written for another Runtime or execution."""
    if cache is None:
        return 0, [], None
    try:
        stored = json.loads(Path(cache).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0, [], None
    if (not isinstance(stored, dict) or stored.get("schema") != RECORDS_SCHEMA
            or stored.get("base") != base or stored.get("execution") != execution
            or type(stored.get("after")) is not int or stored["after"] < 1
            or not isinstance(stored.get("anchor"), str) or not isinstance(stored.get("records"), list)):
        return 0, [], None
    return stored["after"], [tuple(item) for item in stored["records"]], stored["anchor"]


def save_records(cache, base, execution, after, anchor, found):
    """Atomic, and created owner-only like the session hook's private files: the temporary is
    opened O_EXCL with mode 0600 (on Windows it inherits the token directory's ACL)."""
    if cache is None or not isinstance(anchor, str):
        return
    path = Path(cache)
    temporary = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    body = json.dumps({"schema": RECORDS_SCHEMA, "base": base, "execution": execution, "after": after,
                       "anchor": anchor, "records": [list(item) for item in found]}).encode("utf-8")
    try:
        temporary.unlink(missing_ok=True)
        descriptor = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600)
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(body)
        os.replace(temporary, path)
    except OSError:
        temporary.unlink(missing_ok=True)  # local state only: a lost cache means a full read, never a failure


def records(base, token, execution, lane=None, cache=None):
    """Every verified task record of the execution, oldest first. #1687: with `cache`, the journal
    is read only past the sequence the last run reached and each sealed record is opened once; the
    cache advances page by page, so a run its budget stops still leaves progress for the next.

    The cache is believed only while the journal still holds, at the cached sequence, the event
    whose `eventHash` was cached. Events are hash-chained (`previousHash`), so that one match
    vouches for every cached record before it, each of which had its sealed digest checked when it
    was read. A replaced or rewritten store fails the match and is read again from 0. With a cache,
    records carry only `CACHED_FIELDS`, fresh or cached alike."""
    path = f"{base}/v1/executions/{urllib.parse.quote(execution, safe='')}"
    open_record = record_opener(path, token, lane)
    after, found, anchor = load_records(cache, base, execution)
    if after:
        probe = get(f"{path}/events?after={after - 1}&limit=1", token, lane)["events"]
        if not probe or probe[0].get("sequence") != after or probe[0].get("eventHash") != anchor:
            after, found, anchor = 0, [], None
    while True:
        page = get(f"{path}/events?after={after}&limit=512", token, lane)
        batch = page["events"]
        if not batch:
            if after < page["head"]:
                raise ValueError("incomplete event page")
            break
        events = []
        for event in batch:
            kind = event.get("kind", {})
            detail = kind.get("data", {})
            if kind.get("type") == "signal_recorded" and detail.get("kind") in (
                    "task.claimed", "task.released", "task.pr_opened", "task.merged", "task.closed"):
                refs = event.get("evidenceRefs", [])
                if len(refs) == 1:
                    events.append((event, detail, refs[0]["evidenceId"]))
        last = batch[-1]["sequence"]
        if last <= after:
            raise ValueError("event cursor did not advance")
        with ThreadPoolExecutor(max_workers=4) as pool:
            opened = list(pool.map(open_record, events))
        found.extend(opened if cache is None else map(cached_form, opened))
        after = last
        save_records(cache, base, execution, after, batch[-1].get("eventHash"), found)
        if after >= page["head"]:
            break
    return found


def record_opener(path, token, lane):
    def open_record(item):
        event, detail, evidence_id = item
        evidence = get(f"{path}/evidence/{urllib.parse.quote(evidence_id, safe='')}", token, lane)
        content = evidence["content"]
        digest = hashlib.sha256(content.encode()).hexdigest()
        if digest != detail.get("envelopeSha256") or digest != evidence.get("contentSha256"):
            raise ValueError("task evidence digest mismatch")
        envelope = json.loads(content)
        if envelope.get("type") != detail["kind"] or envelope.get("source", {}).get("id") != event.get("actor", {}).get("id"):
            raise ValueError("task evidence actor mismatch")
        document = json.loads(envelope["description"])
        if document.get("schema") != "graphhelm-task-event-v1":
            raise ValueError("invalid task document")
        if detail["kind"] in ("task.merged", "task.closed"):
            refs = envelope.get("evidence", [])
            if len(refs) == 1:
                match = re.fullmatch(r"https://github\.com/([^/]+/[^/]+)/pull/([1-9][0-9]*)", refs[0])
                if match and int(match.group(2)) == document.get("pr"):
                    document["repo"] = match.group(1)
        elif detail["kind"] == "task.released":
            refs = envelope.get("evidence", [])
            if len(refs) == 1:
                match = re.fullmatch(r"https://github\.com/([^/]+/[^/]+)/issues/([1-9][0-9]*)", refs[0])
                if match and f"issue-{match.group(2)}" == document.get("taskId"):
                    document["repo"] = match.group(1)
        # Only what a reader of the records uses is kept, so a cached record equals a fresh one.
        return detail["kind"], document, {"sequence": event.get("sequence"),
                                          "actor": {"id": event.get("actor", {}).get("id")}}
    return open_record


def github(pr, repo):
    result = subprocess.run(["gh", "pr", "view", str(pr), "--repo", repo,
                             "--json", "state,mergeCommit,mergedAt,closingIssuesReferences,body"],
                            capture_output=True, text=True, encoding="utf-8", timeout=left(3), check=True, creationflags=NO_WINDOW)
    return json.loads(result.stdout)


def github_issue(issue, repo):
    result = subprocess.run(["gh", "issue", "view", str(issue), "--repo", repo,
                             "--json", "state,assignees"], capture_output=True, text=True,
                            encoding="utf-8", timeout=left(3), check=True, creationflags=NO_WINDOW)
    return json.loads(result.stdout)


def post(base, token, execution, pr, task_id, repo, sha, closes):
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    doc = {"schema": "graphhelm-task-event-v1", "taskId": task_id,
           "revision": 5, "at": now, "pr": pr, "mergeSha": sha,
           "closes": closes, "merger": "graphhelm"}
    content = json.dumps({k: v for k, v in doc.items() if k != "at"}, sort_keys=True, separators=(",", ":"))
    digest = hashlib.sha256(("graphhelm\nmerged\n" + content).encode()).hexdigest()[:16]
    signal_id = f"graphhelm-{task_id}-merged-{digest}"
    signal = {"id": signal_id, "type": "task.merged", "source": {"type": "user", "id": "graphhelm"},
              "severity": "low", "emittedAt": now,
              "evidence": [f"https://github.com/{repo}/pull/{pr}"],
              "description": json.dumps(doc, separators=(",", ":"))}
    url = f"{base}/v1/executions/{urllib.parse.quote(execution, safe='')}/signal"
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json",
               "Idempotency-Key": signal_id, "X-GraphHelm-Actor": "graphhelm",
               "X-GraphHelm-Actor-Type": "agent"}
    request = urllib.request.Request(url, data=json.dumps({"signal": signal}).encode(), headers=headers, method="POST")
    with _urlopen(request, timeout=runtime_timeout(3)) as reply:
        answer = json.load(reply)
    if answer.get("ok") is not True:
        raise ValueError("Runtime refused task.merged")


def github_open_prs(repo):
    """#1628: the repository's open PRs: head, the issues the body closes, and whether it is a fork's."""
    result = subprocess.run(["gh", "pr", "list", "--repo", repo, "--state", "open", "--limit", "200",
                             "--json", "number,headRefOid,closingIssuesReferences,isCrossRepository"],
                            capture_output=True, text=True, encoding="utf-8", timeout=10, check=True, creationflags=NO_WINDOW)
    return json.loads(result.stdout)


def lane_credential(token_file, lane):
    """The lane's own credential beside --token-file, or None. Never the shared token: a record in
    a lane's name is written only with that lane's credential (#1148)."""
    path = Path(token_file)
    stem = path.name
    for suffix in (".agent.token", ".token"):
        if stem.endswith(suffix):
            stem = stem[: -len(suffix)]
            break
    try:
        value = path.with_name(f"{stem}.agent.{lane}.token").read_text(encoding="utf-8").strip()
    except OSError:
        return None
    return value if value and "\n" not in value else None


def adopt_opened(base, token_file, execution, repo, unopened, prs, report=None):
    """#1628: for each open claim with no `task.pr_opened` (`unopened`: taskId -> lane), the open PR
    whose `Closes #N` names its issue is recorded as opened, as the claim's lane. #3199: only a PR
    that gh says comes from a branch of this repository, since lanes push nowhere else. Returns
    {"opened": [pr...], "refused": [{"pr", "taskId", "message"}...]}."""
    out = {"opened": [], "refused": []}
    for pr in sorted(prs, key=lambda item: item.get("number", 0)):
        if pr.get("isCrossRepository") is not False:
            continue
        number, sha = pr.get("number"), pr.get("headRefOid")
        if type(number) is not int or number < 1 or not isinstance(sha, str) or not re.fullmatch(r"[0-9a-f]{40}", sha):
            continue
        for issue in pr.get("closingIssuesReferences") or []:
            if issue.get("repository", {}).get("nameWithOwner", repo) != repo:
                continue
            task_id = f"issue-{issue.get('number')}"
            lane = unopened.pop(task_id, None)
            if lane is None:
                continue
            credential = lane_credential(token_file, lane)
            if credential is None:
                out["refused"].append({"pr": number, "taskId": task_id,
                                       "message": f"no credential for {lane}; the lane records it"})
                continue
            try:
                post_end(base, credential, execution, "pr_opened", task_id, repo, lane,
                         {"pr": number, "headSha": sha, "journeys": [], "lane": lane, "repo": repo})
                out["opened"].append(number)
            except (OSError, ValueError, KeyError) as error:
                out["refused"].append({"pr": number, "taskId": task_id, "message": f"{type(error).__name__}: {error}"})
                note_refusal(report, "pr_opened", task_id, error, number)
    return out


def head(base, token, execution, lane=None):
    """The execution's event head: the state a heartbeat observed, and so its revision."""
    path = f"{base}/v1/executions/{urllib.parse.quote(execution, safe='')}"
    value = get(f"{path}/events?after=0&limit=1", token, lane)["head"]
    if type(value) is not int or value < 1:
        raise ValueError("invalid event head")
    return value


def post_end(base, token, execution, kind, task_id, repo, lane, fields, revision=None):
    """POST one `task.<kind>` record as the lane. Returns the Runtime's reply for a `heartbeat`
    (refusal included: the Runtime owns that rule); every other kind raises on refusal."""
    now = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if revision is None:
        revision = 6 if kind == "closed" else 2
    doc = {"schema": "graphhelm-task-event-v1", "taskId": task_id,
           "revision": revision, "at": now, **fields}
    content = json.dumps({k: v for k, v in doc.items() if k != "at"}, sort_keys=True, separators=(",", ":"))
    digest = hashlib.sha256((lane + "\n" + kind + "\n" + content).encode()).hexdigest()[:16]
    signal_id = f"{lane}-{task_id}-{kind}-{digest}"
    if len(signal_id) > 64:
        signal_id = f"{signal_id[:47]}-{digest}"
    issue = int(task_id.removeprefix("issue-"))
    evidence = (f"https://github.com/{repo}/pull/{fields['pr']}" if kind == "closed"
                else f"https://github.com/{repo}/issues/{issue}")
    signal = {"id": signal_id, "type": "task." + kind,
              "source": {"type": "user", "id": lane}, "severity": "low",
              "emittedAt": now, "evidence": [evidence],
              "description": json.dumps(doc, separators=(",", ":"))}
    url = f"{base}/v1/executions/{urllib.parse.quote(execution, safe='')}/signal"
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json",
               "Idempotency-Key": signal_id, "X-GraphHelm-Actor": lane,
               "X-GraphHelm-Actor-Type": "agent"}
    request = urllib.request.Request(url, data=json.dumps({"signal": signal}).encode(),
                                     headers=headers, method="POST")
    try:
        with _urlopen(request, timeout=runtime_timeout(3)) as reply:
            answer = json.load(reply)
    except urllib.error.HTTPError as error:
        if kind != "heartbeat" or 300 <= error.code < 400:
            raise
        answer = json.loads(error.read() or b"{}")
    if kind == "heartbeat":
        return answer
    if answer.get("ok") is not True:
        raise ValueError("Runtime refused task." + kind)


def post_closed(base, token, execution, task_id, repo, lane, fields):
    """#1544: record a close this lane only observed on GitHub as `observed: true`. A Runtime older
    than the field refuses it as an invalid signal (HTTP 400); the close is then recorded without
    it, as before, so a plugin update never stops a lane from reconciling against an older Runtime."""
    try:
        post_end(base, token, execution, "closed", task_id, repo, lane, {**fields, "observed": True})
    except urllib.error.HTTPError as error:
        if error.code != 400:
            raise ValueError(f"Runtime refused task.closed: HTTP {error.code}") from error
        post_end(base, token, execution, "closed", task_id, repo, lane, fields)


def diagnostic_code(http):
    """The first diagnostic code of a refusal's JSON body, or None when the body carries none."""
    try:
        diagnostics = json.loads(http.read(65536) or b"{}").get("diagnostics", [])
    except (OSError, ValueError, AttributeError):
        return None
    for item in diagnostics if isinstance(diagnostics, list) else []:
        if isinstance(item, dict) and isinstance(item.get("code"), str):
            return item["code"][:64]
    return None


def http_error(error):
    """The HTTPError behind `error` (itself, or the cause `post_closed` wraps), else None."""
    http = error if isinstance(error, urllib.error.HTTPError) else error.__cause__
    return http if isinstance(http, urllib.error.HTTPError) else None


def refused_record(kind, task_id, error, pr=None):
    """The report of one write the Runtime refused: record kind, task id, PR, HTTP status (None
    when the refusal came inside a 200 reply) and the first diagnostic code of the body. Never
    carries the body text, a header or a token."""
    http = http_error(error)
    entry = {"kind": kind, "taskId": task_id, "status": http.code if http else None,
             "code": diagnostic_code(http) if http else None}
    if pr is not None:
        entry["pr"] = pr
    return entry


def note_refusal(report, kind, task_id, error, pr=None):
    """Adds the write `error` stands for to the run's `report` list when it is an HTTP refusal."""
    if report is not None and http_error(error) is not None:
        report.append(refused_record(kind, task_id, error, pr=pr))


def heartbeat(base, token, credential, execution, task_id, repo, lane):
    """One `task.heartbeat` for an open claim. Returns None when it landed (or was already
    recorded), else the Runtime's refusal message: the cooldown lives there, not here.
    The head uses the configured read binding and lane; the record uses the lane's credential."""
    answer = post_end(base, credential, execution, "heartbeat", task_id, repo, lane, {"lane": lane},
                      revision=head(base, token, execution, lane))
    if answer.get("ok") is True:
        return None
    errors = [d for d in answer.get("diagnostics", []) if isinstance(d, dict) and d.get("severity") == "error"]
    codes = {d.get("code") for d in errors}
    if codes == {"GHE003_IDEMPOTENCY_CONFLICT"}:
        return None
    return "; ".join(f"{d.get('code')}: {d.get('message')}" for d in errors) or "Runtime refused task.heartbeat"


def reconcile(args):
    parsed = urllib.parse.urlsplit(args.url)
    if parsed.scheme != "http" or parsed.hostname not in ("127.0.0.1", "localhost", "::1"):
        raise ValueError("agent token may only be sent to loopback Runtime")
    token = Path(args.token_file).read_text(encoding="utf-8").strip()
    if not token or "\n" in token:
        raise ValueError("invalid agent token")
    # #1148: reads use the configured read binding; a task.* record uses the credential
    # of the actor it names (`graphhelm` for merged, the lane for closed/released), read beside
    # --token-file at <events>.agent.<actor>.token, never the shared token.
    credentials = {}

    def credential(actor):
        if actor not in credentials:
            path = Path(args.token_file)
            stem = path.name
            for suffix in (".agent.token", ".token"):
                if stem.endswith(suffix):
                    stem = stem[: -len(suffix)]
                    break
            path = path.with_name(f"{stem}.agent.{actor}.token")
            try:
                value = path.read_text(encoding="utf-8").strip()
            except OSError:
                value = ""
            if not value or "\n" in value:
                # Rollout: a Runtime without --require-lane-credential still accepts the shared token.
                print(f"tasks reconcile: no credential for {actor} at {path}; sending the shared agent token; "
                      f"mint it with: graphhelm tasks credential --lane {actor} --execution {args.execution} "
                      f"--token-file <events.token>", file=sys.stderr)
                value = token
            credentials[actor] = value
        return credentials[actor]
    opened = {}
    finished = set()
    claims = {}
    releases = {}
    # #1628: every lane's claims, for --adopt-opened: taskId -> [(sequence, lane)], released
    # sequences, and the tasks that already have a PR.
    all_claims, all_released, with_pr = {}, set(), set()
    cache = records_cache_path(args.token_file, args.url.rstrip("/"), args.execution)
    for kind, doc, event in records(args.url.rstrip("/"), token, args.execution, args.lane, cache=cache):
        task_id = doc.get("taskId")
        lane = doc.get("lane")
        if doc.get("repo", args.repo) == args.repo and re.fullmatch(r"issue-[1-9][0-9]*", str(task_id)):
            if kind == "task.claimed" and doc.get("repo") == args.repo and isinstance(lane, str):
                all_claims.setdefault(task_id, []).append((event.get("sequence"), lane))
            elif kind == "task.released":
                all_released.add(doc.get("claimSequence"))
            elif kind == "task.pr_opened":
                with_pr.add(task_id)
        if kind == "task.claimed" and lane == args.lane and doc.get("repo") == args.repo and re.fullmatch(r"issue-[1-9][0-9]*", str(task_id)):
            claims.setdefault(task_id, []).append(event["sequence"])
        elif kind == "task.released" and lane == args.lane and doc.get("repo") == args.repo and re.fullmatch(r"issue-[1-9][0-9]*", str(task_id)):
            releases.setdefault(task_id, set()).add(doc.get("claimSequence"))
        pr = doc.get("pr")
        if type(pr) is not int or pr < 1:
            continue
        if kind in ("task.merged", "task.closed"):
            finished.add((doc.get("repo"), pr))
        elif kind == "task.pr_opened" and doc.get("repo") == args.repo and re.fullmatch(r"issue-[1-9][0-9]*", str(task_id)):
            # #1520: every lane's open PR is reconciled, not only the stopping lane's: a PR whose
            # lane stopped, was retired or never stops again would otherwise stay open forever.
            opened[pr] = (doc["taskId"], args.repo)
            if task_id in claims:
                for sequence in claims[task_id]:
                    if sequence not in releases.get(task_id, set()):
                        releases.setdefault(task_id, set()).add(sequence)
                        break
    done = []
    closed = []
    unreadable = []
    refused = []
    cursor_file = cursor_path(args.token_file, args.lane)
    pending = [pr for pr, (_, repo) in opened.items() if (repo, pr) not in finished]
    # #1520/#1544: at most MAX_PRS_PER_STOP unfinished PRs per Stop, rotating through the backlog
    # from a cursor kept beside the token, so every PR is reached; one unreadable PR is reported,
    # never fatal to the rest.
    batch = rotate(pending, read_cursor(cursor_file))[:MAX_PRS_PER_STOP]
    if batch:
        write_cursor(cursor_file, batch[-1])
    for pr in batch:
        task_id, repo = opened[pr]
        try:
            result = github(pr, repo)
        except (OSError, ValueError, subprocess.SubprocessError):
            unreadable.append(pr)
            continue
        commit = result.get("mergeCommit") or {}
        sha = commit.get("oid")
        if result.get("state") == "CLOSED" and not result.get("mergedAt"):
            body = result.get("body") or ""
            match = re.search(r"(?i)\bsuperseded\s+by\s+(?:PR\s+)?(?:https://github\.com/[^\s]+/pull/)?#?([1-9][0-9]*)\b", body)
            by = int(match.group(1)) if match else pr
            if args.lane is None:
                continue
            try:
                post_closed(args.url.rstrip("/"), credential(args.lane), args.execution, task_id, repo,
                            args.lane, {"pr": pr, "reason": "superseded" if match else "abandoned", "by": by})
            except (urllib.error.HTTPError, ValueError) as error:
                refused.append(refused_record("closed", task_id, error, pr=pr))
                continue
            closed.append(pr)
            continue
        if result.get("state") != "MERGED":
            continue
        if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-fA-F]{40}", sha):
            raise ValueError(f"PR {pr} has no confirmed merge commit")
        closes = [issue["number"] for issue in result.get("closingIssuesReferences") or []
                  if issue.get("repository", {}).get("nameWithOwner", repo) == repo]
        try:
            post(args.url.rstrip("/"), credential("graphhelm"), args.execution, pr, task_id, repo, sha, closes)
        except urllib.error.HTTPError as error:
            refused.append(refused_record("merged", task_id, error, pr=pr))
            continue
        done.append(pr)
    released = []
    beats = {"sent": [], "refused": []}
    for task_id, sequences in claims.items():
        latest_release = max((sequence for sequence in releases.get(task_id, set())
                              if type(sequence) is int), default=0)
        outstanding = [sequence for sequence in sequences if sequence > latest_release]
        if not outstanding:
            continue
        issue = int(task_id.removeprefix("issue-"))
        result = github_issue(issue, args.repo)
        assignees = result.get("assignees") or []
        reassigned = bool(assignees) and args.lane not in [person.get("login") for person in assignees]
        if result.get("state") != "CLOSED" and not reassigned:
            # The claim stays open and this lane is alive (it is stopping a turn): heartbeat it.
            refusal = heartbeat(args.url.rstrip("/"), token, credential(args.lane), args.execution, task_id, args.repo, args.lane)
            if refusal is None:
                beats["sent"].append(issue)
            else:
                beats["refused"].append({"issue": issue, "message": refusal})
            continue
        try:
            post_end(args.url.rstrip("/"), credential(args.lane), args.execution, "released", task_id, args.repo,
                     args.lane, {"lane": args.lane, "claimSequence": outstanding[-1],
                                 "reason": "Issue closed" if result.get("state") == "CLOSED" else "Issue reassigned"})
        except urllib.error.HTTPError as error:
            refused.append(refused_record("released", task_id, error))
            continue
        released.append(issue)
    # #1193: every open pre-PR claim the Runtime's tasks fold reads as past its lease is released
    # as graphhelm, whichever lane holds it; the claim's lane is told by `releasedBy`.
    base = args.url.rstrip("/")
    try:
        view = get(f"{base}/v1/executions/{urllib.parse.quote(args.execution, safe='')}/tasks", token, args.lane)
    except (OSError, ValueError, KeyError):
        view = None
    # #1556: a closed issue ends every lease still open on it, whichever lane holds it and however
    # old (a lane's own release reaches only its latest claim). Before the lapse sweep, so a lease
    # that is both overdue and on a closed issue is released once, for the closed issue.
    done += record_unrecorded_merges(view, base, credential, args.execution, args.repo,
                                     skip=set(batch), refused=refused)
    ended = release_closed_issues(view, base, credential, args.execution, args.repo, report=refused)
    lapsed = release_overdue(view, base, credential, args.execution, args.repo,
                             skip={(item["lane"], item["claimSequence"]) for item in ended["released"]},
                             report=refused)
    reply = {}
    if getattr(args, "adopt_opened", False):
        unopened = {}
        for task_id, items in all_claims.items():
            live = [(sequence, lane) for sequence, lane in items if sequence not in all_released]
            if live and task_id not in with_pr:
                unopened[task_id] = live[-1][1]
        try:
            prs = github_open_prs(args.repo) if unopened else []
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            prs = []
            reply["adoptError"] = f"{type(error).__name__}: {error}"
        reply["adopted"] = adopt_opened(base, args.token_file, args.execution, args.repo, unopened, prs,
                                        report=refused)
    if refused:
        reply["refused"] = refused
    return {**reply, "merged": done, "closed": closed, "released": released, "heartbeat": beats,
            "closedIssues": ended, "lapsed": lapsed, "stalled": stalled(view), "inspected": len(opened),
            "unreadable": unreadable}


def record_unrecorded_merges(view, base, credential, execution, repo, lookup=None, skip=frozenset(), refused=None):
    """#2701: a task the tasks route shows with no merge sha, whose PR GitHub reports MERGED, gets
    its `task.merged` recorded as graphhelm. The pr_opened-driven pass above never reaches a task
    that has no readable `task.pr_opened`, so its BLOCK/review step stayed ready for days. `skip`
    holds the PRs this run already read; an HTTP refusal of the write is appended to `refused`. At most MAX_PRS_PER_STOP PRs are read per run; an
    unreadable one is left for the next run. Returns the PR numbers recorded."""
    lookup = lookup or (lambda pr, name: github(pr, name))
    tasks = view.get("tasks") if isinstance(view, dict) else None
    if not isinstance(tasks, list):
        return []
    recorded, read = [], 0
    for item in tasks:
        if not isinstance(item, dict) or item.get("mergeSha"):
            continue
        pr, task_id = item.get("pr"), item.get("taskId")
        if (type(pr) is not int or pr < 1 or pr in skip
                or not re.fullmatch(r"issue-[1-9][0-9]*", str(task_id))):
            continue
        if read >= MAX_PRS_PER_STOP:
            break
        read += 1
        try:
            result = lookup(pr, repo)
            if result.get("state") != "MERGED":
                continue
            sha = (result.get("mergeCommit") or {}).get("oid")
            if not isinstance(sha, str) or not re.fullmatch(r"[0-9a-fA-F]{40}", sha):
                continue
            closes = [issue["number"] for issue in result.get("closingIssuesReferences") or []
                      if issue.get("repository", {}).get("nameWithOwner", repo) == repo]
            post(base, credential("graphhelm"), execution, pr, task_id, repo, sha, closes)
            recorded.append(pr)
        except urllib.error.HTTPError as error:
            note_refusal(refused, "merged", task_id, error, pr)
        except (OSError, ValueError, KeyError, subprocess.SubprocessError):
            continue
    return recorded


def stalled(view):
    """#1235: the open PRs the tasks route reports idle past its stall budget, each with the lane
    that owes the next step. Recorded with the reconcile reply (`tasks.reconciled`), so a BLOCK
    behind a dead fixer is on the log for the Studio and the coordinator, not silent. An older
    Runtime without `stalls` yields an empty list."""
    stalls = view.get("stalls") if isinstance(view, dict) else None
    if not isinstance(stalls, list):
        return []
    keep = ("taskId", "pr", "reason", "owner", "idleSince", "idleSeconds")
    return [{key: item.get(key) for key in keep} for item in stalls if isinstance(item, dict)]


def release_closed_issues(view, base, credential, execution, repo, lookup=None, report=None):
    """#1556: releases, as graphhelm, every lease the tasks route reports on an issue GitHub says
    is CLOSED, any lane, each naming its own claim sequence, with the reason recorded. The Runtime
    admits a graphhelm release of any still-open claim it names; a lane's own release stays
    latest-only. GitHub is read once per issue; an unreadable issue is reported, never guessed."""
    lookup = lookup or github_issue
    out = {"released": [], "refused": []}
    leases = view.get("leases") if isinstance(view, dict) else None
    if not isinstance(leases, list):
        return out
    states = {}
    for lease in leases:
        if not isinstance(lease, dict):
            continue
        lane, task_id, sequence = lease.get("lane"), lease.get("taskId"), lease.get("claimSequence")
        if not (isinstance(lane, str) and lane != "graphhelm" and isinstance(task_id, str)
                and re.fullmatch(r"issue-[1-9][0-9]*", task_id) and type(sequence) is int and sequence > 0):
            continue
        issue = int(task_id.removeprefix("issue-"))
        entry = {"taskId": task_id, "lane": lane, "claimSequence": sequence}
        if issue not in states:
            try:
                states[issue] = lookup(issue, repo).get("state")
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                states[issue] = None
                out["refused"].append({**entry, "message": f"issue unreadable: {type(error).__name__}"})
                continue
        if states[issue] != "CLOSED":
            continue
        try:
            post_end(base, credential("graphhelm"), execution, "released", task_id, repo, "graphhelm",
                     {"lane": lane, "claimSequence": sequence, "releasedBy": "graphhelm",
                      "reason": f"issue #{issue} closed on GitHub"})
            out["released"].append(entry)
        except (OSError, ValueError, KeyError) as error:
            out["refused"].append({**entry, "message": f"{type(error).__name__}: {error}"})
            note_refusal(report, "released", task_id, error)
    return out


def release_overdue(view, base, credential, execution, repo, skip=frozenset(), report=None):
    """Releases, as graphhelm, each lease the tasks route reports overdue (#1193). Returns
    {"released": [...], "refused": [...]}; a route that does not serve leases (older Runtime)
    or could not be read yields empty lists, never an error, so the rest of the reconcile stands."""
    out = {"released": [], "refused": []}
    leases = view.get("leases") if isinstance(view, dict) else None
    if not isinstance(leases, list):
        return out
    for lease in leases:
        if not isinstance(lease, dict) or lease.get("overdue") is not True:
            continue
        lane, task_id, sequence = lease.get("lane"), lease.get("taskId"), lease.get("claimSequence")
        if not (isinstance(lane, str) and isinstance(task_id, str) and type(sequence) is int and sequence > 0):
            continue
        if (lane, sequence) in skip:
            continue
        entry = {"taskId": task_id, "lane": lane, "claimSequence": sequence}
        try:
            post_end(base, credential("graphhelm"), execution, "released", task_id, repo, "graphhelm",
                     {"lane": lane, "claimSequence": sequence, "releasedBy": "graphhelm",
                      "reason": f"lease of {lease.get('leaseSeconds')} s lapsed at {lease.get('expiresAt')} without a heartbeat"})
            out["released"].append(entry)
        except (OSError, ValueError, KeyError) as error:
            out["refused"].append({**entry, "message": f"{type(error).__name__}: {error}"})
            note_refusal(report, "released", task_id, error)
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--execution", required=True)
    parser.add_argument("--url", required=True)
    parser.add_argument("--token-file", required=True)
    parser.add_argument("--lane")
    parser.add_argument("--repo", required=True)
    parser.add_argument("--adopt-opened", action="store_true",
                        help="#1628: record pr_opened for an open claim whose issue an open PR closes")
    parser.add_argument("--log", help="#1628: append the reply (or the error) to this file, for pythonw")
    parser.add_argument("--runtime-timeout", type=float,
                        help="#1632: seconds each Runtime request may take (default 2 for reads, 3 for writes)")
    parser.add_argument("--run-budget", type=float, default=DEFAULT_RUN_BUDGET,
                        help="#1687: seconds the whole run may take; every call gets at most what is "
                             "left and a spent budget ends the run (0: no bound)")
    args = parser.parse_args()
    global RUNTIME_TIMEOUT, RUN_DEADLINE
    RUNTIME_TIMEOUT = args.runtime_timeout
    RUN_DEADLINE = time.monotonic() + args.run_budget if args.run_budget > 0 else None

    def emit(line, stream):
        if args.log:
            stamp = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            try:
                with open(args.log, "a", encoding="utf-8") as log:
                    log.write(f"{stamp} {line}\n")
            except OSError:
                pass
        if stream is not None:
            print(line, file=stream)
    try:
        # #1687: first, so a run the scheduler kills still leaves a start line with no end line.
        emit(f"tasks reconcile: start (runtime-timeout {args.runtime_timeout}, "
             f"run-budget {args.run_budget:g})", None)
        reply = reconcile(args)
        emit(json.dumps(reply), sys.stdout)
        if reply.get("refused"):
            names = ", ".join(f"{item['kind']} {item['taskId']} PR {item.get('pr', '-')} HTTP {item['status']}"
                              for item in reply["refused"])
            emit(f"tasks reconcile: the Runtime refused {len(reply['refused'])} record(s): {names}", sys.stderr)
            return 1  # a scheduler's last result shows it
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        emit(f"tasks reconcile: {error}", sys.stderr)
        return 1
    finally:
        RUN_DEADLINE = None  # the budget is this run's; an importer calling reconcile() is unbounded
    return 0


if __name__ == "__main__":
    sys.exit(main())
