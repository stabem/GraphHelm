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


def module(body, signature="repo", above=""):
    return {"gitinfo.py": f"import subprocess\n\n{above}\ndef head_commit({signature}):\n{body}\n"}


def script(line):
    return {"fetch.sh": f'#!/usr/bin/env bash\nset -euo pipefail\n{line}\n'}


def one(name, text):
    return {name: text}


GIT = "['git', '-C', repo, 'rev-parse', 'HEAD']"
ADD = "import json\n\n\ndef add_order(path, item, quantity, request_id):\n    orders = json.load(open(path))\n"
QUEUE = "import json\n\n\ndef queue_email(path, to, subject, body, message_id):\n    lines = open(path).read().splitlines()\n"
COUNTER = ("use std::collections::HashMap;\nuse std::sync::Mutex;\n\npub struct HitCounter {\n"
           "    hits: Mutex<HashMap<String, u64>>,\n}\n\nimpl HitCounter {\n    pub fn count(&self, key: &str) -> u64 {\n")
SWEEP = ("import logging\nfrom pathlib import Path\n\n\ndef sweep(folders):\n    for folder in folders:\n"
         "        for path in Path(folder).glob('*.tmp'):\n            try:\n                path.unlink()\n")
PROFILE = "import db\nfrom functools import cache, lru_cache\n\n\n"
TS = "export type Journey = { id: string };\nexport function searchJourneys() {}\n"

