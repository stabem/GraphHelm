"""Merge guard (#3072): in a project that asks for a mark, only a marked head is merged.

A project asks with `requiredMark` in `.graphhelm/keel-guard.json`. The written rule (what is matched, the
one accepted shape, which folder and repository are judged, and what is not seen) is stated once, in the
"Merge guard (hook)" section of `plugins/keel/README.md`. It is a seat belt, not a wall.

Both the graphhelm and the keel plugin ship this file, byte for byte.
"""
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

import keel_protected_paths as guard_file
from keel_card import NO_WINDOW

# For all gh calls of one hook run; hooks.json gives the hook twice this.
GUARD_SECONDS = 30.0

_START = r"(?<![^\s;&|<>(){}])"
_END = r"(?![^\s;&|<>(){}])"
MATCHED = re.compile(_START + "pr" + _END + r"[^\n]*?" + _START + "merge" + _END +
                     r"|(?i:pulls/[^\n]*?/merge\b|mergePullRequest|enablePullRequestAutoMerge"
                     r"|\bgh(?:\.exe|\.cmd)?[ \t]+pr[ \t]+[$@%])")
MERGE_TOOL = re.compile(r"mcp__.*(?:merge_pull_request|auto_merge)")

# PowerShell reads the typographic quotes as quotes too.
_CURLY = "\u2018-\u201f"
WORD = (r"""(?:'[^'%s]*'|"(?:[^"$`\\%s]|\\(?![$`"\\\r\n]))*"|[A-Za-z0-9_./:-]+)""" % (_CURLY, _CURLY))
LEADING_CD = r"cd[ \t]+(?P<cd>%s)[ \t]*&&[ \t]*" % WORD
ACCEPTED = re.compile(r"(?:%s)?gh[ \t]+pr[ \t]+merge[ \t]+(?P<number>[0-9]+)(?P<flags>(?:[ \t]+%s)+)"
                      % (LEADING_CD, WORD))
FLAGS = {"--squash": False, "--delete-branch": False, "--match-head-commit": True, "--repo": True,
         "--subject": True, "--body": True}  # True: takes a value
SHA = re.compile(r"[0-9a-fA-F]{40}")
REPO = re.compile(r"[A-Za-z0-9][A-Za-z0-9-]*/(?!\.\.?$)(?![^/]*\.git$)[A-Za-z0-9_.-]+")

DIRECTORY_CHANGE = re.compile(r"(?<![\w.-])(?:cd|pushd|popd|chdir|set-location|sl|push-location|pop-location)(?![\w.-])",
                              re.IGNORECASE)
AFTER_GH = re.compile(r"(?:(?<!\S)pr|gh(?:\.exe|\.cmd)?)(?=\s)(.*)")
_VALUE = r"([^\s;&|<>()]+)"
REPO_FLAG = re.compile(r"(?<!\S)(?:-[A-Za-z]*R|--repo)(?:[ \t]*=)?[ \t]*" + _VALUE)
REPO_ENV = re.compile(r"GH_REPO[ \t]*=[ \t]*" + _VALUE, re.IGNORECASE)
PULL_PATH = re.compile(r"([^\s;&|<>()]*)pulls/[^\s]*?/merge", re.IGNORECASE)
REPOS_PREFIX = re.compile(r"(?:.*[/=:])?repos/([^/]+/[^/]+)/")
PULL_URL = re.compile(r"://\S*/pull/")

FORM = ("The one form that passes: gh pr merge <number> --squash --match-head-commit <40-hex head sha>, "
        "alone or after one `cd <literal path> &&` (Windows PowerShell 5.1 has no &&: run it alone), "
        "optionally with -R owner/name, --delete-branch, --subject <text>, --body <text>. If this command "
        "merges nothing and only quotes the words, put the text in a file and pass its path.")


class _Refused(Exception):
    pass


def flatten(command):
    """The text the written rule reads."""
    text = re.sub(r"[\\`]\r?\n", "", command)
    text = re.sub(r"\$(?=['\"])", "", text)
    return re.sub("['\"\\\\`%s]" % _CURLY, "", text)


