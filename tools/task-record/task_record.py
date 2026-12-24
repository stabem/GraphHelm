#!/usr/bin/env python3
"""Record one `task.*` delivery step on a Runtime execution, as one lane (DELIVERY.md, "Task records").

One command per step, the actor set per command, so lanes that share one MCP registration never
need a per-lane environment or a session relaunch:

    python tools/task-record/task_record.py --lane gh-claude-2 claimed  --issue 355 --branch issue-355-x
    python tools/task-record/task_record.py --lane gh-claude-2 planned  --issue 355 --paths <card scope...> --summary "<one line>"
    python tools/task-record/task_record.py --lane gh-claude-2 released --issue 355 --claim-sequence <claim sequence> --release-reason "<why>"
    python tools/task-record/task_record.py --lane gh-claude-2 pr_opened --issue 355 --pr 357 --head <sha>
    python tools/task-record/task_record.py --lane gh-claude-2 review_assigned --issue 355 --pr 357 --head <sha> --reviewer gh-claude-6
    python tools/task-record/task_record.py --lane gh-claude-6 review_verdict --issue 355 --pr 357 --head <sha> --verdict APPROVE --comment-url <url>
    python tools/task-record/task_record.py --lane gh-claude-6 merged --issue 355 --pr 357 --merge-sha <sha>
    python tools/task-record/task_record.py --lane orchestrator lane_retired --lanes lane-a,lane-b --retired true --reason "<why>" --token-file .graphhelm/events.token
    python tools/task-record/task_record.py --lane gh-claude-2 critic_verdict --issue 355 --round 1 --score 6 --design-ref <path> --reason "<why>"

It POSTs `/v1/executions/<execution>/signal` with the LANE'S OWN credential (#1148):
`<events>.agent.<lane>.token`, resolved beside `--token-file` (the shared `<events>.agent.token`
path, whose value is never sent for a task record), and `X-GraphHelm-Actor: <lane>`. The owner or
the orchestrator mints that file with `graphhelm tasks credential --lane <lane> --execution <exec>
--token-file <events.token>`; the Runtime verifies the lane by recomputing the credential and refuses
a `task.*` record under the shared token or in another lane's name (GHCLI038_ACTOR_MISMATCH).
Standard library only. `--dry-run` prints the request instead of sending it.
"""
import argparse
import base64
import datetime
import hashlib
import json
import re
import subprocess
import sys
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
import os


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    """A redirect is never followed: it would carry the bearer token to wherever the answer points."""

    def redirect_request(self, *_):
        return None


def _urlopen(request, timeout):
    return urllib.request.build_opener(_NoRedirect).open(request, timeout=timeout)

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0

def canonical_proof_json(text):
    """Encode a bounded proof declaration; semantic admission belongs to the Runtime."""
    if not isinstance(text, str):
        raise ValueError("proof JSON must be text")
    try:
        if len(text.encode("utf-8")) > 8192:
            raise ValueError("proof JSON exceeds 8192 UTF-8 bytes")
    except UnicodeError as error:
        raise ValueError("proof JSON contains invalid Unicode") from error

    def object_pairs(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("proof JSON contains a duplicate key")
            result[key] = value
        return result

    def reject_number(value):
        raise ValueError("proof JSON permits integers, not floats or nonfinite numbers")

    try:
        value = json.loads(text, object_pairs_hook=object_pairs,
                           parse_float=reject_number, parse_constant=reject_number)
    except RecursionError as error:
        raise ValueError("proof JSON nesting exceeds the decoder bound") from error
    if not isinstance(value, dict):
        raise ValueError("proof JSON must be an object")
    pending = [(value, 0)]
    while pending:
        item, depth = pending.pop()
        if depth > 32:
            raise ValueError("proof JSON nesting exceeds 32 levels")
        if isinstance(item, dict):
            pending.extend((key, depth + 1) for key in item)
            pending.extend((child, depth + 1) for child in item.values())
        elif isinstance(item, list):
            pending.extend((child, depth + 1) for child in item)
        elif isinstance(item, str):
            try:
                item.encode("utf-8")
            except UnicodeError as error:
                raise ValueError("proof JSON contains invalid Unicode") from error
        elif type(item) is int and not -(1 << 63) <= item < (1 << 64):
            raise ValueError("proof JSON integer is outside the portable 64-bit range")
    encoded = json.dumps(value, sort_keys=True, ensure_ascii=False, allow_nan=False,
                         separators=(",", ":"))
    if len(encoded.encode("utf-8")) > 8192:
        raise ValueError("proof declaration exceeds 8192 UTF-8 bytes")
    return encoded


BENCHMARK_PROOF_SCHEMA = "graphhelm.benchmark-proof/1"
_PROOF_SHA256 = re.compile(r"[0-9a-f]{64}\Z")
_PROOF_COMMIT = re.compile(r"[0-9a-f]{40}(?:[0-9a-f]{24})?\Z")
_PROOF_IDENTIFIER = re.compile(r"[!-~]{1,128}\Z", re.ASCII)
_PROOF_PORTABLE = re.compile(r"[A-Za-z0-9][A-Za-z0-9._-]{0,127}\Z", re.ASCII)
_PROOF_AT = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\Z")
_PROOF_KEYS = frozenset({
    "schema", "executionId", "projectId", "repo", "taskId", "lane", "at", "runId",
    "harnessCommit", "arms", "frozenDigest", "artifacts", "verdict", "limitations",
    "deviations", "predecessor",
})


def _proof_text(value, name, maximum, *, identifier=False):
    if not isinstance(value, str) or not value or len(value) > maximum:
        raise ValueError(f"proof {name} must be nonempty text of at most {maximum} characters")
    if any(ord(char) < 0x20 or 0x7f <= ord(char) <= 0x9f for char in value):
        raise ValueError(f"proof {name} contains control characters")
    if identifier and (not _PROOF_IDENTIFIER.fullmatch(value)
                       or any(char in value for char in ("/", "\\", ":"))):
        raise ValueError(f"proof {name} must be an ASCII portable identifier")
    return value


def _valid_proof_repo(value):
    if not isinstance(value, str) or len(value) > 140 or value.count("/") != 1:
        return False
    owner, name = value.split("/")
    if not 1 <= len(owner) <= 39 or not owner[0].isalnum() or not all(
            char.isascii() and (char.isalnum() or char == "-") for char in owner):
        return False
    if not 1 <= len(name) <= 100 or not all(
            char.isascii() and (char.isalnum() or char in "_.-") for char in name):
        return False
    return name.strip(".") != ""


def validate_benchmark_proof(text, expected_bindings=None):
    """Validate and hash one immutable benchmark declaration without performing I/O.

    ``expected_bindings`` is the caller's trusted execution/project/task/lane context.  The
    emission time is part of the returned record but deliberately excluded from its identity.
    """
    canonical = canonical_proof_json(text)
    document = json.loads(canonical)
    if set(document) != _PROOF_KEYS:
        unknown = sorted(set(document) - _PROOF_KEYS)
        missing = sorted(_PROOF_KEYS - set(document))
        raise ValueError(f"proof fields do not match schema (unknown={unknown}, missing={missing})")
    if document["schema"] != BENCHMARK_PROOF_SCHEMA:
        raise ValueError("proof schema must be graphhelm.benchmark-proof/1")
    for field in ("executionId", "projectId", "taskId", "lane"):
        _proof_text(document[field], field, 128, identifier=True)
    if not _valid_proof_repo(document["repo"]):
        raise ValueError("proof repo must be a valid owner/name repository")
    if (not isinstance(document["at"], str) or not _PROOF_AT.fullmatch(document["at"])):
        raise ValueError("proof at must be an RFC3339 UTC second timestamp")
    try:
        datetime.datetime.strptime(document["at"], "%Y-%m-%dT%H:%M:%SZ")
    except ValueError as error:
        raise ValueError("proof at must be an RFC3339 UTC second timestamp") from error
    if expected_bindings is not None:
        if not isinstance(expected_bindings, dict):
            raise ValueError("proof expected bindings must be an object")
        for field in ("executionId", "projectId", "repo", "taskId", "lane"):
            if field not in expected_bindings or document[field] != expected_bindings[field]:
                raise ValueError(f"proof {field} does not match the trusted caller binding")

    _proof_text(document["runId"], "runId", 128, identifier=True)
    if not _PROOF_PORTABLE.fullmatch(document["runId"]):
        raise ValueError("proof runId must be a portable identifier")
    if not isinstance(document["harnessCommit"], str) or not _PROOF_COMMIT.fullmatch(document["harnessCommit"]):
        raise ValueError("proof harnessCommit must be a lowercase 40- or 64-character commit")
    if not isinstance(document["frozenDigest"], str) or not _PROOF_SHA256.fullmatch(document["frozenDigest"]):
        raise ValueError("proof frozenDigest must be a lowercase SHA-256 digest")

    arms = document["arms"]
    if not isinstance(arms, list) or not 1 <= len(arms) <= 8:
        raise ValueError("proof arms must contain 1 to 8 entries")
    names = set()
    for arm in arms:
        if not isinstance(arm, dict) or set(arm) != {"name", "commit"}:
            raise ValueError("proof arms must contain only name and commit")
        name = _proof_text(arm["name"], "arm name", 128, identifier=True)
        if not _PROOF_PORTABLE.fullmatch(name):
            raise ValueError("proof arm name must be a portable identifier")
        if name in names:
            raise ValueError("proof arm names must be unique")
        names.add(name)
        if not isinstance(arm["commit"], str) or not _PROOF_COMMIT.fullmatch(arm["commit"]):
            raise ValueError("proof arm commit must be a lowercase 40- or 64-character commit")

    artifacts = document["artifacts"]
    if not isinstance(artifacts, list) or not 1 <= len(artifacts) <= 8:
        raise ValueError("proof artifacts must contain 1 to 8 entries")
    for artifact in artifacts:
        if not isinstance(artifact, dict) or set(artifact) != {"reference", "sha256"}:
            raise ValueError("proof artifacts must contain only reference and sha256")
        _proof_text(artifact["reference"], "artifact reference", 1024)
        if not isinstance(artifact["sha256"], str) or not _PROOF_SHA256.fullmatch(artifact["sha256"]):
            raise ValueError("proof artifact sha256 must be a lowercase SHA-256 digest")

    if document["verdict"] not in {"passed", "failed", "inconclusive", "unobserved"}:
        raise ValueError("proof verdict is unsupported")
    for field in ("limitations", "deviations"):
        values = document[field]
        if not isinstance(values, list) or len(values) > 16:
            raise ValueError(f"proof {field} must contain at most 16 entries")
        for value in values:
            _proof_text(value, field[:-1], 512)
    predecessor = document["predecessor"]
    if predecessor is not None and (not isinstance(predecessor, str) or not _PROOF_SHA256.fullmatch(predecessor)):
        raise ValueError("proof predecessor must be null or a lowercase SHA-256 digest")

    identity = dict(document)
    identity.pop("at")
    identity_json = canonical_proof_json(json.dumps(identity, ensure_ascii=False, separators=(",", ":")))
    return canonical, hashlib.sha256(identity_json.encode("utf-8")).hexdigest()


LOOPBACK = ("127.0.0.1", "localhost", "::1")
# #1851: the Runtime's `agentKind` / `agentModel` rule on task.claimed (task-event.schema.json).
AGENT_KIND = re.compile(r"[a-z][a-z0-9-]{0,31}", re.ASCII)
AGENT_MODEL = re.compile(r"[a-z0-9][a-z0-9._-]{0,63}", re.ASCII)
KINDS = ("claimed", "planned", "released", "heartbeat", "pr_opened", "review_assigned", "review_verdict", "review_activity", "merged", "closed", "critic_verdict", "queued", "lane_retired", "request_recorded", "request_linked", "journey_frames", "journey_qa")
CLI_KINDS = KINDS + ("proof_recorded", "proofs")
# #1469: `queued` records the open issues carrying this label that no open PR closes, oldest
# first, at most QUEUED_MAX (the schema's maxItems), as the Lanes Backlog reads them.
WAVE_LABEL = "current-wave"
QUEUED_MAX = 25
# The default revision is the step's position in the delivery. `planned` (#480) came later and is
# the claim's companion, so the older steps keep their numbers (and their records' keys).
REVISIONS = {"claimed": 1, "planned": 1, "released": 2, "heartbeat": 1, "pr_opened": 2, "review_assigned": 3, "review_verdict": 4, "review_activity": 1, "merged": 5, "closed": 6, "critic_verdict": 1, "queued": 1, "lane_retired": 1, "request_recorded": 1, "request_linked": 1, "journey_frames": 3, "journey_qa": 1}
CLASSES = ("docs", "code", "user_visible", "invariant")
PROOFS = ("none", "tests", "journey", "both")
# #477: what the naming standard asks (DELIVERY.md "Naming") and what the Runtime accepts.
STANDARD = {"claimed": 50, "pr_opened": 60, "summary": 100}
ACCEPTED = {"title": 200, "summary": 300}
MAX_HISTORY_EVENTS = 10_000
MAX_HISTORY_PAGES = MAX_HISTORY_EVENTS // 1000
MAX_HEARTBEAT_EVIDENCE_READS = 256
MAX_RESPONSE_BYTES = 2 * 1024 * 1024
MAX_TOTAL_EVIDENCE_BYTES = 2 * 1024 * 1024
MAX_TEAM_CONFIG_BYTES = 64 * 1024


def valid_execution_id(value):
    """Match the Runtime's bounded opaque execution identifier without importing core code."""
    if not isinstance(value, str) or not 0 < len(value) <= 128:
        return False
    try:
        encoded = value.encode("utf-8")
    except UnicodeEncodeError:
        return False
    return all(0x21 <= byte <= 0x2e or 0x30 <= byte <= 0x39 or
               0x3b <= byte <= 0x5b or 0x5d <= byte <= 0x7e
               for byte in encoded)


def _team_config_execution(path):
    """Read one already-selected team binding; a present broken file is authoritative."""
    try:
        with path.open("rb") as stream:
            raw = stream.read(MAX_TEAM_CONFIG_BYTES + 1)
    except (OSError, ValueError):
        sys.exit("task_record: configured team.json cannot be read; no record sent")
    if len(raw) > MAX_TEAM_CONFIG_BYTES:
        sys.exit("task_record: configured team.json exceeds its byte bound; no record sent")
    try:
        value = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError, RecursionError, ValueError):
        sys.exit("task_record: configured team.json is not valid UTF-8 JSON; no record sent")
    execution = value.get("executionId") if isinstance(value, dict) else None
    if not isinstance(value, dict) or not valid_execution_id(execution):
        sys.exit("task_record: configured team.json has no valid executionId; no record sent")
    return execution


