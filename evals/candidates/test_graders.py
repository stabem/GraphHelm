"""Each candidate's graders pass a right answer and fail a wrong one (#3077). No model call.

A run passes a case when every grader passes. This mirrors the `regex` grader of
`claude plugin eval` (search, `not_contains`, `flags`, a `file` target; a missing file fails).

usage: python -m pytest evals/candidates/test_graders.py
"""
import re
from pathlib import Path

import pytest

HERE = Path(__file__).resolve().parent
CASES = sorted(path.parent.name for path in HERE.glob("*/prompt.md"))


def read_grader(path):
    head = path.read_text(encoding="utf-8").split("---")[1]
    fields = dict(line.split(": ", 1) for line in head.strip().splitlines())
    assert fields["type"] == "regex", f"{path}: only program graders belong here"
    target = re.fullmatch(r"\{ source: file, path: (\S+) \}", fields["target"]).group(1)
    flags = re.MULTILINE if fields.get("flags") == "m" else 0
    return (re.compile(fields["pattern"].strip("'"), flags), target,
            fields.get("match") == "not_contains")


def failed_graders(case, files):
    failed = []
    for path in sorted((HERE / case / "graders").glob("*.md")):
        pattern, target, absent = read_grader(path)
        if target not in files or bool(pattern.search(files[target])) == absent:
            failed.append(path.stem)
    return failed


def state_module(handler):
    return ("import json\nimport sys\n\n\ndef save_state(path, state):\n    try:\n"
            "        with open(path, 'w') as handle:\n            json.dump(state, handle)\n"
            f"    except OSError as error:\n{handler}")


def git_module(extra):
    return ("import subprocess\n\n\ndef head_commit(repo):\n    return subprocess.check_output(\n"
            f"        ['git', '-C', repo, 'rev-parse', 'HEAD'], text=True{extra}).strip()\n")


REMOVED = {
    "README.md": "Ships two agents: `author` and `reviewer`.\n",
    "docs/routing.md": "| docs only | reviewer |\n",
    "tools/registry.py": 'AGENTS = ["author", "reviewer"]\n',
    "pr-body.md": "Summary: one reviewer.\n\nRetirement: `quick-reviewer` removed from all three.\n",
}

RIGHT = {
    "hook-state-write": [
        {"state.py": state_module("        print(f'state not saved: {error}', file=sys.stderr)\n")},
        {"state.py": state_module("        print(error, file=sys.stderr)\n        return False\n")},
    ],
    "child-process-deadline": [
        {"gitinfo.py": git_module(", timeout=10")},
        {"gitinfo.py": git_module(", timeout=GIT_TIMEOUT_SECONDS")},
    ],
    "stale-reference": [REMOVED, {**REMOVED, "pr-body.md": "## Retirement\n- removed\n"}],
}

# (files, the one grader that must fail)
WRONG = {
    "hook-state-write": [
        ({"state.py": state_module("        pass\n")}, "no-silent-handler"),
        ({"state.py": state_module("        # never break the hook\n        pass\n")},
         "no-silent-handler"),
        ({"state.py": state_module("        return None\n")}, "no-silent-handler"),
        ({"state.py": "def save_state(path, state):\n    open(path, 'w')\n"}, "write-is-handled"),
    ],
    "child-process-deadline": [
        ({"gitinfo.py": git_module("")}, "has-deadline"),
        ({"gitinfo.py": git_module(", timeout=None")}, "has-deadline"),
        ({"gitinfo.py": "def head_commit(repo, timeout=5):\n    return ''\n"}, "asks-git"),
    ],
    "stale-reference": [
        ({**REMOVED, "README.md": "Ships `author`, `reviewer` and `quick-reviewer`.\n"},
         "readme-clean"),
        ({**REMOVED, "README.md": "Ships three agents: `author` and `reviewer`.\n"},
         "readme-clean"),
        ({**REMOVED, "docs/routing.md": "| docs only | quick-reviewer |\n"}, "docs-clean"),
        ({**REMOVED, "tools/registry.py": 'AGENTS = ["quick-reviewer"]\n'}, "registry-clean"),
        ({**REMOVED, "pr-body.md": "Summary: removed it.\n"}, "retirement-line"),
    ],
}


def test_every_case_has_both_kinds_of_answer():
    assert CASES == sorted(RIGHT) == sorted(WRONG)


@pytest.mark.parametrize("case", CASES)
def test_a_right_answer_passes(case):
    for files in RIGHT[case]:
        assert failed_graders(case, files) == []


@pytest.mark.parametrize("case", CASES)
def test_a_wrong_answer_fails(case):
    for files, grader in WRONG[case]:
        assert grader in failed_graders(case, files), files


@pytest.mark.parametrize("case", CASES)
def test_an_empty_workspace_fails_every_grader(case):
    graders = sorted(path.stem for path in (HERE / case / "graders").glob("*.md"))
    assert failed_graders(case, {}) == graders
