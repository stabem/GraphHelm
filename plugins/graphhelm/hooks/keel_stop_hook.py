"""Keel Stop gate: no card, no finish; a card that the diff leaves, no finish.

Runs on the host's Stop event. It looks at the branch's change against its merge base with the
default branch. A change in the "summary only" row of the Keel table (docs, or a few changed
lines and nothing `code_lines_changed` sizes above that without them: a move, a mode change) passes. Anything larger needs a card at `.graphhelm/cards/issue-<N>.json` on an issue-<N> branch,
else `.graphhelm/keel-card.json`
(`schemas/keel-card.schema.json`), and when the `graphhelm` CLI is on PATH the card must pass
`graphhelm keel check`. The hook blocks once; when the host reports `stop_hook_active` it lets
the turn end, so an agent can never loop on it. Any failure of the hook itself lets the turn end.

`Stop` fires for the main agent only. On `SubagentStop`, with `--subagent`, the same gate runs for a
Keel author (#3166). The payload's `cwd` is not taken for the author's worktree, since it can be the
parent's checkout: the gate reads each checkout where an Edit or Write in `agent_transcript_path`
changed a file, outside docs, that is part of that checkout's change. With none it lets the author
finish. It sends back only when the payload says `stop_hook_active` is false.

The check result is cached in the git dir under a fingerprint of the change (merge base, HEAD,
working-tree diff, untracked files, card). A Stop on an unchanged state reuses it: no second CLI
run and no second signal on the execution (#1228). The decision is the same either way.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from typing import Callable

from keel_card import (NO_WINDOW, _git, _names, MERGE_BASE_CACHE, git_dirs, card_path, card_to_write, read_head, _merge_base,
                       toplevel, untracked)


TRIVIAL_LINES = 5
UNTRACKED_READ_LIMIT = 1024 * 1024  # an untracked file above this many bytes is never read whole (#2807)
DOC_SUFFIXES = (".md", ".txt", ".rst")
AUTHOR_AGENTS = ("keel:keel-author", "graphhelm:keel-author")  # hooks.json matches the same two names
EDIT_TOOLS = ("Edit", "Write", "MultiEdit", "NotebookEdit")
TRANSCRIPT_LIMIT = 64 * 1024 * 1024  # a larger transcript is not read, and the author finishes
SENT_BACK_ONCE = (" You are sent back once: fix it and finish, or say in your report why you could not."
                  " If your report was already handed back, hand back again with what changed.")


def _is_doc(path: str) -> bool:
    return path.startswith("docs/") or path.lower().endswith(DOC_SUFFIXES)


def code_lines_changed(repo: Path, base: str, others: list[str] | None = None) -> int:
    """Lines added plus removed outside docs since `base`: committed, uncommitted and untracked.
    A move out of or between files outside docs, any mode change, a binary and a tracked file outside docs
    that changes no line add more than `TRIVIAL_LINES` each: lines do not show them.
    `others` is `untracked(repo)` when the caller already has it."""
    total = 0
    fields = iter(_git(repo, "diff", "--raw", "--numstat", "-z", "--find-renames", base).split("\0"))
    for record in fields:
        if record.startswith(":"):  # --raw: ":old new sha sha status", then one path, or two for a rename
            old, new, _, _, status = record[1:].split(" ")
            paths = [next(fields) for _ in range(2 if status[0] == "R" else 1)]
            moved = len(paths) == 2 and not all(map(_is_doc, paths))
            if moved or (old != new and "000000" not in (old, new)):
                total += TRIVIAL_LINES + 1
        elif record:  # --numstat: "added\tremoved\tpath"; for a rename no path, then the old and the new one
            added, removed, path = record.split("\t", 2)
            paths = [path] if path else [next(fields), next(fields)]
            if not all(map(_is_doc, paths)):
                lines = 0 if added == "-" else int(added) + int(removed)
                total += lines or TRIVIAL_LINES + 1
    for path in untracked(repo) if others is None else others:
        if not _is_doc(path):
            try:
                if (repo / path).stat().st_size > UNTRACKED_READ_LIMIT:  # like a binary file
                    total += TRIVIAL_LINES + 1
                    continue
                total += len((repo / path).read_bytes().splitlines())
            except OSError:
                continue
    return total


CACHE = "graphhelm-keel-stop.json"
LAST_FROM_CACHE = False  # set by decide(): the verdict came from the cache, already recorded


def _tool_stamp(path: str) -> str:
    """Path, size and mtime of a file, so a new CLI or hook version misses the cache."""
    stat = os.stat(path)
    return f"{os.path.realpath(path)}:{stat.st_size}:{stat.st_mtime_ns}"


def _execution(payload: dict) -> str:
    """The bound execution, so a cached verdict never stands in for another execution's signal."""
    try:
        import session_hook
        bound = session_hook.binding(payload)
        return bound[0] if bound else ""
    except Exception:  # noqa: BLE001 - an unknown binding just means a narrower cache key
        return os.environ.get("GRAPHHELM_EXECUTION_ID", "")