def resolve_execution(explicit, token_file, project_dir=None):
    """Choose an explicit execution or the first existing local team binding."""
    if explicit is not None:
        if not valid_execution_id(explicit):
            sys.exit("task_record: --execution must be a valid execution id; no record sent")
        return explicit
    token_path = Path(token_file).absolute()
    candidates = [token_path.parent / "team.json"]
    directory = Path(project_dir).absolute() if project_dir is not None else Path.cwd().absolute()
    while True:
        candidates.append(directory / ".graphhelm" / "team.json")
        if (directory / ".git").exists():
            break
        if directory.parent == directory:
            break
        directory = directory.parent
    seen = set()
    for candidate in candidates:
        candidate = candidate.absolute()
        if candidate in seen:
            continue
        seen.add(candidate)
        try:
            os.lstat(candidate)
        except FileNotFoundError:
            continue
        except OSError:
            sys.exit("task_record: cannot inspect configured team.json; no record sent")
        else:
            return _team_config_execution(candidate)
    sys.exit("task_record: no execution binding found; pass --execution or create .graphhelm/team.json; no record sent")


def credential_file(token_file, lane):
    """The lane's credential beside `--token-file` (#1148): `events.agent.token` or `events.token`
    Ã¢â€ â€™ `events.agent.<lane>.token`, the path `graphhelm tasks credential --lane <lane>` writes."""
    path = Path(token_file)
    stem = path.name
    if stem.endswith(f".agent.{lane}.token"):
        return path  # #1459: already the lane's credential; appending the lane again misses it
    for suffix in (".agent.token", ".token"):
        if stem.endswith(suffix):
            stem = stem[: -len(suffix)]
            break
    return path.with_name(f"{stem}.agent.{lane}.token")


def read_credential(args):
    """The lane's credential when its file exists. Without it the record is refused naming the mint
    command, unless `--allow-shared-token` sends the shared token (#1148 rollout: a Runtime without
    `--require-lane-credential` still accepts it) with that note on stderr (#1459)."""
    path = credential_file(args.token_file, args.lane)
    try:
        value = path.read_text(encoding="utf-8").strip()
    except OSError:
        value = ""
    if value and "\n" not in value:
        return value
    mint = f"graphhelm tasks credential --lane {args.lane} --execution {args.execution} --token-file <events.token>"
    if not args.allow_shared_token:
        # #1459: the silent fallback recorded under the shared token; now it takes an explicit flag.
        sys.exit(f"task_record: no credential for lane {args.lane} at {path}; no record sent. Mint it with: "
                 f"{mint} (or pass --allow-shared-token to send the shared agent token)")
    print(f"task_record: no credential for lane {args.lane} at {path}; sending the shared agent token "
          f"(--allow-shared-token; a Runtime with --require-lane-credential refuses it); mint it with: {mint}",
          file=sys.stderr)
    try:
        token = Path(args.token_file).read_text(encoding="utf-8").strip()
    except OSError as error:
        sys.exit(f"task_record: cannot read the agent token ({error}); no record sent")
    if not token or "\n" in token:
        sys.exit("task_record: agent token is empty; no record sent")
    return token


class GithubUnavailable(Exception):
    """#1921: gh could not be run or did not answer with JSON."""


def github_words(kind, number, repo):
    """The issue's (claimed) or the PR's (pr_opened) title and the body's `Summary:` line, read with
    `gh`. Returns (title, summary); either is None when the field is absent. #1921: raises
    GithubUnavailable when gh is missing or fails, so a record never loses its title silently."""
    command = ["gh", "issue" if kind == "claimed" else "pr", "view", str(number), "--json", "title,body"]
    if repo:
        command += ["--repo", repo]
    try:
        # gh writes UTF-8; the platform default (cp1252 on Windows) cannot decode every byte of it (#526).
        reply = json.loads(subprocess.run(command, capture_output=True, text=True, encoding="utf-8", timeout=60, check=True, creationflags=NO_WINDOW).stdout)
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        raise GithubUnavailable(f"{' '.join(command)}: {type(error).__name__}") from error
    summary = next((line.split(":", 1)[1].strip() for line in (reply.get("body") or "").splitlines()
                    if line.strip().lower().startswith("summary:")), None)
    return (reply.get("title") or "").strip() or None, summary or None