def _unquoted(word):
    return word[1:-1] if word[:1] in ("'", '"') else word


def accepted(command):
    """{cd, number, sha, repo} when the whole command is the one accepted shape, else None."""
    found = ACCEPTED.fullmatch(command.strip())
    if not found:
        return None
    words = [_unquoted(word) for word in re.findall(WORD, found["flags"])]
    values = {}
    while words:
        flag = words.pop(0)
        flag = "--repo" if flag == "-R" else flag
        if flag not in FLAGS or flag in values or (FLAGS[flag] and not words):
            return None
        values[flag] = words.pop(0) if FLAGS[flag] else True
    sha, repo = values.get("--match-head-commit"), values.get("--repo")
    if "--squash" not in values or not sha or not SHA.fullmatch(sha) or (repo is not None and not REPO.fullmatch(repo)):
        return None
    cd = _unquoted(found["cd"]) if found["cd"] else None
    return {"cd": cd, "number": found["number"], "sha": sha, "repo": repo}


def _directory(path, cwd):
    """The folder `cd path` reaches from `cwd`, or None when there is none now."""
    if os.name == "nt":
        path = re.sub(r"^/([A-Za-z])(?=/|$)", r"\1:/", path)
    full = os.path.normpath(os.path.join(cwd, path))
    return full if os.path.isdir(full) else None


def _text_folder(command, cwd):
    """For a command outside the accepted shape: the session's folder, or that of one leading `cd`."""
    lead = re.match(r"\s*" + LEADING_CD, command)
    if DIRECTORY_CHANGE.search(flatten(command[lead.end():] if lead else command)):
        return None
    return _directory(_unquoted(lead["cd"]) if lead else ".", cwd)


def _named_repositories(text):
    """Every repository the text names; raises when one is not a plain owner/name."""
    if PULL_URL.search(text):
        raise _Refused("cannot tell which repository a pull request URL means; name it with -R owner/name")
    named = REPO_ENV.findall(text)
    for line in text.splitlines():
        after = AFTER_GH.search(line)
        if after:
            named += REPO_FLAG.findall(after[1])
    for prefix in PULL_PATH.findall(text):
        literal = REPOS_PREFIX.fullmatch(prefix)
        named.append(literal[1] if literal else prefix + "pulls/")
    for repo in named:
        if not REPO.fullmatch(repo):
            raise _Refused("cannot tell which repository `%s` names; only a plain owner/name counts" % repo[:80])
    return sorted(set(named))


def _mark(data):
    mark = data.get("requiredMark")
    if mark is not None and not (isinstance(mark, str) and mark.strip()):
        raise _Refused("requiredMark in %s is not a non-empty string" % guard_file.GUARD_FILE)
    return mark


def _folder_mark(folder):
    """The mark the checkouts around `folder` ask for, or None when none does."""
    unread = False
    for repo in guard_file._checkouts(Path(os.path.realpath(folder)) / "_"):
        copies, failed = guard_file._copies(repo)
        unread = unread or failed
        for data in copies:
            if _mark(data):
                return _mark(data)
    if unread:
        raise _Refused("%s of this project could not be read" % guard_file.GUARD_FILE)
    return None


def _gh(args, directory, deadline):
    """(exit code, stdout, stderr) of one gh call. Files, not pipes: a grandchild cannot hold the read."""
    names = ("gh.exe", "gh.cmd") if os.name == "nt" else ("gh",)
    executable = guard_file.find_program(*names)
    left = deadline - time.monotonic()
    if left <= 0:
        raise _Refused("GitHub did not answer in time")
    environment = {**os.environ, "GH_PROMPT_DISABLED": "1", "GH_NO_UPDATE_NOTIFIER": "1"}
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        child = subprocess.Popen([executable, *args], cwd=directory, env=environment, stdin=subprocess.DEVNULL,
                                 stdout=out, stderr=err, creationflags=NO_WINDOW)
        try:
            code = child.wait(timeout=left)
        except subprocess.TimeoutExpired:
            child.kill()
            raise _Refused("GitHub did not answer in time")
        out.seek(0)
        err.seek(0)
        return code, out.read().decode("utf-8", "replace"), err.read().decode("utf-8", "replace")