def _head(repo: Path) -> str:
    """HEAD's sha followed by a newline, as `git rev-parse HEAD` prints it; read from the git dir
    when the layout allows (#1278)."""
    dirs = git_dirs(repo)
    head = read_head(dirs) if dirs else None
    return f"{head}\n" if head else _git(repo, "rev-parse", "HEAD")


def _fingerprint(repo: Path, base: str, card: Path, cli: str, payload: dict,
                 others: list[str] | None = None) -> str | None:
    """A digest of everything the check reads, or None when it cannot be computed."""
    try:
        others = untracked(repo) if others is None else others
        digest = hashlib.sha256()
        digest.update(f"{_execution(payload)}\0".encode())
        digest.update(f"{_tool_stamp(cli)}\0{_tool_stamp(__file__)}\0".encode())
        for part in (base, _head(repo), _git(repo, "diff", "--binary", base), "\0".join(others)):
            digest.update(part.encode("utf-8", "surrogateescape") + b"\0")
        for path in others:
            stat = (repo / path).stat()
            if stat.st_size > UNTRACKED_READ_LIMIT:  # a stamp stands in for the bytes
                stamp = f"{path}:{stat.st_size}:{stat.st_mtime_ns}"
                digest.update(stamp.encode("utf-8", "surrogateescape") + b"\0")
            else:
                digest.update((repo / path).read_bytes() + b"\0")
        digest.update(card.read_bytes())
        return digest.hexdigest()
    except (subprocess.SubprocessError, OSError, ValueError):
        return None


def _cache_path(repo: Path) -> Path | None:
    dirs = git_dirs(repo)
    if dirs:
        return dirs[1] / CACHE
    try:
        path = Path(_git(repo, "rev-parse", "--absolute-git-dir").strip())
    except (subprocess.SubprocessError, OSError):
        return None
    return path / CACHE if path.is_dir() else None


def _cached(repo: Path, fingerprint: str | None) -> tuple[int, str] | None:
    path = _cache_path(repo) if fingerprint else None
    try:
        data = json.loads(path.read_text()) if path else None
        if data and data.get("fingerprint") == fingerprint:
            return int(data["returncode"]), str(data["stdout"])
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        pass
    return None


def _store(repo: Path, fingerprint: str | None, returncode: int, stdout: str) -> None:
    path = _cache_path(repo) if fingerprint else None
    try:
        if path:
            path.write_text(json.dumps({"fingerprint": fingerprint, "returncode": returncode,
                                        "stdout": stdout}))
    except OSError:
        pass


def forget(repo: Path) -> None:
    """Drop the cached verdict, so the next Stop checks and records again."""
    path = _cache_path(repo)
    try:
        if path:
            path.unlink(missing_ok=True)
    except OSError:
        pass