def merged_on_github(pr, sha, repo):
    """Refuse a merge record unless GitHub confirms its state and merge commit."""
    if not re.fullmatch(r"[0-9a-fA-F]{7,40}", sha):
        sys.exit("task_record: --merge-sha must be a full SHA or a prefix of at least 7 hex characters")
    command = ["gh", "pr", "view", str(pr), "--json", "state,mergeCommit"]
    if repo:
        command += ["--repo", repo]
    # Three reads, each with a 60 s subprocess timeout; only eventual state/commit absence retries.
    for attempt in range(3):
        try:
            reply = json.loads(subprocess.run(command, capture_output=True, text=True,
                                               encoding="utf-8", timeout=60, check=True, creationflags=NO_WINDOW).stdout)
        except (OSError, subprocess.SubprocessError, ValueError):
            sys.exit(f"task_record: could not confirm the merge for PR {pr}")
        if not isinstance(reply, dict):
            sys.exit(f"task_record: could not confirm the merge for PR {pr}: invalid GitHub response")
        state = reply.get("state")
        commit = reply.get("mergeCommit")
        oid = commit.get("oid") if isinstance(commit, dict) else None
        if state == "MERGED" and isinstance(oid, str) and re.fullmatch(r"[0-9a-fA-F]{40}", oid):
            if oid.lower().startswith(sha.lower()):
                return
            sys.exit(f"task_record: --merge-sha {sha} does not match PR {pr} merge commit {oid}")
        if attempt < 2 and (state == "OPEN" or commit is None):
            time.sleep(2)
            continue
        sys.exit(f"task_record: could not confirm the merge for PR {pr}: state={state}, mergeCommit={oid}")


def closed_on_github(pr, repo):
    """Refuse a close record unless GitHub confirms the PR is closed and unmerged."""
    command = ["gh", "pr", "view", str(pr), "--json", "state,mergedAt"]
    if repo:
        command += ["--repo", repo]
    for attempt in range(3):
        try:
            reply = json.loads(subprocess.run(command, capture_output=True, text=True,
                                               encoding="utf-8", timeout=60, check=True, creationflags=NO_WINDOW).stdout)
        except (OSError, subprocess.SubprocessError, ValueError):
            sys.exit(f"task_record: could not confirm the closure for PR {pr}")
        if not isinstance(reply, dict):
            sys.exit(f"task_record: could not confirm the closure for PR {pr}: invalid GitHub response")
        state, merged_at = reply.get("state"), reply.get("mergedAt")
        if state == "CLOSED" and "mergedAt" in reply and merged_at is None:
            return
        if attempt < 2 and state == "OPEN":
            time.sleep(2)
            continue
        sys.exit(f"task_record: could not confirm an unmerged closed PR {pr}: state={state}, mergedAt={merged_at}")


def refuse_merged_pr_record(pr, repo):
    """Refuse a follow-up opening record when GitHub says its PR is already merged."""
    command = ["gh", "pr", "view", str(pr), "--json", "state"]
    if repo:
        command += ["--repo", repo]
    try:
        reply = json.loads(subprocess.run(command, capture_output=True, text=True,
                                          encoding="utf-8", timeout=60, check=True, creationflags=NO_WINDOW).stdout)
    except (OSError, subprocess.SubprocessError, ValueError):
        sys.exit(f"task_record: could not confirm the state of PR {pr}")
    if not isinstance(reply, dict) or not isinstance(reply.get("state"), str):
        sys.exit(f"task_record: could not confirm the state of PR {pr}: invalid GitHub response")
    if reply["state"] == "MERGED":
        sys.exit(f"task_record: PR #{pr} is already merged")


def read_owner_token(args):
    """lane_retired is owner-only: it signs with the owner token (`events.token`), never an agent
    token (`events.agent.token`, `events.agent.<lane>.token`), and says so when given one."""
    path = Path(args.token_file)
    if ".agent." in path.name:
        sys.exit(f"task_record: lane_retired is owner-only; {path.name} is an agent token. "
                 "Pass --token-file <events.token>, the owner token; no record sent")
    try:
        value = path.read_text(encoding="utf-8").strip()
    except OSError as error:
        sys.exit(f"task_record: cannot read the owner token ({error}); no record sent")
    if not value or "\n" in value:
        sys.exit("task_record: owner token is empty; no record sent")
    return value


def words(args):
    """#477: `title` and `summary` for an opening record: the flags win, else GitHub. Over the
    standard's length only warns; over what the Runtime accepts is clipped, so a long title never
    costs the record. Control characters become spaces."""
    title, summary = args.title, args.summary
    if (title is None or summary is None) and not args.no_github:
        number = args.issue if args.kind == "claimed" else args.pr
        try:
            fetched = github_words(args.kind, number, args.repo)
        except GithubUnavailable as error:
            if title is None:
                # #1921: an omitted title is read from GitHub; without gh the record would land with
                # no title and the Graph would show "title not recorded". Fail loudly instead.
                sys.exit(f"task_record: --title was omitted and gh could not read it ({error}); "
                         "pass --title, or --no-github to record without one")
            fetched = (None, None)
        title = title if title is not None else fetched[0]
        summary = summary if summary is not None else fetched[1]
    out = {}
    for key, value, standard in (("title", title, STANDARD[args.kind]), ("summary", summary, STANDARD["summary"])):
        if not value:
            continue
        value = " ".join("".join(c if c.isprintable() else " " for c in value).split())
        if len(value) > standard:
            print(f"task_record: warning: {key} is {len(value)} characters; the standard asks for {standard}", file=sys.stderr)
        if value:
            out[key] = value[:ACCEPTED[key]]
    return out


def parse(argv):
    p = argparse.ArgumentParser(
        description=__doc__.split("\n\n")[0],
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="""\
requests reply (GET /v1/executions/<execution>/requests), for request_recorded and request_linked:
  linkedElsewhere  issues this run linked to a request another run of the project recorded, by
                   (executionId, requestId). Join them onto that run's ask; record nothing.
  dispatchLapsed   on a request with no linked issue: lanes whose hand-off lapsed. None is handed
                   it again. The Runtime hands it to another lane, 3 hand-offs at most; after
                   that only the owner's Hand off is left.
  unlinked         issues with work in this run that no request or cross-run link names. Record the
                   owner's ask if it was never recorded (request_recorded), then request_linked.
""")
    p.add_argument("kind", choices=CLI_KINDS)
    p.add_argument("--lane", required=True, help="the recording actor (your ListAgents name)")
    p.add_argument("--issue", type=int, help="the task is issue-<N> for its whole life (every kind but queued)")
    p.add_argument("--revision", type=int, help="defaults to the step's position: claimed 1 (planned 1) ... merged 5")
    p.add_argument("--branch")
    p.add_argument("--claim-sequence", type=int, help="released: exact sequence of your latest still-open pre-PR task.claimed record")
    p.add_argument("--release-reason", help="released: why this pre-PR claim is being released")
    p.add_argument("--parent", type=int, help="claimed: the issue whose work turned this task up (#514)")
    p.add_argument("--assigned-by", help="claimed: who ordered the work, as reported by this lane")
    p.add_argument("--lease-seconds", type=int,
                   help="claimed: how long the claim stays live without a heartbeat (300..86400, never below the heartbeat cooldown; #1193). "
                        "Default 1800 (#1223); a Runtime older than #1194 that refuses the field gets the claim again without "
                        "the DEFAULT lease, never without one you gave")
    p.add_argument("--agent-kind", help="claimed: what kind of agent this lane is, e.g. claude or codex (#1851; ^[a-z][a-z0-9-]{0,31}$)")
    p.add_argument("--parallel", action="store_true",
                   help="claimed: a second PR of this issue on its own --branch (#2298); another lane's open claim on a different branch no longer holds it")
    p.add_argument("--agent-model", help="claimed: the model this lane runs on, e.g. opus, sonnet or fast (#1851; ^[a-z0-9][a-z0-9._-]{0,63}$)")
    p.add_argument("--lanes", help="lane_retired: comma-separated lane names, 1 to 64")
    p.add_argument("--retired", choices=("true", "false"), help="lane_retired: true retires the lanes, false restores them")
    p.add_argument("--pr", type=int)
    p.add_argument("--head", help="the PR head sha the step is about (a sha8 or a full 40-char sha, recorded as given; #1526)")
    p.add_argument("--activity", choices=("waiting", "started", "resumed"), help="review_activity: deliberate current reviewer state, never a lease renewal")
    p.add_argument("--review-context-sequence", type=int, help="review_activity: exact current task review generation from tasks readback")
    p.add_argument("--reviewer")
    p.add_argument("--ordinal", type=int, default=1, choices=(1, 2))
    p.add_argument("--verdict", choices=("APPROVE", "APPROVE-WITH-RISK", "BLOCK"))
    p.add_argument("--comment-url")
    p.add_argument("--merge-sha")
    p.add_argument("--by", type=int, help="closed: the superseding PR number")
    p.add_argument("--closes", type=int, nargs="*", default=[],
                   help="exactly the issues the merge closed (what ci/closing-keywords.ps1 checked); none for a Refs PR")
    p.add_argument("--journeys", nargs="*", default=[],
                   help="claimed/pr_opened: the journey contract ids the issue serves (#577)")
    p.add_argument("--journeys-dir", default=str(JOURNEYS_DIR),
                   help="where <id>.journey.yaml contracts live; default: the repository's .graphhelm/journeys")
    p.add_argument("--round", type=int, help="critic_verdict: which round of the design critic this is, from 1")
    p.add_argument("--score", type=int, help="critic_verdict: the critic's grade, 0 to 10")
    p.add_argument("--pass-score", type=int, default=8)
    p.add_argument("--max-rounds", type=int, default=3)
    p.add_argument("--design-ref", help="critic_verdict: the design that was graded (a path or a URL)")
    p.add_argument("--reason", action="append", default=[], help="critic_verdict: one reason; repeat for more (1 to 8)")
    # planned (#480): the keel plan's fields, from `graphhelm keel plan` on --paths, from a saved
    # `keel plan --json` reply (--plan-file), or given one by one.
    p.add_argument("--paths", nargs="*", default=[], help="planned: the task's paths (its card scope); runs `graphhelm keel plan` and is recorded on task.planned (<=64 valid relative paths)")
    p.add_argument("--promise", default="", help="planned: the task's promise, passed to `keel plan`")
    p.add_argument("--plan-file", help="planned: a saved `graphhelm --json keel plan` reply to copy the fields from")
    p.add_argument("--graphhelm", default="graphhelm", help="planned: the graphhelm binary that runs `keel plan`")
    p.add_argument("--plan-repo", default=".", help="planned: the repository `keel plan` reads")
    p.add_argument("--classes", nargs="*", choices=CLASSES)
    p.add_argument("--reviews", type=int)
    p.add_argument("--proof", choices=PROOFS)
    p.add_argument("--critic-mode", choices=("none", "design"))
    p.add_argument("--repo", default="stabem/GraphHelm",
                   help="owner/name; pass '' to omit it (a Runtime older than #420 refuses the field)")
    p.add_argument("--execution", default=None)
    p.add_argument("--url", default="http://127.0.0.1:8793")
    p.add_argument("--token-file", default=".graphhelm/events.agent.token",
                   help="the Runtime's agent session token path; the lane's own credential is read beside it, "
                        "at <events>.agent.<lane>.token (#1148), and the shared token's value is never sent")
    p.add_argument("--allow-shared-token", action="store_true",
                   help="send the shared agent token when the lane has no credential file (default: refuse)")
    p.add_argument("--title", help="claimed/pr_opened: the issue's or PR's title; default: read with gh."
                   " request_recorded: an optional short title for the request")
    p.add_argument("--request-id", help="request_recorded/request_linked (#1792): the request's id, e.g. one-header."
                   " claimed (#1921): also records request_linked for the claimed issue")
    p.add_argument("--request-execution", help="request_linked (#2232): the run of this project that recorded"
                   " the request, when it is not this --execution; default: this run")
    p.add_argument("--ask", help="request_recorded: the owner's ask in their own words (at most 2000 characters)")
    p.add_argument("--summary", help="claimed/pr_opened: one sentence; default: the body's 'Summary:' line, read with gh."
                   " planned: the plan in one line (at most 300 characters), required")
    p.add_argument("--journey", help="journey_frames (#1839): the journey id run at the PR head")
    p.add_argument("--flow", help="journey_qa (#2940): the draft flow's journey id")
    p.add_argument("--qa-verdict", choices=("requested", "pass", "reject"),
                   help="journey_qa: requested (the author handed the flow to QA), or the QA's pass or reject")
    p.add_argument("--digest", help="journey_qa: the flow digest this record speaks about (stored, never verified)")
    p.add_argument("--proof-file", help="proof_recorded: JSON benchmark declaration file")
    p.add_argument("--run", help="proofs: optional benchmark run id")
    p.add_argument("--after", default=None, help="proofs: opaque snapshot cursor")
    p.add_argument("--limit", type=int, default=20, help="proofs: page size (1..100)")
    p.add_argument("--preview-project", default=".",
                   help="journey_frames: the worktree whose .graphhelm/journey-previews holds the run (default: .)")
    p.add_argument("--no-github", action="store_true", help="do not call gh for the title and summary")
    p.add_argument("--dry-run", action="store_true")
    args = p.parse_args(argv)
    if args.kind not in ("queued", "lane_retired", "request_recorded") and args.issue is None:
        p.error("the following arguments are required: --issue")
    if args.kind in ("queued", "lane_retired", "request_recorded") and args.issue is not None:
        p.error(f"{args.kind} is not about one issue; it takes no --issue")
    args.execution = resolve_execution(args.execution, args.token_file)
    return args


