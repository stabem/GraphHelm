"""Which card a Keel hook reads: the branch's card, its merge base and the git layout they come from.

Both the graphhelm and the keel plugin ship this file, byte for byte.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0

CARD = Path(".graphhelm") / "keel-card.json"
# #1548: a branch issue-<N>-... that has .graphhelm/cards/issue-<N>.json uses that card.
ISSUE_BRANCH = re.compile(r"^issue-(\d+)(?:-|$)")


BASES = ("origin/main", "main", "origin/master", "master")


def _git(repo: Path, *args: str) -> str:
    """git's output decoded as UTF-8, on every OS and whatever the locale: git prints file names in
    it. A byte that is not UTF-8 (a file's content in a diff) survives as a surrogate."""
    return subprocess.run(["git", "-C", str(repo), *args], capture_output=True, encoding="utf-8",
                          errors="surrogateescape", check=True, timeout=10, creationflags=NO_WINDOW).stdout


def _names(repo: Path, command: str, *args: str) -> list[str]:
    """The paths a git command lists, as they are on disk: with `-z` git neither quotes nor
    escapes them."""
    return [name for name in _git(repo, command, "-z", *args).split("\0") if name]


SHA = re.compile(r"[0-9a-f]{40}(?:[0-9a-f]{24})?")
BASE_REFS = {"origin/main": "refs/remotes/origin/main", "main": "refs/heads/main",
             "origin/master": "refs/remotes/origin/master", "master": "refs/heads/master"}
MERGE_BASE_CACHE = Path(".graphhelm") / "cache" / "merge-base.json"


def git_dirs(start: Path) -> tuple[Path, Path, Path] | None:
    """#1278: (work tree top, git dir, common dir) read from the `.git` file or directory, with no
    git process. None when the layout is not the plain one; the caller then asks git."""
    try:
        start = start.resolve()
        for top in (start, *start.parents):
            dot = top / ".git"
            if dot.is_dir():
                gitdir = dot
            elif dot.is_file():
                text = dot.read_text(encoding="utf-8").strip()
                if not text.startswith("gitdir:"):
                    return None
                gitdir = Path(text[len("gitdir:"):].strip())
                gitdir = gitdir if gitdir.is_absolute() else (top / gitdir).resolve()
            else:
                continue
            common = gitdir
            pointer = gitdir / "commondir"
            if pointer.is_file():
                common = (gitdir / pointer.read_text(encoding="utf-8").strip()).resolve()
            return (top, gitdir, common) if (gitdir / "HEAD").is_file() else None
    except (OSError, ValueError):
        return None
    return None


def _ref(gitdir: Path, common: Path, name: str, depth: int = 0) -> str | None:
    """The sha a ref names, from the loose ref files or `packed-refs`; None when unreadable."""
    if depth > 4:
        return None
    for root in (gitdir, common):
        path = root / name
        if path.is_file():
            value = path.read_text(encoding="utf-8").strip()
            if value.startswith("ref:"):
                return _ref(gitdir, common, value[4:].strip(), depth + 1)
            return value if SHA.fullmatch(value) else None
    packed = common / "packed-refs"
    if packed.is_file():
        for line in packed.read_text(encoding="utf-8").splitlines():
            sha, _, ref = line.partition(" ")
            if ref == name and SHA.fullmatch(sha):
                return sha
    return None


def read_branch(dirs: tuple[Path, Path, Path]) -> str | None:
    """The branch name from HEAD's symbolic ref, or None (detached, unreadable)."""
    try:
        value = (dirs[1] / "HEAD").read_text(encoding="utf-8").strip()
    except OSError:
        return None
    return value[len("ref: refs/heads/"):] if value.startswith("ref: refs/heads/") else None


def card_path(repo: Path, base: str | None = None, others: list[str] | None = None) -> Path:
    """The card the Keel hooks read, relative to `repo` (#1548). On a branch issue-<N>-... with
    .graphhelm/cards/issue-<N>.json present, that card; otherwise the legacy keel-card.json.
    #2735: with no legacy card, a detached checkout, or an issue branch whose own card is named
    issue-<N>-<what>.json, uses the one card the checkout adds since the merge base. `base` and
    `others` (the untracked list) are passed by a caller that already has them."""
    dirs = git_dirs(repo)
    branch = read_branch(dirs) if dirs else None
    match = ISSUE_BRANCH.match(branch or "")
    if match:
        per_issue = Path(".graphhelm") / "cards" / f"issue-{match.group(1)}.json"
        if (repo / per_issue).is_file():
            return per_issue
    if (repo / CARD).is_file() or not dirs or (branch and not match):
        return CARD  # a plain feature branch keeps the legacy card, with no extra git call
    return _changed_card(repo, match.group(1) if match else None, base, others) or CARD


def card_to_write(repo: Path, rel: Path) -> Path:
    """#3029: the card a "no card" message names. On an issue-<N> branch with no legacy card, the
    per-issue card, never the shared keel-card.json that every branch would then rewrite."""
    if rel != CARD or (repo / CARD).is_file():
        return rel
    dirs = git_dirs(repo)
    match = ISSUE_BRANCH.match((read_branch(dirs) if dirs else None) or "")
    return Path(".graphhelm") / "cards" / f"issue-{match.group(1)}.json" if match else rel


def _changed_card(repo: Path, issue: str | None, base: str | None,
                  others: list[str] | None) -> Path | None:
    """#2735: the one card this checkout adds or changes since the merge base. On an issue-<N>
    branch only issue-<N>.json or issue-<N>-*.json count (an unrelated card is not its card); on a
    detached checkout any card does. None when there are none or several: the caller keeps the
    legacy path."""
    base = base or _merge_base(repo)
    if base is None:
        return None
    own = re.compile(rf"\.graphhelm/cards/issue-{issue}(?:-[^/]*)?\.json" if issue
                     else r"\.graphhelm/cards/[^/]+\.json")
    try:
        names = set(_names(repo, "diff", "--name-only", base, "--", ".graphhelm/cards/"))
        names |= set(untracked(repo) if others is None else others)
    except (subprocess.SubprocessError, OSError):
        return None
    cards = sorted(n for n in names if own.fullmatch(n) and (repo / n).is_file())
    return Path(cards[0]) if len(cards) == 1 else None


def read_head(dirs: tuple[Path, Path, Path]) -> str | None:
    """HEAD's sha read from the git dir, or None (unborn branch, unreadable layout)."""
    _top, gitdir, common = dirs
    try:
        value = (gitdir / "HEAD").read_text(encoding="utf-8").strip()
        if value.startswith("ref:"):
            return _ref(gitdir, common, value[4:].strip())
        return value if SHA.fullmatch(value) else None
    except (OSError, ValueError):
        return None


def _merge_base_by_git(repo: Path) -> str | None:
    for base in BASES:
        try:
            return _git(repo, "merge-base", base, "HEAD").strip() or None
        except (subprocess.SubprocessError, OSError):
            continue
    return None


def _merge_base(repo: Path) -> str | None:
    """The merge base of HEAD with the first base ref that exists. #1278: cached under
    `.graphhelm/cache/` keyed by HEAD and that ref's sha, both read from files, so an unchanged
    branch costs no git process; any doubt asks git and does not cache."""
    dirs = git_dirs(repo)
    head = read_head(dirs) if dirs else None
    key = None
    if dirs and head:
        for base in BASES:
            sha = _ref(dirs[1], dirs[2], BASE_REFS[base])
            if sha:
                key = {"head": head, "base": base, "baseSha": sha}
                break
    cache = repo / MERGE_BASE_CACHE
    if key:
        try:
            data = json.loads(cache.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            data = None  # no readable cache: ask git
        if (isinstance(data, dict) and {name: data.get(name) for name in key} == key
                and SHA.fullmatch(str(data.get("mergeBase")))):
            return data["mergeBase"]
    found = _merge_base_by_git(repo)
    if key and found:
        try:
            cache.parent.mkdir(parents=True, exist_ok=True)
            ignore = cache.parent / ".gitignore"
            if not ignore.is_file():  # the cache never shows up as an untracked change
                ignore.write_text("*\n", encoding="utf-8")
            cache.write_text(json.dumps({**key, "mergeBase": found}), encoding="utf-8")
        except OSError:
            return found  # the cache only saves a git call: without it the next run asks again
    return found


def toplevel(cwd: Path) -> Path:
    """The work tree top: read from the `.git` layout, else `git rev-parse --show-toplevel`."""
    dirs = git_dirs(cwd)
    if dirs:
        return dirs[0]
    return Path(_git(cwd, "rev-parse", "--show-toplevel").strip())


def untracked(repo: Path) -> list[str]:
    """`git ls-files --others --exclude-standard`: read once per hook run and shared (#1278)."""
    return _names(repo, "ls-files", "--others", "--exclude-standard")