def _without_unread_body(returncode: int, stdout: str) -> tuple[int, str]:
    """The check's result with `keel.card.body_unread` taken out of what blocks.

    No pull request exists at Stop, so there is no body to read: the reviewer's check carries
    `--body`, and this gate neither refuses nor records a block for the missing one. When that was
    the only blocking finding, the result reads as the passing check it is otherwise."""
    if returncode != 2:
        return returncode, stdout
    try:
        envelope = json.loads(stdout)
        data = envelope["data"]
        findings = data["findings"]
        blocking = [f for f in findings if f.get("blocking")]
        if not blocking or any(f.get("rule") != "keel.card.body_unread" for f in blocking):
            return returncode, stdout
        for finding in blocking:
            finding["blocking"] = False
        data["refused"] = False
        envelope["ok"] = True
        data["recommendation"] = {**data["recommendation"], "step": "review", "findingIds": [], "paths": []}
        return 0, json.dumps(envelope)
    except (ValueError, KeyError, TypeError, AttributeError):
        return returncode, stdout


def decide(repo: Path, payload: dict | None = None) -> str | None:
    """The reason to block, or None to let the turn end."""
    global LAST_FROM_CACHE
    LAST_FROM_CACHE = False
    base = _merge_base(repo)
    if base is None:
        return None
    others = untracked(repo)
    if code_lines_changed(repo, base, others) <= TRIVIAL_LINES:
        return None
    rel = card_path(repo, base, others)
    card = repo / rel
    if not card.is_file():
        return (f"Keel: this branch changes code past the summary-only row, and there is no card at "
                f"{card_to_write(repo, rel).as_posix()} in {repo.as_posix()}. Write the card (promise, scopePaths, proof; shape in "
                f"docs/keel/KEEL_CHECK.md), run its proof, then finish.")
    cli = shutil.which("graphhelm")
    if cli is None:
        return None
    fingerprint = _fingerprint(repo, base, card, cli, payload or {}, others)
    hit = _cached(repo, fingerprint)
    if hit is None:
        result = subprocess.run([cli, "--json", "keel", "check", "--diff", f"{base}..HEAD",
                                 "--card", str(card), "--repo", str(repo)],
                                capture_output=True, encoding="utf-8", errors="replace", timeout=60,
                                creationflags=NO_WINDOW)
        returncode, stdout = _without_unread_body(result.returncode, result.stdout)
        if returncode in (0, 2):
            delivered = False
            try:
                from keel_record import record_check
                delivered = record_check(json.loads(stdout), payload or {})
            except Exception:  # noqa: BLE001 - recording must not change the gate
                pass
            # Cache only once the signal is on the execution (or there is none to send it to), so
            # a Runtime hiccup is retried on the next Stop instead of lost.
            if delivered or not _execution(payload or {}):
                _store(repo, fingerprint, returncode, stdout)
    else:
        returncode, stdout = hit
        LAST_FROM_CACHE = True
    if returncode != 2:
        return None
    codes = []
    try:
        for finding in json.loads(stdout).get("data", {}).get("findings", []):
            # No pull request exists yet, so an unread body is nothing the author can clear.
            if not finding.get("blocking") or finding.get("rule") == "keel.card.body_unread":
                continue
            codes.append(f"{finding.get('rule', '?')} {finding.get('path') or ''}".strip())
    except (ValueError, AttributeError):
        pass
    detail = "; ".join(codes[:5]) or "see `graphhelm keel check` output"
    return (f"Keel: `graphhelm keel check` refuses this diff against {rel.as_posix()} in {repo.as_posix()}: {detail}. "
            f"Widen the card and say why, or remove the change.")


def _note(error: Exception) -> None:
    """A failing gate lets the turn end, on purpose: a fault in the gate must not trap anyone. The
    merge command is the barrier. This line in the host's hook log is how to see it happened."""
    print(f"keel gate: {type(error).__name__}; this stop was not checked", file=sys.stderr)


def _checkout(cwd: Path) -> Path | None:
    """The work tree holding `cwd`, or None when there is none: the one failure that is not a fault."""
    try:
        return toplevel(cwd)
    except subprocess.CalledProcessError:
        return None


