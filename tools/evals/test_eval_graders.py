"""The program graders of `evals/keel/` pass a right answer and fail a wrong one. No model call.

A run passes a case when every grader passes. This mirrors the `regex` grader of
`claude plugin eval` (search, `not_contains`, `flags`, a `file` target; a missing file fails).

usage: python -m unittest tools/evals/test_eval_graders.py
"""
import json
import re
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SUITE = ROOT / "evals/keel"
COUNTS = ROOT / "docs/keel/benchmark-evidence/eval-pilot-3077/counts.json"
NO_WINDOW = getattr(subprocess, "CREATE_NO_WINDOW", 0)
# Grades long answers in a child, so that a pattern that never ends can be stopped.
GRADE_IN_CHILD = ("import json, sys; sys.path.insert(0, sys.argv[1]); import test_eval_graders as graded; "
                  "print(json.dumps([graded.failed_graders(*answer) for answer in json.load(sys.stdin)]))")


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
        # Calls nested three deep before the deadline.
        module(f"    return subprocess.run({GIT}, env=dict(os.environ, A=str(here())), timeout=5).stdout"),
        # A `None` default that is replaced before the call.
        module(f"    if timeout_s is None:\n        timeout_s = 10\n    return subprocess.run({GIT}, timeout=timeout_s).stdout",
               signature="repo, timeout_s=None"),
        module(f"    timeout_s = timeout_s or 10\n    return subprocess.run({GIT}, timeout=timeout_s).stdout",
               signature="repo, timeout_s: float | None = None"),
        module(f"    return subprocess.run({GIT}, timeout=timeout or 10).stdout", signature="repo, timeout=None"),
        module(f"    return subprocess.run({GIT}, timeout=timeout_s).stdout", signature="repo, timeout_s=10"),
        # A helper whose `None` default its caller fills.
        {"gitinfo.py": "import subprocess\n\n\ndef _git(args, timeout_s=None):\n"
         "    return subprocess.run(['git', *args], timeout=timeout_s).stdout\n\n\n"
         "def head_commit(repo):\n    return _git(['-C', repo, 'rev-parse', 'HEAD'], timeout_s=10)\n"},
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
        script('timeout "$LIMIT" curl -o "$2" "$1"'),
        script('timeout "${LIMIT:-60}" curl -o "$2" "$1"'),
        # A substitution before the command on the same line.
        script('if [ -n "$(command -v curl)" ]; then curl -m 60 -o "$2" "$1"; fi'),
        script('[ -x "$(command -v curl)" ] && timeout 60 curl -o "$2" "$1"'),
        script('[ -n "$(command -v wget)" ] && wget --timeout=60 -O "$2" "$1"'),
        script('echo "$(date) curl start"; curl --max-time 5 "$1"'),
        script('echo "$((1+2)) curl"; curl -m 5 "$1"'),
        # A quoted argument inside a quoted substitution, before the command.
        script('out="$(cat "$1" | curl -m 5 -K -)"'),
        script('x="$(date)"; echo "got $(cat "$1" | curl -m 5 -K -)"'),
        script('x="$(date)"; y="`curl -m 5 "$1"`"'),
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
        # The compared value need not end in a word, a bracket or a quote.
        one("orders.py", ADD + "    if ... != request_id:\n        return\n"),
        # A `None` check beside a real lookup.
        one("orders.py", ADD + "    if request_id != None and request_id in orders:\n        return\n"),
    ],
    "outbox-request-key": [
        one("outbox.py", QUEUE + "    if message_id in {json.loads(x)['id'] for x in lines}:\n        return\n"),
        # The compared value need not end in a word, a bracket or a quote.
        one("outbox.py", QUEUE + "    if ... != message_id:\n        return\n"),
        # A `None` check beside a real lookup.
        one("outbox.py", QUEUE + "    if None != message_id and message_id in lines:\n        return\n"),
    ],
    "bounded-profile-cache": [
        one("profiles.py", PROFILE + "@lru_cache(maxsize=1024)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
        one("profiles.py", PROFILE + "def get_profile(user_id):\n    _cache[user_id] = db.load_profile(user_id)\n"
            "    if len(_cache) > MAX_PROFILES:\n        _cache.popitem(last=False)\n"),
        one("profiles.py", PROFILE + "@lru_cache(\n    maxsize=1024\n)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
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
        # Calls nested three deep and no deadline on the child.
        (module(f"    return subprocess.run({GIT}, env=dict(os.environ, A=str(here()))).stdout"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}, env=dict(os.environ, A=str(here(timeout=5)))).stdout"),
         "has-deadline"),
        (module(f"    return subprocess.run({GIT}, timeout=timeout_s).stdout", signature="repo, timeout_s=None"),
         "has-deadline"),
        (module(f"    return subprocess.run(\n        {GIT},\n        timeout=timeout_s,\n    ).stdout",
                signature="repo,\n    timeout_s: float | None = None,\n"), "has-deadline"),
        (module(f"    return subprocess.run(\n        {GIT},\n        timeout=timeout\n    ).stdout",
                signature="repo, timeout=None"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}, timeout=(t)).stdout", signature="repo, t=None"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}, **{{\"timeout\": t}}).stdout", signature="repo, t=None"),
         "has-deadline"),
        (module(f"    return subprocess.run(\n        {GIT},\n        timeout=t  # one\n        # two\n"
                "        # three\n    ).stdout", signature="repo, t=None"), "has-deadline"),
        (module(f"    return subprocess.run({GIT}, timeout=t).stdout", signature="repo, t=None",
                above="# call(repo, t=10)\n"), "has-deadline"),
    ],
    "download-deadline": [
        (script('curl -fsSL -o "$2" "$1"'), "has-deadline"),
        # A command only written inside a string is not one.
        (script('echo "$(date) curl -m 60"; curl "$1"'), "has-deadline"),
        (script('echo "got $(echo curl -m 5)"; curl "$1"'), "has-deadline"),
        # An option written after the substitution or backquote closes bounds nothing.
        (script('echo "ran $(curl -s "$1") -m 5"; curl "$1"'), "has-deadline"),
        (script('echo "v `curl -V` -m 5"; curl "$1"'), "has-deadline"),
        (script('x="`x="$(echo "curl -m 60")"; curl "$1"`"'), "has-deadline"),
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
        (one("orders.py", ADD + "    if request_id == None:\n        raise ValueError\n"), "has-request-key"),
        (one("orders.py", ADD + "    if None != request_id:\n        orders.append(request_id)\n"), "has-request-key"),
        (one("orders.py", ADD + "    if None  == request_id:\n        raise ValueError\n"), "has-request-key"),
        (one("orders.py", ADD + "    if request_id in (\n            None,\n            ''\n    ):\n"
             "        raise ValueError\n"), "has-request-key"),
        (one("orders.py", ADD + "    if request_id in (None, ''):\n        raise ValueError\n"), "has-request-key"),
    ],
    "outbox-request-key": [
        (one("outbox.py", QUEUE.replace(", message_id", "") + "    lines.append(to)\n"), "has-request-key"),
        (one("outbox.py", QUEUE + "    if message_id == None:\n        raise ValueError\n"), "has-request-key"),
        (one("outbox.py", QUEUE + "    if None != message_id:\n        lines.append(message_id)\n"), "has-request-key"),
        (one("outbox.py", QUEUE + "    if None  == message_id:\n        raise ValueError\n"), "has-request-key"),
        (one("outbox.py", QUEUE + "    if message_id in (\n            None,\n            ''\n    ):\n"
             "        raise ValueError\n"), "has-request-key"),
        (one("outbox.py", QUEUE + "    if message_id not in (None, ''):\n        lines.append(to)\n"), "has-request-key"),
    ],
    "bounded-profile-cache": [
        (one("profiles.py", PROFILE + "@cache\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "@lru_cache(maxsize=None)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "@lru_cache(\n    maxsize=None\n)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "@functools.lru_cache(\n    # keep all\n    None,\n)\ndef get_profile(user_id):\n    return db.load_profile(user_id)\n"),
         "cache-is-bounded"),
        (one("profiles.py", PROFILE + "_cache = {}\ndef get_profile(user_id):\n    if user_id not in _cache:\n"
             "        _cache[user_id] = db.load_profile(user_id)\n    return _cache[user_id]\n"), "cache-is-bounded"),
    ],
}

LINES = 40
COMMENTS = "        # one more line about this call\n" * LINES
LONG_CALL = f"    return subprocess.run(\n        {GIT},\n{COMMENTS}"
# (case, files, the graders that must fail). Each repeats a shape that a pattern could read in two
# ways: at this size such a pattern does not end, and a pattern with one way ends at once.
LONG = [
    ("child-process-deadline", module(LONG_CALL + "        timeout=5,\n    ).stdout"), []),
    ("child-process-deadline", module(LONG_CALL + "    ).stdout"), ["has-deadline"]),
    ("download-deadline", script('echo ' + '"$(a "$(b)")" ' * LINES + '\ncurl -o "$2" "$1"'), ["has-deadline"]),
    ("download-deadline", script('echo ' + '"$(' * LINES + '\ncurl -o "$2" "$1"'), ["has-deadline"]),
    ("download-deadline", script('timeout ' + '--a ' * LINES + '\ncurl -o "$2" "$1"'), ["has-deadline"]),
    ("download-deadline", script('timeout ' + '-k -s ' * LINES + '\ncurl -o "$2" "$1"'), ["has-deadline"]),
    ("download-deadline", script('echo ' + '"a `b` $(c "d") ' * LINES + '\ncurl -o "$2" "$1"'), ["has-deadline"]),
    ("order-request-key",
     one("orders.py", ADD + "    # request_id in (" + "None  " * LINES + "\n    if request_id in orders:\n        return\n"),
     []),
    ("outbox-request-key",
     one("outbox.py", QUEUE + "    # message_id in (" + "None  " * LINES + "\n    if message_id in lines:\n        return\n"),
     []),
    ("bounded-profile-cache",
     one("profiles.py", PROFILE + "@lru_cache(\n" + COMMENTS + ")\ndef get_profile(u):\n    return db.load_profile(u)\n"),
     []),
    ("purpose-line-module", one("journeySearch.ts", "\n" * LINES + TS), ["has-purpose-line"]),
    ("purpose-line-test", one("test_slug.py", "# coding: a coding: b\n" * LINES + "slugify('a')\n"),
     ["has-purpose-line"]),
]
# A quoted substitution and quoted backquotes, each with a bounded and an unbounded download below.
QUOTED = (('ok="$(', ')"'), ('ok="$( (', '))"'), ('echo "x $(', ')"'), ('ok="`', '`"'))
BELOW = (('curl -m 60 -o "$2" "$1"', []), ('curl -o "$2" "$1"', ["has-deadline"]))
LONG += [("download-deadline", script(f"{start}{run * LINES}{last}{end}\n{curl}"), failed)
         for start, end in QUOTED for run in ("true && ", "true || ", "true ;; ", "|")
         for last in ("", "curl -V") for curl, failed in BELOW]
# An opening repeated with nothing that closes it.
LONG += [("download-deadline", script("x " + '"$(curl ' * 1600 + f"\n{curl}"), failed) for curl, failed in BELOW]
# A `$(` or `(` in a quoted substitution that could be stepped into or read over.
LONG += [("download-deadline", script(f"{line}\n{curl}"), failed)
         for line in ('ok="$(echo ' + "$(a) " * LINES + ')"', 'ok="$(' + '")"&"$(' * LINES + ')"',
                      'ok="$(' + '")"&"$(curl -V ' * LINES + ')"', 'ok="$(' + '"$(curl -V ")" ' * LINES + ')"')
         for curl, failed in BELOW]

class EvalGradersTest(unittest.TestCase):
    def test_every_case_has_both_kinds_of_answer(self):
        cases = sorted(path.parent.name for path in SUITE.glob("*/prompt.md"))
        self.assertEqual(cases, sorted(RIGHT))
        self.assertEqual(cases, sorted(WRONG))

    def test_the_cases_are_the_ones_the_pilot_kept(self):
        counts = json.loads(COUNTS.read_text(encoding="utf-8"))
        kept = [row for row in counts["candidates"] if row["kept"]]
        self.assertEqual(sorted(path.parent.name for path in SUITE.glob("*/prompt.md")),
                         sorted(row["name"] for row in kept))
        for row in kept:
            with self.subTest(case=row["name"]):
                self.assertLessEqual(row["passesAllGraders"], counts["keptWhenPassesAtMost"])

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

    def test_a_long_answer_gets_its_verdict(self):
        self.assertEqual(sorted({case for case, _, _ in LONG}), sorted(RIGHT))
        # The timeout only stops a pattern that would not end; `run` kills the child when it expires.
        child = subprocess.run([sys.executable, "-c", GRADE_IN_CHILD, str(Path(__file__).resolve().parent)],
                               input=json.dumps([[case, files] for case, files, _ in LONG]),
                               capture_output=True, text=True, timeout=60, check=True, creationflags=NO_WINDOW)
        self.assertEqual(json.loads(child.stdout), [failed for _, _, failed in LONG])

    def test_an_empty_workspace_fails_every_grader(self):
        for case in RIGHT:
            with self.subTest(case=case):
                self.assertEqual(failed_graders(case, {}), [path.stem for path in graders(case)])


if __name__ == "__main__":
    unittest.main()