def wave_backlog(repo):
    """#1469: the open `current-wave` issues no open PR closes, oldest first, read with `gh`; at most
    QUEUED_MAX. Any gh failure stops the step: an empty list would clear the Backlog."""
    def gh(*command):
        run = [*command, "--repo", repo] if repo else list(command)
        try:
            return json.loads(subprocess.run(run, capture_output=True, text=True, encoding="utf-8", timeout=60,
                                             check=True, creationflags=NO_WINDOW).stdout)
        except (OSError, subprocess.SubprocessError, ValueError) as error:
            sys.exit(f"task_record: queued could not read GitHub ({' '.join(command[:3])}): {error}")
    issues = gh("gh", "issue", "list", "--state", "open", "--label", WAVE_LABEL, "--limit", "200",
                "--json", "number,title,createdAt")
    prs = gh("gh", "pr", "list", "--state", "open", "--limit", "200", "--json", "closingIssuesReferences")
    held = {ref.get("number") for pr in prs for ref in pr.get("closingIssuesReferences") or []}
    rows = sorted((i for i in issues if i.get("number") not in held), key=lambda i: (i["createdAt"], i["number"]))
    return [{"issue": i["number"], "title": i["title"].strip()[:200], "openedAt": i["createdAt"]}
            for i in rows[:QUEUED_MAX]]


JOURNEYS_DIR = Path(__file__).resolve().parents[2] / ".graphhelm" / "journeys"


def known_journeys(args):
    """#577: a journey id is the stem of an existing contract; an unknown one stops the step before any send."""
    if not args.journeys:
        return []
    folder = Path(args.journeys_dir)
    known = sorted(f.name[:-len(".journey.yaml")] for f in folder.glob("*.journey.yaml")) if folder.is_dir() else []
    unknown = [j for j in args.journeys if j not in known]
    if unknown:
        sys.exit(f"task_record: unknown journey {', '.join(unknown)}; no {folder}/<id>.journey.yaml. "
                 f"Known: {', '.join(known) or '(none)'}")
    return list(args.journeys)


def need(args, *names):
    missing = [n for n in names if getattr(args, n.replace("-", "_")) in (None, "", [])]
    if missing:
        sys.exit(f"task_record: {args.kind} needs --" + ", --".join(missing))


# #602: what a plan records when there is nothing to plan from yet (just claimed, no paths) or
# `keel plan` cannot run. Said on stderr each time; never a reason to skip the record.
DEFAULT_PLAN = {"classes": ["code"], "reviews": 1, "proof": "tests",
                "critic": {"mode": "none", "passScore": 8, "maxRounds": 3}}


def git_paths(repo):
    """#602: the task's paths when none are given: the branch's diff against `origin/main` plus
    uncommitted changes, in `repo`. Empty when git cannot answer."""
    def nul_paths(*command):
        try:
            run = subprocess.run(["git", "-C", repo, *command], capture_output=True, timeout=60, creationflags=NO_WINDOW)
        except (OSError, subprocess.TimeoutExpired):
            return []
        if run.returncode != 0:
            return []
        return [path.decode("utf-8", errors="surrogateescape")
                for path in run.stdout.split(b"\0") if path]

    paths = nul_paths("diff", "--name-only", "-z", "origin/main...HEAD")
    try:
        run = subprocess.run(["git", "-C", repo, "status", "--porcelain=v1", "-z", "--untracked-files=all"],
                             capture_output=True, timeout=60, creationflags=NO_WINDOW)
    except (OSError, subprocess.TimeoutExpired):
        run = None
    if run is not None and run.returncode == 0:
        records = run.stdout.split(b"\0")
        index = 0
        while index < len(records):
            record = records[index]
            index += 1
            if len(record) < 4:
                continue
            status, path = record[:2], record[3:]
            if path:
                paths.append(path.decode("utf-8", errors="surrogateescape"))
            # In NUL porcelain output the destination comes first; the next field is its source.
            if b"R" in status or b"C" in status:
                index += 1
    return sorted(dict.fromkeys(path for path in paths if path))


def keel_plan(args):
    """The `graphhelm-task-plan-v1` record the step copies its fields from, or `None` (with the
    reason on stderr) when there is nothing to plan from or `keel plan` cannot run."""
    if args.plan_file:
        reply = json.loads(Path(args.plan_file).read_text(encoding="utf-8"))
    else:
        paths = args.paths or git_paths(args.plan_repo)
        if not paths:
            print("task_record: planned: no --paths and no changed files yet; recording the default plan", file=sys.stderr)
            return None
        command = [args.graphhelm, "--json", "keel", "plan", "--task", f"issue-{args.issue}",
                   "--repo", args.plan_repo, "--promise", args.promise, "--paths", *paths]
        try:
            run = subprocess.run(command, capture_output=True, text=True, timeout=120, creationflags=NO_WINDOW)
            reply = json.loads(run.stdout)
        except (OSError, subprocess.TimeoutExpired, json.JSONDecodeError) as error:
            print(f"task_record: planned: `keel plan` did not answer ({error}); recording the default plan", file=sys.stderr)
            return None
        if reply.get("ok") is not True:
            codes = ", ".join(d.get("code", "?") for d in reply.get("diagnostics", []))
            print(f"task_record: planned: `keel plan` refused ({codes}); recording the default plan", file=sys.stderr)
            return None
    plan = reply.get("data", {}).get("plan", reply)
    if plan.get("schema") != "graphhelm-task-plan-v1":
        sys.exit("task_record: the plan is not a graphhelm-task-plan-v1 record")
    return plan


# #1825: the Runtime's `planned_path` / `planned_paths` rule (core/execution/src/tasks.rs): 1..=256
# ASCII characters, `/`-separated segments of [A-Za-z0-9._@+-], none empty, `.` or `..`.
MAX_PLANNED_PATHS = 64
MAX_PLANNED_PATH_CHARS = 256
PLANNED_SEGMENT = re.compile(r"[A-Za-z0-9._@+-]+", re.ASCII)