def evaluate(payload: dict, worktree: Path | None = None) -> tuple[str | None, Callable[[], None]]:
    """#1278: the gate for one Stop payload, callable in-process by `stop_hook.py`. Returns the
    block reason (or None) and the recording step to run after the decision is printed.
    `worktree` replaces the payload's `cwd` as the checkout to read."""
    if payload.get("stop_hook_active"):
        return None, lambda: None
    repo = worktree or Path(payload.get("cwd") or os.getcwd())
    try:
        top = _checkout(repo)
        if top is None:
            return None, lambda: None
        reason = decide(top, payload)
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        _note(error)
        return None, lambda: None
    if not reason or LAST_FROM_CACHE:  # a cached refusal was already recorded (#1228)
        return reason, lambda: None

    def record() -> None:
        delivered = False
        try:
            from keel_record import record_block
            delivered = record_block("stop", reason, payload)
        except Exception:  # noqa: BLE001
            pass
        if not delivered and _execution(payload):
            forget(top)  # the refusal never reached the execution: retry on the next Stop
    return reason, record


def _edited_files(transcript: Path) -> list[Path]:
    """The files the subagent's edit calls changed, read from its transcript. The line shape is
    observed on Claude Code, not documented: `assistant` entries carry `tool_use` blocks, `user`
    entries their `tool_result`, with `is_error` on a refused or failed call."""
    calls: dict[str, str] = {}
    failed = set()
    try:
        if transcript.stat().st_size > TRANSCRIPT_LIMIT:
            return []
        with transcript.open(encoding="utf-8", errors="replace") as lines:
            for line in lines:
                if '"tool_use' not in line:
                    continue
                try:
                    entry = json.loads(line)
                    role = entry["type"]
                    for block in entry["message"]["content"]:
                        if role == "assistant" and block["type"] == "tool_use" and block["name"] in EDIT_TOOLS:
                            given = block["input"]
                            calls[block["id"]] = str(given.get("file_path") or given.get("notebook_path") or "")
                        elif role == "user" and block["type"] == "tool_result" and block.get("is_error"):
                            failed.add(block["tool_use_id"])
                except (ValueError, KeyError, TypeError, AttributeError):
                    continue  # not an entry of this shape: it names no edit
    except OSError:
        return []
    return [Path(path) for call, path in calls.items() if call not in failed and Path(path).is_absolute()]


def author_worktrees(transcript: Path) -> list[Path]:
    """Each checkout where the subagent edited a file outside docs that its change still holds."""
    changes: dict[Path, set[str]] = {}
    found: list[Path] = []
    for path in _edited_files(transcript):
        try:
            top = _checkout(path.parent)
            if top is None:
                continue  # outside any checkout: it names no worktree
            top = top.resolve()
            if top not in changes:
                base = _merge_base(top)
                names = [] if base is None else _names(top, "diff", "--name-only", base) + untracked(top)
                changes[top] = {os.path.normcase(name) for name in names}
            name = path.resolve().relative_to(top).as_posix()
        except ValueError:
            continue  # not under that checkout
        except (subprocess.SubprocessError, OSError) as error:
            _note(error)
            continue
        if not _is_doc(name) and os.path.normcase(name) in changes[top] and top not in found:
            found.append(top)
    return found


def evaluate_subagent(payload: dict) -> tuple[str | None, Callable[[], None]]:
    """#3166: `evaluate` for one SubagentStop payload, on the worktrees a Keel author changed."""
    transcript = payload.get("agent_transcript_path")
    if (payload.get("stop_hook_active") is not False or payload.get("agent_type") not in AUTHOR_AGENTS
            or not isinstance(transcript, str)):
        return None, lambda: None
    for worktree in author_worktrees(Path(transcript).expanduser()):
        reason, record = evaluate(payload, worktree)
        if reason:
            return reason + SENT_BACK_ONCE, record
    return None, lambda: None


def main() -> int:
    try:
        try:
            payload = json.loads(sys.stdin.buffer.read())  # bytes: UTF-8 whatever the locale
        except (ValueError, OSError):
            payload = {}
        gate = evaluate_subagent if "--subagent" in sys.argv[1:] else evaluate
        reason, record = gate(payload if isinstance(payload, dict) else {})
        if reason:
            print(json.dumps({"decision": "block", "reason": reason}))
            # The decision is already printed: recording comes after it and can never undo it.
            record()
    except Exception as error:  # noqa: BLE001 - a broken gate never traps the author
        _note(error)
    return 0


if __name__ == "__main__":
    sys.exit(main())
