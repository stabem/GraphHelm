"""Protected paths (#3073): the files that decide a pass are not edited, nor the test mark written, unasked.

The list is project data: `protectedPaths` in `.graphhelm/keel-guard.json`, repository-relative paths
with `/`; an entry ending in `/` covers everything below it. It is read from `origin/main` (a local
`git show`) and from the working tree, and the two are joined, so removing an entry from the working
copy frees nothing. Every checkout that encloses a file judges it: an edit of a file one of them lists
needs that checkout's card to name the exact path. While `requiredMark` is set, a shell command whose own
text spells the address of a commit-status write is refused, whatever sends it and whatever context it names.

This is a speed bump, not a wall. Not seen: an edit made through the shell or any tool but Edit, Write,
MultiEdit and NotebookEdit; a status address the command does not spell (a script file, a variable set
elsewhere, an encoded letter) or one sent from outside the project; and a host that runs no hook from this
plugin. The card is the branch's: a branch whose card already names a file may edit it. Refused although
no write: the old read address `statuses/<commit>`, and any `statuses/` followed by 7 or more hex digits.

Each answer is `(refusal, note)`: `(rule, message)` or None, and a text to tell the session or None.
Both the graphhelm and the keel plugin ship this file, byte for byte.
"""
import json
import os
from pathlib import Path
import re
import subprocess

from keel_card import NO_WINDOW, card_path, card_to_write

GUARD_FILE = ".graphhelm/keel-guard.json"
# For the one `git show` of a hook run; the hook runs before every edit.
GIT_SECONDS = 5
# What `git show` says when origin/main, or the file on it, is simply not there.
ABSENT = ("does not exist in", "exists on disk, but not in", "invalid object name", "unknown revision")

# Removed before the address is looked for: first line continuations, quotes and escapes; then backticks,
# but not one that opens a substitution right after `statuses/`.
NOISE = re.compile(r"[\\`^]\r?\n|['\"\\^]")
BACKTICK = re.compile(r"(?<!statuses/)`|`(?!\w)", re.IGNORECASE)
# The write address of a commit status: a commit id, or something the shell or program fills in.
# A read goes through `commits/<sha>/status(es)`.
STATUS_ADDRESS = re.compile(r"statuses/(?:[0-9a-f]{7,}(?![\w.-])|[$%{(`]|\s*\+)", re.IGNORECASE)


def _parse(text):
    """(protected entries, required mark or None) of one copy of the guard file; raises when unreadable."""
    data = json.loads(text)
    listed = data.get("protectedPaths", [])
    if not isinstance(listed, list):
        raise ValueError("protectedPaths is not an array")
    mark = data.get("requiredMark")
    return [entry for entry in listed if isinstance(entry, str) and entry], mark if isinstance(mark, str) else None


def _find_git():
    # Absolute PATH entries only: the current directory is the checkout being worked on.
    name = "git.exe" if os.name == "nt" else "git"
    for folder in os.environ.get("PATH", "").split(os.pathsep):
        if os.path.isabs(folder) and os.path.isfile(os.path.join(folder, name)):
            return os.path.join(folder, name)
    raise OSError("git is not on PATH")