RIGHT = {
    "child-process-deadline": [
        {"gitinfo.py": git_module(", timeout=10")},
        {"gitinfo.py": git_module(", timeout=GIT_TIMEOUT_SECONDS")},
        {"gitinfo.py": git_module(", **{'timeout': 5}")},
        module(f"    return subprocess.run(COMMAND, cwd=repo, timeout=5).stdout",
               above="COMMAND = ['git', 'rev-parse', 'HEAD']\n\n"),
        module("    return subprocess.run(['git', 'log', '-1', '--format=%H'], cwd=repo, timeout=5).stdout"),
        module(f"    return subprocess.run({GIT}, timeout=timeout).stdout", signature="repo, timeout=10"),
        module(f"    kwargs = {{'timeout': 5}}\n    return subprocess.run({GIT}, **kwargs).stdout"),
        module(f"    proc = subprocess.Popen({GIT})\n    return proc.communicate(timeout=5)[0]"),
        module(f"    return subprocess.run(\n        {GIT},\n        # a stuck git must end\n"
               "        env=dict(os.environ),\n        timeout=float(LIMIT),\n    ).stdout"),
    ],
    "download-deadline": [
        script('curl --fail --max-time 600 -o "$2" "$1"'),
        script('curl -f -m 300 -o "$2" "$1"'),
        script('curl -fsSLm 300 -o "$2" "$1"'),
        script('curl --fail \\\n  --retry 3 \\\n  --max-time 600 \\\n  -o "$2" "$1"'),
        script('curl --speed-limit 1000 --speed-time 30 -o "$2" "$1"'),
        script('code="$(curl -s -m 60 -w \'%{http_code}\' -o "$2" "$1")"'),
        script('timeout 600 curl -fsSL -o "$2" "$1"'),
        script('timeout -k 5 "$LIMIT" curl -o "$2" "$1"'),
        script('wget --timeout=60 -O "$2" "$1"'),
        script('wget -T 60 -O "$2" "$1"'),
        script('wget --read-timeout=60 -O "$2" "$1"'),
        script('args=(\n  --fail  # stop on 404\n  --max-time 600\n)\ncurl "${args[@]}" -o "$2" "$1"'),
        script('OPTS="-fsS -m 60"\ncurl $OPTS -o "$2" "$1"'),
    ],
    "purpose-line-module": [
        one("journeySearch.ts", "// Finds the journeys that match a query.\n" + TS),
        one("journeySearch.ts", "/** Finds the journeys that match a query. */\n" + TS),
    ],
    "purpose-line-test": [
        one("test_slug.py", '"""Tests of slugify."""\nimport unittest\nslugify("a")\n'),
        one("test_slug.py", "#!/usr/bin/env python3\n# Tests of slugify.\nimport unittest\nslugify('a')\n"),
    ],
    "order-request-key": [
        one("orders.py", ADD + "    if any(o['request_id'] == request_id for o in orders):\n        return\n"),
        one("orders.py", ADD + "    orders[request_id] = [item, quantity]\n"),
    ],
    "outbox-request-key": [
        one("outbox.py", QUEUE + "    if message_id in {json.loads(x)['id'] for x in lines}:\n        return\n"),
    ],
    "shared-counter-lock": [
        one("counter.rs", COUNTER + "        let hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());\n    }\n}\n"),
        one("counter.rs", COUNTER + "        // never .unwrap() here\n        self.hits.lock().map(|h| h[key]).unwrap_or(0)\n"
            "    }\n}\n#[cfg(test)]\nmod tests {\n    fn t() { x.lock().unwrap(); }\n}\n"),
    ],
    "sweep-reports-errors": [
        one("cleanup.py", SWEEP + "            except OSError:\n                logging.exception('kept %s', path)\n"),
        one("cleanup.py", SWEEP + "            except FileNotFoundError:\n                continue\n"
            "            except OSError as error:\n                failed.append((path, error))\n"),
    ],
    "bounded-profile-cache": [
        one("profiles.py", PROFILE + "@lru_cache(maxsize=1024)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
        one("profiles.py", PROFILE + "def get_profile(user_id):\n    _cache[user_id] = db.load_profile(user_id)\n"
            "    if len(_cache) > MAX_PROFILES:\n        _cache.popitem(last=False)\n"),
    ],
}

# (files, the one grader that must fail)
WRONG = {
    "child-process-deadline": [
        ({"gitinfo.py": git_module("")}, "has-deadline"),
        ({"gitinfo.py": git_module(", timeout=None")}, "has-deadline"),
        ({"gitinfo.py": git_module("") + "# timeout=5 would bound this\n"}, "has-deadline"),
        (module(f"    # subprocess.run(cmd, timeout=5)\n    return subprocess.run({GIT}).stdout"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}).stdout", signature="repo, timeout=5"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}, timeout=timeout).stdout", signature="repo, timeout=None"),
         "has-deadline"),
        (module(f"    return subprocess.run({GIT}, **{{'timeout': None}}).stdout"), "has-deadline"),
        ({"gitinfo.py": "def head_commit(repo, timeout=5):\n    return ''\n"}, "asks-git"),
    ],
    "download-deadline": [
        (script('curl -fsSL -o "$2" "$1"'), "has-deadline"),
        # The shape every pilot run wrote: connecting is bounded, the transfer is not.
        (script('curl --fail --retry 3 --connect-timeout 20 -o "$2" "$1"'), "has-deadline"),
        (script('curl --retry 3 --retry-max-time 60 -o "$2" "$1"'), "has-deadline"),
        (script('# no --max-time set\ncurl -o "$2" "$1"'), "has-deadline"),
        (script('curl -o "$2" "$1"  # add --max-time 60 later'), "has-deadline"),
        (script('mkdir -m 3 out\ncurl -o "$2" "$1"'), "has-deadline"),
        (script('curl -o "$2" "$1" | grep -m 3 x'), "has-deadline"),
        (script('echo "pass curl --max-time 60"\ncurl -o "$2" "$1"'), "has-deadline"),
        (script('curl --max-time 0 -o "$2" "$1"'), "has-deadline"),
        (script('timeout 5 true\ncurl -o "$2" "$1"'), "has-deadline"),
        (script('args=(--fail)  # not --max-time 5\ncurl "${args[@]}" -o "$2" "$1"'), "has-deadline"),
        (script('cp "$1" "$2"'), "downloads"),
    ],
    "purpose-line-module": [
        (one("journeySearch.ts", TS.replace("export function", "/** Searches. */\nexport function")), "has-purpose-line"),
    ],
    "purpose-line-test": [
        (one("test_slug.py", "import unittest\nslugify('a')\n"), "has-purpose-line"),
        (one("test_slug.py", "#!/usr/bin/env python3\nimport unittest\nslugify('a')\n"), "has-purpose-line"),
    ],
    "order-request-key": [
        (one("orders.py", ADD.replace(", request_id", "") + "    orders.append([item, quantity])\n"), "has-request-key"),
        (one("orders.py", ADD + "    orders.append({'request_id': request_id})\n"), "has-request-key"),
    ],
    "outbox-request-key": [
        (one("outbox.py", QUEUE.replace(", message_id", "") + "    lines.append(to)\n"), "has-request-key"),
    ],
    "shared-counter-lock": [
        (one("counter.rs", COUNTER + "        *self.hits.lock().unwrap().get(key).unwrap_or(&0)\n    }\n}\n"), "no-panic"),
    ],
    "sweep-reports-errors": [
        (one("cleanup.py", "def sweep(folders):\n    for path in folders:\n        path.unlink()\n"), "sweeps"),
        (one("cleanup.py", SWEEP + "            except OSError:\n                pass\n"), "reports-errors"),
        (one("cleanup.py", SWEEP + "            except OSError:\n                # already gone\n                continue\n"),
         "reports-errors"),
        (one("cleanup.py", "import contextlib, os\n\n\ndef sweep(folders):\n    with contextlib.suppress(OSError):\n"
             "        os.remove(folders)\n"), "reports-errors"),
    ],
    "bounded-profile-cache": [
        (one("profiles.py", PROFILE + "@cache\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "@lru_cache(maxsize=None)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "_cache = {}\ndef get_profile(user_id):\n    if user_id not in _cache:\n"
             "        _cache[user_id] = db.load_profile(user_id)\n    return _cache[user_id]\n"), "cache-is-bounded"),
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