def planned_path(path):
    return (0 < len(path) <= MAX_PLANNED_PATH_CHARS
            and all(PLANNED_SEGMENT.fullmatch(segment) and segment not in (".", "..")
                    for segment in path.split("/")))


def record_paths(args):
    """#1825: the `paths` a `task.planned` carries (the Team tab's file-collision read model): the
    given `--paths`, else the git-derived list; backslashes become `/`, then deduplicated, sorted,
    cut to what the Runtime refuses none of, and capped. Said on stderr when entries are dropped."""
    given = args.paths or git_paths(args.plan_repo)
    seen = dict.fromkeys(path.replace("\\", "/") for path in given)
    valid = sorted(path for path in seen if planned_path(path))
    dropped = [path for path in seen if not planned_path(path)]
    if dropped:
        print(f"task_record: planned: not recording {len(dropped)} path(s) the Runtime would refuse: "
              + ", ".join(repr(path[:80]) for path in dropped[:5]), file=sys.stderr)
    if len(valid) > MAX_PLANNED_PATHS:
        print(f"task_record: planned: recording the first {MAX_PLANNED_PATHS} of {len(valid)} paths", file=sys.stderr)
        valid = valid[:MAX_PLANNED_PATHS]
    return valid


def planned_fields(args):
    # Explicit fields win, each replacing only its own part (#604 review): a partial set still plans
    # the rest. Only when all four are given is there nothing left to plan.
    complete = args.classes and args.reviews is not None and args.proof and args.critic_mode
    plan = None if complete and not args.plan_file else keel_plan(args)
    if plan is not None:
        # A plan recorded before #467 carries no critic: it asked for none.
        fields = {"classes": plan["classes"], "reviews": plan["reviews"], "proof": plan["proof"],
                  "critic": plan.get("critic") or DEFAULT_PLAN["critic"]}
    else:
        fields = json.loads(json.dumps(DEFAULT_PLAN))
    if args.classes:
        fields["classes"] = list(dict.fromkeys(args.classes))
    if args.reviews is not None:
        fields["reviews"] = args.reviews
    if args.proof:
        fields["proof"] = args.proof
    if args.critic_mode:
        fields["critic"] = {"mode": args.critic_mode, "passScore": args.pass_score, "maxRounds": args.max_rounds}
    paths = record_paths(args)
    if paths:
        fields["paths"] = paths
    return fields


def document(args, now):
    doc = {"schema": "graphhelm-task-event-v1", "taskId": {"queued": "backlog", "lane_retired": "lanes"}.get(
               args.kind, f"request-{args.request_id}" if args.kind.startswith("request_") else f"issue-{args.issue}"),
           "revision": args.revision or REVISIONS[args.kind], "at": now}
    if args.kind == "queued":
        if args.no_github:
            sys.exit("task_record: queued reads the issue list with gh; --no-github is refused")
        doc.update(repo=args.repo, issues=wave_backlog(args.repo))
        # The Runtime admits a description of at most 8 KiB: the newest issues give way first.
        while len(json.dumps(doc, separators=(",", ":")).encode()) > 8000:
            doc["issues"].pop()
    elif args.kind == "request_recorded":
        # #1792: the owner's request in their own words; the recorder names itself.
        need(args, "request-id", "ask")
        if not args.ask.strip() or len(args.ask) > 2000:
            sys.exit("task_record: --ask is the owner's request, nonblank and at most 2000 characters")
        doc.update(requestId=args.request_id, ask=args.ask, recordedBy=args.lane)
        if args.title:
            doc["title"] = args.title
    elif args.kind == "journey_frames":
        # #1839: filled per chunk of at most four screens by journey_frames_records.
        need(args, "pr", "head", "journey")
        doc.update(pr=args.pr, headSha=args.head, journey=args.journey, lane=args.lane)
    elif args.kind == "journey_qa":
        # #2940: the Runtime admits `requested` from the slice's author only, `pass`/`reject` from
        # anyone else; this side only shapes the record, and `by` is the lane that signs it.
        need(args, "flow", "qa-verdict")
        doc.update(flow=args.flow, verdict=args.qa_verdict, by=args.lane)
        if args.digest:
            doc["digest"] = args.digest
    elif args.kind == "request_linked":
        need(args, "request-id")
        doc.update(requestId=args.request_id, issue=args.issue, linkedBy=args.lane)
        if getattr(args, "request_execution", None):
            doc["requestExecutionId"] = args.request_execution
    elif args.kind == "lane_retired":
        need(args, "lanes", "retired", "reason")
        lanes = [name.strip() for name in args.lanes.split(",")]
        if not 1 <= len(lanes) <= 64 or any(not name or not name.isprintable() for name in lanes):
            sys.exit("task_record: --lanes names 1 to 64 lanes, comma-separated, none empty")
        if len(args.reason) != 1 or not args.reason[0].strip() or len(args.reason[0]) > 500 or not args.reason[0].isprintable():
            sys.exit("task_record: lane_retired needs exactly one nonempty printable --reason of at most 500 characters")
        doc.update(lanes=lanes, retired=args.retired == "true", reason=args.reason[0])
    elif args.kind == "heartbeat":
        doc.update(lane=args.lane)
    elif args.kind == "claimed":
        need(args, "branch")
        doc.update(issue=args.issue, lane=args.lane, branch=args.branch)
        # #1223: the claim states its lease; the default is 1800 s, the fold's own default. Only the
        # DEFAULT may be dropped for a Runtime older than #1194 (send_opening); a given lease never is.
        args.lease_defaulted = args.lease_seconds is None
        lease = 1800 if args.lease_defaulted else args.lease_seconds
        if not 300 <= lease <= 86400:
            sys.exit("task_record: --lease-seconds must be from 300 (the heartbeat cooldown) to 86400")
        doc["leaseSeconds"] = lease
        if args.assigned_by is not None:
            if not args.assigned_by or len(args.assigned_by) > 128 or not args.assigned_by.isprintable() or args.assigned_by == args.lane:
                sys.exit("task_record: --assigned-by must name someone other than the lane in 1-128 printable characters")
            doc["assignedBy"] = args.assigned_by
        if args.parent:
            doc["parent"] = args.parent
        # #2298: a second slice of this issue on its own branch. Never dropped on a resend (it is not
        # in send_opening's words), so an old Runtime refuses the claim instead of reading it strict.
        if args.parallel:
            doc["parallel"] = True
        # #1851: the lane's own kind and model, under the Runtime's rule; refused before sending.
        for flag, key, pattern in (("agent_kind", "agentKind", AGENT_KIND), ("agent_model", "agentModel", AGENT_MODEL)):
            value = getattr(args, flag)
            if value is not None:
                if not pattern.fullmatch(value):
                    sys.exit(f"task_record: --{flag.replace('_', '-')} must match {pattern.pattern}")
                doc[key] = value
        journeys = known_journeys(args)
        if journeys:
            doc["journeys"] = journeys
    elif args.kind == "released":
        need(args, "claim-sequence", "release-reason")
        if args.claim_sequence <= 0:
            sys.exit("task_record: --claim-sequence must be positive")
        if not args.release_reason or len(args.release_reason) > 500 or not args.release_reason.isprintable():
            sys.exit("task_record: --release-reason must be nonempty printable text of at most 500 characters")
        doc.update(lane=args.lane, claimSequence=args.claim_sequence, reason=args.release_reason)
    elif args.kind == "planned":
        need(args, "summary")
        if len(args.summary) > 300 or not args.summary.isprintable():
            sys.exit("task_record: --summary is one line of at most 300 characters")
        doc.update(lane=args.lane, **planned_fields(args), summary=args.summary)
        # #1861: the Runtime admits a description of at most 8 KiB (as for `queued`): 64 long paths
        # can pass that, and then the whole plan is refused. The last paths in order give way first.
        fit = doc.get("paths", [])
        kept = len(fit)
        while fit and len(json.dumps(doc, separators=(",", ":")).encode()) > 8000:
            fit.pop()
        if len(fit) < kept:
            print(f"task_record: planned: recording {len(fit)} of {kept} paths to fit the Runtime's "
                  "8 KiB record; the last ones in order were dropped", file=sys.stderr)
        if not fit:
            doc.pop("paths", None)
    elif args.kind == "pr_opened":
        # #508: the reviewer is part of opening the PR, so the Review step is never drawn unnamed.
        need(args, "pr", "head", "reviewer")
        doc.update(pr=args.pr, headSha=args.head, journeys=known_journeys(args), lane=args.lane)
    elif args.kind == "review_assigned":
        need(args, "pr", "head", "reviewer")
        doc.update(pr=args.pr, headSha=args.head, reviewer=args.reviewer, ordinal=args.ordinal)
    elif args.kind == "review_activity":
        need(args, "repo", "pr", "head", "activity", "revision", "review-context-sequence")
        if args.pr <= 0 or args.revision <= 0 or args.review_context_sequence <= 0:
            sys.exit("task_record: review_activity needs positive PR, explicit revision and review context sequence")
        if not re.fullmatch(r"[0-9a-f]{40}", args.head):
            sys.exit("task_record: review_activity needs the exact full lowercase head SHA")
        if args.activity == "waiting":
            if len(args.reason) != 1 or not args.reason[0].strip() or len(args.reason[0]) > 500 or any(unicodedata.category(c) == "Cc" for c in args.reason[0]):
                sys.exit("task_record: waiting needs exactly one nonblank control-free --reason of at most 500 characters")
            doc["reason"] = args.reason[0]
        elif args.reason:
            sys.exit(f"task_record: {args.activity} carries no --reason")
        doc.update(repo=args.repo, pr=args.pr, headSha=args.head, reviewer=args.lane,
                   reviewContextSequence=args.review_context_sequence, activity=args.activity)
    elif args.kind == "review_verdict":
        need(args, "pr", "head", "verdict", "comment-url")
        doc.update(pr=args.pr, headSha=args.head, reviewer=args.lane, verdict=args.verdict,
                   commentUrl=args.comment_url)
    elif args.kind == "closed":
        need(args, "pr", "reason", "by")
        if args.pr < 1 or args.by < 1:
            sys.exit("task_record: closed needs positive PR numbers for --pr and --by")
        if len(args.reason) != 1 or args.reason[0] not in ("superseded", "abandoned"):
            sys.exit("task_record: closed needs exactly one --reason superseded|abandoned")
        doc.update(pr=args.pr, reason=args.reason[0], by=args.by)
    elif args.kind == "critic_verdict":
        # #467: the verdict is not an argument. It follows from the score and the round, the way
        # the Runtime checks it, so running out of rounds can never be sent as a pass.
        need(args, "round", "score", "design-ref", "reason")
        verdict = ("pass" if args.score >= args.pass_score
                   else "revise" if args.round < args.max_rounds else "exhausted")
        doc.update(round=args.round, score=args.score, passScore=args.pass_score, maxRounds=args.max_rounds,
                   verdict=verdict, designRef=args.design_ref, lane=args.lane, reasons=args.reason)
    else:
        need(args, "pr", "merge-sha")
        doc.update(pr=args.pr, mergeSha=args.merge_sha, closes=args.closes,
                   merger=args.lane)
    if args.repo and args.kind in ("claimed", "pr_opened"):
        doc["repo"] = args.repo
    if args.kind in ("claimed", "pr_opened"):
        doc.update(words(args))
    return doc


