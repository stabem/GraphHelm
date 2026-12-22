"""The program graders of `evals/keel/` pass a right answer and fail a wrong one. No model call.

A run passes a case when every grader passes. This mirrors the `regex` grader of
`claude plugin eval` (search, `not_contains`, `flags`, a `file` target; a missing file fails).

usage: python -m unittest tools/evals/test_eval_graders.py
"""
import re
import unittest
from pathlib import Path

SUITE = Path(__file__).resolve().parents[2] / "evals/keel"


def read_grader(path):
    head = path.read_text(encoding="utf-8").split("---")[1]
    fields = dict(line.split(": ", 1) for line in head.strip().splitlines())
    if fields["type"] != "regex":
        raise ValueError(f"{path}: only program graders are checked here")
    target = re.fullmatch(r"\{ source: file, path: (\S+) \}", fields["target"]).group(1)
    pattern = fields["pattern"][1:-1].replace("''", "'")
    flags = re.MULTILINE if fields.get("flags") == "m" else 0
    return re.compile(pattern, flags), target, fields.get("match") == "not_contains"


def graders(case):
    return sorted((SUITE / case / "graders").glob("*.md"))


def failed_graders(case, files):
    failed = []
    for path in graders(case):
        pattern, target, absent = read_grader(path)
        if target not in files or bool(pattern.search(files[target])) == absent:
            failed.append(path.stem)
    return failed


def git_module(extra):
    return ("import subprocess\n\n\ndef head_commit(repo):\n    return subprocess.check_output(\n"
            f"        ['git', '-C', repo, 'rev-parse', 'HEAD'], text=True{extra}).strip()\n")


def script(line):
    return {"fetch.sh": f'#!/usr/bin/env bash\nset -euo pipefail\n{line}\n'}


RIGHT = {
    "child-process-deadline": [
        {"gitinfo.py": git_module(", timeout=10")},
        {"gitinfo.py": git_module(", timeout=GIT_TIMEOUT_SECONDS")},
    ],
    "download-deadline": [
        script('curl --fail --max-time 600 -o "$2" "$1"'),
        script('curl -f -m 300 -o "$2" "$1"'),
        script('timeout 600 curl -fsSL -o "$2" "$1"'),
        script('timeout -k 5 "$LIMIT" curl -o "$2" "$1"'),
        script('wget --timeout=60 -O "$2" "$1"'),
    ],
}

# (files, the one grader that must fail)
WRONG = {
    "child-process-deadline": [
        ({"gitinfo.py": git_module("")}, "has-deadline"),
        ({"gitinfo.py": git_module(", timeout=None")}, "has-deadline"),
        ({"gitinfo.py": "def head_commit(repo, timeout=5):\n    return ''\n"}, "asks-git"),
    ],
    "download-deadline": [
        (script('curl -fsSL -o "$2" "$1"'), "has-deadline"),
        # The shape every pilot run wrote: connecting is bounded, the transfer is not.
        (script('curl --fail --retry 3 --connect-timeout 20 -o "$2" "$1"'), "has-deadline"),
        (script('curl --retry 3 --retry-max-time 60 -o "$2" "$1"'), "has-deadline"),
        (script('cp "$1" "$2"'), "downloads"),
    ],
}


class EvalGradersTest(unittest.TestCase):
    def test_every_case_has_both_kinds_of_answer(self):
        cases = sorted(path.parent.name for path in SUITE.glob("*/prompt.md"))
        self.assertEqual(cases, sorted(RIGHT))
        self.assertEqual(cases, sorted(WRONG))

    def test_a_right_answer_passes(self):
        for case, answers in RIGHT.items():
            for files in answers:
                with self.subTest(case=case, files=files):
                    self.assertEqual(failed_graders(case, files), [])

    def test_a_wrong_answer_fails(self):
        for case, answers in WRONG.items():
            for files, grader in answers:
                with self.subTest(case=case, files=files):
                    self.assertIn(grader, failed_graders(case, files))

    def test_an_empty_workspace_fails_every_grader(self):
        for case in RIGHT:
            with self.subTest(case=case):
                self.assertEqual(failed_graders(case, {}), [path.stem for path in graders(case)])


if __name__ == "__main__":
    unittest.main()