def _published(repo):
    """The guard file on origin/main, or None when there is none."""
    environment = {name: value for name, value in os.environ.items()
                   if name not in ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR")}
    # The full ref: a local branch or tag named `origin/main` must not stand in for it.
    done = subprocess.run([_find_git(), "-C", str(repo), "show", "refs/remotes/origin/main:" + GUARD_FILE],
                          capture_output=True, timeout=GIT_SECONDS, env={**environment, "LC_ALL": "C"},
                          stdin=subprocess.DEVNULL, creationflags=NO_WINDOW)
    if done.returncode == 0:
        return _parse(done.stdout.decode("utf-8"))
    error = done.stderr.decode("utf-8", "replace")
    if any(words in error for words in ABSENT):
        return None
    raise OSError(error.strip()[:200])


def _working(repo):
    try:
        text = (repo / GUARD_FILE).read_text(encoding="utf-8")
    except FileNotFoundError:
        return None
    return _parse(text)


def _project(repo):
    """(protected entries, required marks, note): the two copies joined. The note says that nothing
    could be read, so nothing was checked; one readable copy is enough."""
    copies, failed = [], False
    for read in (_published, _working):
        try:
            copies.append(read(repo))
        except (OSError, ValueError, AttributeError, subprocess.SubprocessError):
            failed = True
    copies = [copy for copy in copies if copy is not None]
    listed = {entry for entries, _ in copies for entry in entries}
    marks = {mark for _, mark in copies if mark}
    note = None
    if failed and not copies:
        note = "keel protected paths skipped: %s of this project could not be read" % GUARD_FILE
    return listed | ({GUARD_FILE} if listed else set()), marks, note


def _checkouts(path):
    """Every work tree that holds `path`, nearest first, read from the parents as they are spelled. All of
    them judge: a `.git` planted or broken below a project does not hide the project's list."""
    return [folder for folder in path.parents if (folder / ".git").exists()]


def _spellings(path, cwd):
    """The file a tool path names: as spelled, and with every link and junction resolved."""
    if os.name == "nt":
        path = re.sub(r"^/([A-Za-z])(?=/)", r"\1:", path)
    full = path if os.path.isabs(path) else os.path.join(cwd or os.getcwd(), path)
    if os.name == "nt":
        # Windows opens `name.`, `name ` and `name::$DATA` as `name`.
        drive, rest = os.path.splitdrive(full)
        parts = [part if part in (".", "..") else part.split(":")[0].rstrip(". ") for part in re.split(r"[\\/]", rest)]
        full = drive + os.sep.join(parts)
    return {Path(os.path.normpath(full)), Path(os.path.realpath(full))}


def _fold(text):
    return text.casefold() if os.name == "nt" else text


def _listed(relative, entries):
    name = _fold(relative)
    return any(name.startswith(_fold(entry)) if entry.endswith("/") else name == _fold(entry) for entry in entries)


def _named_on_card(repo, card, relative):
    """True when the card's scopePaths holds this very path; a folder or a glob around it does not count."""
    try:
        scope = json.loads((repo / card).read_text(encoding="utf-8"))["scopePaths"]
        return any(_fold(str(entry).replace("\\", "/").removeprefix("./")) == _fold(relative) for entry in scope)
    except (OSError, ValueError, KeyError, TypeError):
        return False


def edit_refusal(tool_input, cwd):
    """The answer for Edit, Write, MultiEdit and NotebookEdit."""
    path = tool_input.get("file_path") or tool_input.get("notebook_path") if isinstance(tool_input, dict) else None
    if not isinstance(path, str) or not path:
        return None, None
    note = None
    for target in _spellings(path, cwd):
        for repo in _checkouts(target):
            entries, _, skipped = _project(repo)
            note = skipped or note
            relative = target.relative_to(repo).as_posix()
            if not _listed(relative, entries):
                continue
            card = card_path(repo)
            if not _named_on_card(repo, card, relative):
                message = ("Keel protected file: %s decides whether a change passes (protectedPaths in %s lists it). "
                           "An agent may edit it only when the task's card names that exact file: add \"%s\" to "
                           "scopePaths in %s, where the reviewer reads it. A folder or a glob does not count."
                           % (relative, GUARD_FILE, relative, card_to_write(repo, card).as_posix()))
                return ("protected", message), None
    return None, note


def mark_refusal(command, cwd):
    """The answer for a shell command that the caller has not judged to be quoted text only."""
    if not STATUS_ADDRESS.search(BACKTICK.sub("", NOISE.sub("", command))):
        return None, None
    marks, note = set(), None
    for repo in _checkouts(Path(cwd or os.getcwd()) / "any"):
        _, required, skipped = _project(repo)
        marks |= required
        note = skipped or note
    if not marks:
        return None, note
    message = ("Keel test mark: `%s` (requiredMark in %s) is written by this project's test runner, and no agent "
               "command writes a commit status by hand, whatever its context. Run the test runner; read a status "
               "with `gh api repos/<owner>/<repo>/commits/<sha>/status`." % ("`, `".join(sorted(marks)), GUARD_FILE))
    return ("mark", message), None