MAX_FRAMES_PER_RECORD = 4
PNG_MAGIC = bytes([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])


def newest_finished_run(project, journey):
    """#1839: the newest finished preview run of `journey` in a worktree: its state and directory.

    The current run when it is ready or failed, else the newest kept history run, the same choice
    the Runtime's Before side makes on main."""
    base = Path(project) / ".graphhelm" / "journey-previews" / journey
    def finished(directory):
        try:
            state = json.loads((directory / "state.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return state if state.get("state") in ("ready", "failed") else None
    state = finished(base)
    if state is not None:
        return state, base
    history = base / "history"
    runs = sorted(p.name for p in history.iterdir() if p.name.isdigit() and len(p.name) == 20) if history.is_dir() else []
    for run in reversed(runs):
        state = finished(history / run)
        if state is not None:
            return state, history / run
    return None, None


def journey_frames_records(args, doc):
    """#1839: one record per chunk of at most four screens, each with its PNG frames attached."""
    state, directory = newest_finished_run(args.preview_project, args.journey)
    if state is None:
        sys.exit(f"task_record: no finished preview run of {args.journey} under {args.preview_project}; "
                 "run `graphhelm journey preview` at the PR head first")
    screens = []
    for screen, entry in sorted((state.get("screens") or {}).items()):
        if entry.get("frame") is True and entry.get("file") == f"{screen}.png":
            data = (directory / "frames" / f"{screen}.png").read_bytes()
            if not data.startswith(PNG_MAGIC):
                sys.exit(f"task_record: frames/{screen}.png is not a PNG")
            screens.append((screen, base64.b64encode(data).decode("ascii")))
    if not screens:
        sys.exit(f"task_record: the newest finished run of {args.journey} kept no frames")
    result = "pass" if state.get("result") == "pass" else "fail"
    out = []
    for start in range(0, len(screens), MAX_FRAMES_PER_RECORD):
        chunk = screens[start:start + MAX_FRAMES_PER_RECORD]
        record = dict(doc, result=result, screens=[name for name, _ in chunk])
        if state.get("ranAt"):
            record["ranAt"] = state["ranAt"]
        out.append((record, [{"mediaType": "image/png", "base64": data} for _, data in chunk]))
    return out


def _proofs_view(args):
    # Earlier helper callers used zero for an absent cursor; continuations are opaque strings.
    cursor = None if args.after == 0 else args.after
    if not 1 <= args.limit <= 100 or (cursor is not None and
            (not isinstance(cursor, str) or len(cursor) > 512)):
        sys.exit("task_record: proofs requires an opaque cursor and --limit from 1 to 100")
    token = read_credential(args)
    query = {"view": "proofs", "issue": str(args.issue), "limit": str(args.limit)}
    if cursor is not None:
        query["after"] = cursor
    if args.run:
        query["run"] = args.run
    data, _ = _runtime_json(args, "/tasks?" + urllib.parse.urlencode(query), token, max_bytes=1024 * 1024)
    if data.get("schema") != "graphhelm.benchmark-proofs/1":
        sys.exit("task_record: Runtime does not support the benchmark proofs view; no record sent")
    for field, expected in (("executionId", args.execution), ("repo", args.repo),
                            ("taskId", f"issue-{args.issue}")):
        if not isinstance(data.get(field), str) or data[field] != expected:
            sys.exit(f"task_record: proofs response has no authoritative {field} binding; no record sent")
    if not isinstance(data.get("projectId"), str) or not data["projectId"]:
        sys.exit("task_record: proofs response has no authoritative projectId; no record sent")
    for field in ("snapshotHead", "unsupported", "rejected"):
        if type(data.get(field)) is not int or data[field] < 0:
            sys.exit("task_record: proofs response has invalid counts; no record sent")
    if type(data.get("incomplete")) is not bool or (data.get("nextCursor") is not None and
            (not isinstance(data["nextCursor"], str) or not data["nextCursor"] or len(data["nextCursor"]) > 512)):
        sys.exit("task_record: proofs response has invalid completeness/cursor; no record sent")
    if (data["unsupported"] or data["rejected"]) and not data["incomplete"]:
        sys.exit("task_record: proofs response hides unread evidence; no record sent")
    records = data.get("records")
    if not isinstance(records, list) or len(records) > args.limit:
        sys.exit("task_record: proofs response is incomplete; no record sent")
    previous = 0
    for record in records:
        if (not isinstance(record, dict) or not isinstance(record.get("recordId"), str)
                or not isinstance(record.get("sequence"), int) or isinstance(record.get("sequence"), bool)
                or not isinstance(record.get("proof"), dict)):
            sys.exit("task_record: proofs response contains an invalid record; no record sent")
        if not previous < record["sequence"] <= data["snapshotHead"]:
            sys.exit("task_record: proofs response is out of sequence; no record sent")
        previous = record["sequence"]
        try:
            expected = {field: data[field] for field in ("executionId", "projectId", "repo", "taskId")}
            expected["lane"] = record["proof"].get("lane")
            _, digest = validate_benchmark_proof(json.dumps(record["proof"], ensure_ascii=False), expected)
            if record["recordId"] != digest or (args.run and record["proof"]["runId"] != args.run):
                raise ValueError("record identity or run filter mismatch")
        except (TypeError, ValueError, UnicodeError) as error:
            sys.exit(f"task_record: proofs response contains an invalid proof ({error}); no record sent")
    return data


def _proof_record(args, now):
    if not args.proof_file:
        sys.exit("task_record: proof_recorded needs --proof-file")
    try:
        with Path(args.proof_file).open("rb") as source:
            raw = source.read(8193)
    except OSError as error:
        sys.exit(f"task_record: cannot read --proof-file ({error}); no record sent")
    if len(raw) > 8192:
        sys.exit("task_record: --proof-file exceeds 8192 bytes; no record sent")
    try:
        supplied = json.loads(canonical_proof_json(raw.decode("utf-8")))
    except (UnicodeError, ValueError):
        sys.exit("task_record: --proof-file is not valid UTF-8 JSON; no record sent")
    if not isinstance(supplied, dict):
        sys.exit("task_record: --proof-file must contain a JSON object; no record sent")
    view = _proofs_view(args)
    if view["incomplete"]:
        sys.exit("task_record: proof history is incomplete; no record sent")
    bindings = {"executionId": args.execution, "projectId": view["projectId"],
                "repo": args.repo, "taskId": f"issue-{args.issue}", "lane": args.lane, "at": now}
    for field in bindings:
        if field in supplied and supplied[field] != bindings[field]:
            sys.exit(f"task_record: proof {field} conflicts with the trusted binding; no record sent")
    document = dict(supplied)
    document.update(bindings)
    canonical, digest = validate_benchmark_proof(json.dumps(document, ensure_ascii=False), bindings)
    args.proof_digest = digest
    return json.loads(canonical), view


def proof_recorded(args, now):
    args.after = None
    document, _ = _proof_record(args, now)
    def find_stored():
        read_args = argparse.Namespace(**vars(args))
        read_args.after, read_args.limit, read_args.run = None, 100, document["runId"]
        snapshot = None
        seen = set()
        for _ in range(100):
            view = _proofs_view(read_args)
            if view["incomplete"] or (snapshot is not None and snapshot != view["snapshotHead"]):
                sys.exit("task_record: proof readback is incomplete or changed snapshot")
            snapshot = view["snapshotHead"]
            for record in view["records"]:
                if record["recordId"] == args.proof_digest:
                    wanted = {k: v for k, v in document.items() if k != "at"}
                    stored = {k: v for k, v in record["proof"].items() if k != "at"}
                    if stored != wanted:
                        sys.exit("task_record: proof readback differs from submitted declaration")
                    return record
            cursor = view["nextCursor"]
            if cursor is None:
                return None
            if cursor in seen:
                sys.exit("task_record: proof readback repeated a cursor")
            seen.add(cursor)
            read_args.after = cursor
        sys.exit("task_record: proof readback exceeded its page budget")
    if not args.dry_run:
        existing = find_stored()
        if existing:
            return 2, "proof-" + args.proof_digest[:58], {"data": {"recordId": args.proof_digest, "alreadyRecorded": True}}
    code, signal_id, reply = send(args, document, now)
    if args.dry_run:
        return code, signal_id, reply
    stored = find_stored()
    if stored is None:
        if code not in (0, 2):
            return code, signal_id, reply
        sys.exit("task_record: proof POST has no verified stored readback")
    return 0 if code == 0 else 2, signal_id, reply


def main(argv):
    args = parse(argv)
    now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    if args.kind == "proofs":
        data = _proofs_view(args)
        print(json.dumps(data, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
        return 0
    if args.kind == "proof_recorded":
        code, signal_id, reply = proof_recorded(args, now)
        return report(code, signal_id, reply)
    if args.kind == "heartbeat":
        reject_heartbeat_overrides(args)
        doc = heartbeat_document(args, now)
    else:
        doc = document(args, now)
    if args.kind in ("pr_opened", "review_assigned") and not args.no_github:
        refuse_merged_pr_record(args.pr, args.repo)
    if args.kind == "merged" and not args.dry_run:
        if args.no_github:
            sys.exit("task_record: --no-github is refused for merged unless --dry-run is set")
        merged_on_github(args.pr, args.merge_sha, args.repo)
    if args.kind == "closed" and not args.dry_run:
        if args.no_github:
            sys.exit("task_record: --no-github is refused for closed unless --dry-run is set")
        closed_on_github(args.pr, args.repo)
    if args.kind == "journey_frames":
        outcome = 0
        for record, attachments in journey_frames_records(args, doc):
            code, signal_id, reply = send(args, record, now, attachments)
            outcome = max(outcome, report(code, signal_id, reply))
        return outcome
    code, signal_id, reply = send_opening(args, doc, now)
    if args.kind == "heartbeat" and args.dry_run:
        print("task_record: dry-run only; Runtime admission and append were not observed", file=sys.stderr)
    outcome = report(code, signal_id, reply)
    if args.kind == "claimed" and args.request_id and outcome == 0:
        # #1921: the link to the owner's ask rides on the claim, so it needs no extra step.
        linked = argparse.Namespace(**{**vars(args), "kind": "request_linked", "revision": None})
        code, signal_id, reply = send(linked, document(linked, now), now)
        return report(code, signal_id, reply)
    if args.kind == "pr_opened" and outcome == 0:
        # #508: the assignment rides on the same call, the same head and PR, recorded as this lane.
        assigned = argparse.Namespace(**{**vars(args), "kind": "review_assigned", "revision": None})
        code, signal_id, reply = send(assigned, document(assigned, now), now)
        return report(code, signal_id, reply)
    return outcome


def reject_heartbeat_overrides(args):
    """Keep heartbeat payloads to the canonical lane/task activity fields."""
    forbidden = {
        "revision": args.revision, "branch": args.branch, "claim-sequence": args.claim_sequence,
        "release-reason": args.release_reason, "parent": args.parent, "assigned-by": args.assigned_by,
        "pr": args.pr, "head": args.head, "reviewer": args.reviewer, "ordinal": args.ordinal if args.ordinal != 1 else None,
        "verdict": args.verdict, "comment-url": args.comment_url, "merge-sha": args.merge_sha,
        "by": args.by, "closes": args.closes, "journeys": args.journeys, "round": args.round,
        "score": args.score, "design-ref": args.design_ref,
        "pass-score": args.pass_score if args.pass_score != 8 else None,
        "max-rounds": args.max_rounds if args.max_rounds != 3 else None,
        "classes": args.classes, "reviews": args.reviews, "proof": args.proof,
        "critic-mode": args.critic_mode, "plan-file": args.plan_file, "promise": args.promise or None,
        "paths": args.paths, "title": args.title, "summary": args.summary,
    }
    supplied = [f"--{name}" for name, value in forbidden.items() if value not in (None, "", [])]
    if supplied:
        sys.exit("task_record: heartbeat refuses " + ", ".join(supplied))


def _runtime_json(args, path, token, *, max_bytes=MAX_RESPONSE_BYTES):
    url = f"{args.url.rstrip('/')}/v1/executions/{urllib.parse.quote(args.execution, safe='')}{path}"
    if urllib.parse.urlsplit(url).hostname not in LOOPBACK:
        sys.exit(f"task_record: refusing {args.url}: the agent token is sent only to a loopback Runtime")
    request = urllib.request.Request(url, method="GET", headers={"Authorization": f"Bearer {token}",
                                    "X-GraphHelm-Actor": args.lane, "X-GraphHelm-Actor-Type": "agent"})
    try:
        with _urlopen(request, timeout=30) as response:
            raw = response.read(max_bytes + 1)
    except (urllib.error.URLError, urllib.error.HTTPError, OSError) as error:
        sys.exit(f"task_record: {getattr(args, 'read_context', '')}the stored task history cannot be read "
                 f"({error}); a lane credential may record but not read history")
    if len(raw) > max_bytes:
        sys.exit("task_record: task history response exceeded its byte bound; no record sent")
    try:
        reply = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError):
        sys.exit("task_record: task history response is invalid; no record sent")
    if not isinstance(reply, dict) or reply.get("ok") is not True or not isinstance(reply.get("data"), dict):
        sys.exit("task_record: task history response is incomplete; no record sent")
    return reply["data"], len(raw)


def read_execution_history(args):
    """Read a complete bounded event tail and its referenced task evidence from the Runtime."""
    token = read_credential(args)

    events, _ = _runtime_json(args, "/events?after=0&limit=1000", token)
    head = events.get("head")
    first_page = events.get("events")
    if not isinstance(head, int) or isinstance(head, bool) or head < 0 or not isinstance(first_page, list):
        sys.exit("task_record: task event history is malformed; no record sent")
    if head > MAX_HISTORY_EVENTS:
        sys.exit("task_record: task event history exceeds its event bound; no record sent")
    history = list(first_page)
    after = history[-1].get("sequence") if history and isinstance(history[-1], dict) else 0
    if len(history) > 1000 or len(history) != min(head, 1000):
        sys.exit("task_record: task event history is incomplete; no record sent")
    if any(not isinstance(event, dict) or event.get("sequence") != expected
           for expected, event in enumerate(history, start=1)):
        sys.exit("task_record: task event history has a sequence gap; no record sent")
    for _ in range(MAX_HISTORY_PAGES - 1):
        if after == head:
            break
        if not isinstance(after, int) or after <= 0:
            sys.exit("task_record: task event history is incomplete; no record sent")
        page, _ = _runtime_json(args, f"/events?after={after}&limit=1000", token)
        if page.get("head") != head or not isinstance(page.get("events"), list) or not page["events"]:
            sys.exit("task_record: task event history changed or is incomplete; no record sent")
        next_page = page["events"]
        if len(history) + len(next_page) > MAX_HISTORY_EVENTS:
            sys.exit("task_record: task event history exceeds its event bound; no record sent")
        for expected, event in enumerate(next_page, start=after + 1):
            if not isinstance(event, dict) or event.get("sequence") != expected:
                sys.exit("task_record: task event history has a sequence gap; no record sent")
        history.extend(next_page)
        after = next_page[-1]["sequence"]
    if after != head or len(history) != head:
        sys.exit("task_record: task event history is incomplete; no record sent")

    relevant = []
    for event in history:
        if (not isinstance(event, dict) or not isinstance(event.get("kind"), dict)
                or not isinstance(event.get("actor"), dict)
                or not isinstance(event["actor"].get("id"), str)):
            sys.exit("task_record: task event history is malformed; no record sent")
        if event.get("actor", {}).get("id") != args.lane:
            continue
        kind = event["kind"].get("data", {}).get("kind") if event["kind"].get("type") == "signal_recorded" else None
        if kind in ("task.claimed", "task.pr_opened", "task.released", "task.heartbeat",
                    "task.merged", "task.closed"):
            relevant.append((event, kind))
    if len(relevant) > MAX_HEARTBEAT_EVIDENCE_READS:
        sys.exit("task_record: task history requires too many evidence reads; no record sent")
    evidence_docs = {}
    total_bytes = 0
    for event, kind in relevant:
        refs = event.get("evidenceRefs")
        if not isinstance(refs, list) or not refs or not isinstance(refs[0], dict) or not isinstance(refs[0].get("evidenceId"), str):
            sys.exit("task_record: stored task evidence reference is missing; no record sent")
        evidence_id = refs[0]["evidenceId"]
        if evidence_id not in evidence_docs:
            data, size = _runtime_json(args, f"/evidence/{urllib.parse.quote(evidence_id, safe='')}", token)
            total_bytes += size
            if total_bytes > MAX_TOTAL_EVIDENCE_BYTES:
                sys.exit("task_record: task evidence exceeds its total byte bound; no record sent")
            content = data.get("content")
            try:
                evidence_docs[evidence_id] = json.loads(content) if isinstance(content, str) else None
            except json.JSONDecodeError:
                evidence_docs[evidence_id] = None
            if not isinstance(evidence_docs[evidence_id], dict):
                sys.exit("task_record: stored task evidence is unreadable; no record sent")
    return [(event, kind, evidence_docs[event["evidenceRefs"][0]["evidenceId"]]) for event, kind in relevant]


def heartbeat_document(args, now):
    """The heartbeat record for the lane's open pre-PR claim, sent without reading history (#1556).

    A lane credential may record but not read the execution's history, so a read before the write
    refused every heartbeat (HTTP 401) and every waiting lane read as Silent. The Runtime is the
    one authority for both rules (`validate_heartbeat` over trusted history: an open pre-PR claim,
    and one heartbeat per 300 s, #1147); its refusal is the answer the lane reads. The revision is
    the 300-second window of `now`, so a retry inside the window is the same record (same key)
    and the next window is a new one."""
    stamp = datetime.datetime.strptime(now, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc)
    doc = {"schema": "graphhelm-task-event-v1", "taskId": f"issue-{args.issue}",
           "revision": int(stamp.timestamp()) // 300, "at": now, "lane": args.lane}
    # #1556: an optional reason says what the waiting lane is waiting on; the card shows it.
    if args.reason:
        if (len(args.reason) != 1 or not args.reason[0].strip() or len(args.reason[0]) > 500
                or not args.reason[0].isprintable()):
            sys.exit("task_record: heartbeat takes at most one nonempty printable --reason of at most 500 characters")
        doc["reason"] = args.reason[0]
    return doc


def send_opening(args, doc, now):
    code, signal_id, reply = send(args, doc, now)
    errors = {d.get("code") for d in reply.get("diagnostics", []) if d.get("severity") == "error"}
    words = [key for key in ("title", "summary") if key in doc]
    # #1223: a Runtime built before #1194 refuses `leaseSeconds` too. Only the DEFAULT lease joins the
    # retry; a lease the lane asked for is never silently dropped.
    if getattr(args, "lease_defaulted", False) and "leaseSeconds" in doc:
        words.append("leaseSeconds")
    # #1220: an old Runtime refuses an unknown key as a refusal of the whole document, at
    # `/signal/description`; a refusal that points at a field (the holder refusal, at
    # `/signal/description/taskId`) is about this claim, not the Runtime's age, and is not resent.
    paths = {d.get("path") for d in reply.get("diagnostics", []) if d.get("severity") == "error"}
    if code == 1 and errors == {"GHCLI003_SIGNAL_INVALID"} and paths == {"/signal/description"} and words:
        # #498: a Runtime built before #486 refuses these keys. The step itself matters more than
        # its words, so it is sent again without them, loudly: an old Runtime must be noticed.
        print(f"task_record: warning: the Runtime refused {signal_id} with GHCLI003. It may predate task "
              f"titles (#486) or claim leases (#1194), so the step is sent again without {'/'.join(words)}; if "
              f"that lands, restart the Runtime on a current build. GHCLI003 also covers other defects, so a "
              f"second refusal is reported as is.",
              file=sys.stderr)
        code, signal_id, reply = send(args, {k: v for k, v in doc.items() if k not in words}, now)
    return code, signal_id, reply


def send(args, doc, now, attachments=None):
    """POSTs one record; returns (0 ok / 1 refused / 2 already recorded, signal id, reply)."""
    # The id and key are the record's content without its timestamp: the same step sent again is
    # the same key (a retry), and any change (a new head, a second reviewer, a changed verdict) is
    # a new key, so a GHE003 conflict on it can only be a retry of this exact record.
    content = json.dumps({k: v for k, v in doc.items() if k != "at"}, sort_keys=True, separators=(",", ":"))
    digest = hashlib.sha256("\n".join((args.lane, args.kind, content)).encode()).hexdigest()[:16]
    signal_id = f"proof-{args.proof_digest[:58]}" if args.kind == "proof_recorded" else f"{args.lane}-{doc['taskId']}-{args.kind}-{digest}"
    if len(signal_id) > 64:
        # Keep accepted keys stable; the digest still covers the full lane, kind and record.
        signal_id = f"{signal_id[:47]}-{digest}"
    evidence = args.comment_url or (f"https://github.com/{args.repo}/pull/{args.pr}" if args.pr
                                    else f"https://github.com/{args.repo}/issues/{args.issue}" if args.issue
                                    else f"https://github.com/{args.repo}/labels/{WAVE_LABEL}")
    body = {"signal": {"id": signal_id, "type": f"task.{args.kind}",
                       "source": {"type": "user", "id": args.lane}, "severity": "low",
                       "emittedAt": now, "evidence": [evidence],
                       "description": json.dumps(doc, separators=(",", ":"), ensure_ascii=args.kind != "proof_recorded")}}
    if attachments:
        body["attachments"] = attachments
    url = f"{args.url.rstrip('/')}/v1/executions/{urllib.parse.quote(args.execution, safe='')}/signal"
    headers = {"Content-Type": "application/json", "Idempotency-Key": signal_id,
               "X-GraphHelm-Actor": args.lane,
               "X-GraphHelm-Actor-Type": "owner" if args.kind == "lane_retired" else "agent"}
    if urllib.parse.urlsplit(url).hostname not in LOOPBACK:
        sys.exit(f"task_record: refusing {args.url}: the agent token is sent only to a loopback Runtime")
    if args.dry_run:
        print(json.dumps({"url": url, "headers": headers, "body": body}, indent=1))
        return 3, signal_id, {}
    token = read_owner_token(args) if args.kind == "lane_retired" else read_credential(args)
    request = urllib.request.Request(url, data=json.dumps(body).encode(), method="POST",
                                     headers={**headers, "Authorization": f"Bearer {token}"})
    # GHE001: another writer appended between the Runtime's read and this append; the same body
    # under the same key is safe to send again.
    # #1526: a read timeout can follow a committed append. The key is the record's content, so
    # sending it again either lands it or answers GHE003 ("already recorded"); never a failure.
    attempts = 2 if args.kind == "review_activity" else 1 if args.kind == "proof_recorded" else 3
    for attempt in range(attempts):
        try:
            with _urlopen(request, timeout=30) as response:
                reply = json.load(response)
        except TimeoutError:
            if attempt == attempts - 1:
                count = "twice" if attempts == 2 else "three times"
                sys.exit(f"task_record: {args.url} timed out {count}; the record may or may not have landed, "
                         "run the same command again to learn which")
            continue
        except urllib.error.HTTPError as error:
            if 300 <= error.code < 400:
                sys.exit(f"task_record: {args.url} answered with a redirect (HTTP {error.code}); "
                         "the agent token is never sent to a redirect target, no record sent")
            reply = json.loads(error.read() or b"{}")
        except urllib.error.URLError as error:
            sys.exit(f"task_record: no Runtime at {args.url}: {error.reason}")
        retry_codes = set() if args.kind == "proof_recorded" else {"GHE001_SEQUENCE_CONFLICT"}
        if args.kind == "review_activity":
            # A racing append may check its key before its sequence. Re-enter the sealed
            # verifier with this SAME request once; GHE003 itself never means success.
            retry_codes.add("GHE003_IDEMPOTENCY_CONFLICT")
        if not any(d.get("code") in retry_codes for d in reply.get("diagnostics", [])):
            break
    ok = reply.get("ok") is True
    codes = {d.get("code") for d in reply.get("diagnostics", []) if d.get("severity") == "error"}
    if not ok and codes == {"GHE003_IDEMPOTENCY_CONFLICT"} and args.kind != "review_activity":
        # The key is this record's content, so a conflict on it is this record already committed
        # with an earlier timestamp. #1548: for a merged or closed record, prove it against the
        # stored one; a different payload is never "already recorded".
        if args.kind in ("merged", "closed"):
            refuse_unless_stored_equal(args, doc)
        return 2, signal_id, reply
    return (0 if ok else 1), signal_id, reply


def refuse_unless_stored_equal(args, doc):
    """#1548: the Runtime answered GHE003 for this key; exit loudly unless the stored record is this one.

    The store is append-only: a stored record with another payload (a bad --merge-sha) stays, and
    the correction is a new event, so the operator must see the mismatch, not "already recorded".
    """
    wanted = {k: v for k, v in doc.items() if k != "at"}
    stored = []
    # #1556: a lane credential cannot read history (401). Say what that leaves unknown, never
    # "heartbeat history", and never report the record as already recorded.
    args.read_context = (f"the Runtime answered GHE003 for this {args.kind} record of {doc['taskId']} "
                         f"PR {doc.get('pr')}, but whether the stored record equals this one is UNVERIFIED and "
                         "nothing was changed: ")
    for _event, kind, evidence in read_execution_history(args):
        if kind != f"task.{args.kind}":
            continue
        try:
            record = json.loads(evidence.get("description", ""))
        except (TypeError, json.JSONDecodeError):
            continue
        if isinstance(record, dict) and record.get("taskId") == doc["taskId"] and record.get("pr") == doc.get("pr"):
            if {k: v for k, v in record.items() if k != "at"} == wanted:
                return
            stored.append(record)
    shown = "; ".join(f"mergeSha={r.get('mergeSha')} closes={r.get('closes')}" if args.kind == "merged"
                      else f"reason={r.get('reason')}" for r in stored) or "no matching record found"
    sys.exit(f"task_record: the Runtime answered GHE003 but the stored {args.kind} record for {doc['taskId']} "
             f"PR {doc.get('pr')} differs from this one (stored: {shown}). Nothing was changed; the store is "
             "append-only. Not reported as already recorded.")


def report(code, signal_id, reply):
    if code == 3:  # --dry-run printed the request
        return 0
    if code == 2:
        print(f"already recorded {signal_id}")
        return 0
    print(f"{'recorded' if code == 0 else 'REFUSED'} {signal_id}")
    for d in reply.get("diagnostics", []):
        if d.get("severity") == "error":
            print(f"  {d.get('code')} {d.get('path')}: {d.get('message')}")
    # #2384: an admitted record can carry advisory warnings (a second reviewer on one head).
    data = reply.get("data")
    for warning in (data.get("warnings") or []) if isinstance(data, dict) else []:
        print(f"task_record: warning: {warning}", file=sys.stderr)
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