def _repository_mark(repo, directory, deadline):
    """The mark the repository's default branch asks for; None only when the file is proven absent."""
    path = "repos/%s/contents/%s" % (repo, guard_file.GUARD_FILE)
    code, out, err = _gh(["api", "-H", "Accept: application/vnd.github.raw+json", path], directory, deadline)
    if code == 0:
        return _mark(guard_file._parse(out))
    # A 404 says "no such file" only when the repository itself answers.
    if "(HTTP 404)" in err and _gh(["api", "repos/" + repo], directory, deadline)[0] == 0:
        return None
    raise _Refused("cannot read %s of %s: %s" % (guard_file.GUARD_FILE, repo, (err or out).strip()[:200]))


def _require_green(repo, sha, mark, directory, deadline):
    # Without -R, gh fills {owner}/{repo} from the folder, as the merge itself would.
    path = "repos/%s/commits/%s/status?per_page=100" % (repo or "{owner}/{repo}", sha)
    code, out, err = _gh(["api", path], directory, deadline)
    if code != 0:
        raise _Refused("cannot read the status of %s: %s" % (sha[:8], (err or out).strip()[:200]))
    marked = [entry for entry in json.loads(out)["statuses"] if entry.get("context") == mark]
    override = 'The owner overrides with: python tools/reached-tests/pr_mark.py --override <PR> --reason "<why>"'
    if not marked:
        raise _Refused("head %s is not tested yet: it has no `%s` status. %s" % (sha[:8], mark, override))
    state = marked[0].get("state")
    if state != "success":
        raise _Refused("`%s` is %s on head %s: %s. %s" % (mark, state, sha[:8], marked[0].get("description"), override))


def _judge(folder, repos, form):
    """Raise _Refused when the merge may not run. `form` is None outside the accepted shape."""
    if folder is None:
        raise _Refused("cannot tell which folder this merge runs in")
    try:
        limit = min(GUARD_SECONDS, float(os.environ.get("KEEL_GUARD_SECONDS") or GUARD_SECONDS))
    except ValueError:
        limit = GUARD_SECONDS
    deadline = time.monotonic() + limit
    local = _folder_mark(folder)
    asked = [(repo, _repository_mark(repo, folder, deadline) or local) for repo in repos] or [(None, local)]
    asked = [(repo, mark) for repo, mark in asked if mark]
    if asked and not form:
        raise _Refused("this is not the accepted merge command, and the merged head needs `%s`" % asked[0][1])
    for repo, mark in asked:
        _require_green(repo, form["sha"], mark, folder, deadline)


def merge_refusal(tool, tool_input, cwd):
    """("unmarked", message) when this call may not merge, else None. A matched call that cannot be
    checked is refused."""
    cwd = cwd or os.getcwd()
    tool_input = tool_input if isinstance(tool_input, dict) else {}
    command = tool_input.get("command") if tool in ("Bash", "PowerShell") else None
    by_tool = isinstance(tool, str) and MERGE_TOOL.fullmatch(tool) and "disable" not in tool
    if not by_tool and not (isinstance(command, str) and MATCHED.search(flatten(command))):
        return None
    try:
        if by_tool:
            named = [tool_input.get("owner"), tool_input.get("repo")]
            repos = ["%s/%s" % tuple(named)] if any(named) else []
            if repos and not REPO.fullmatch(repos[0]):
                raise _Refused("cannot tell which repository this tool merges in")
            _judge(_directory(".", cwd), repos, form=None)
        else:
            form = accepted(command)
            if form:
                folder = _directory(form["cd"] or ".", cwd)
                _judge(folder, [form["repo"]] if form["repo"] else [], form)
            else:
                _judge(_text_folder(command, cwd), _named_repositories(flatten(command)), form=None)
        return None
    except _Refused as reason:
        return "unmarked", "Keel merge guard: %s. %s" % (str(reason).rstrip("."), FORM)
    except Exception as error:  # fail closed: a matched merge that cannot be checked does not run
        return "unmarked", "Keel merge guard: could not check this merge (%s). %s" % (type(error).__name__, FORM)
