"""Cut a hook test off from the Runtime, team file and home folder of whoever runs it (#3146).

Importing this is the whole use: import it before anything reads the environment.
"""
import atexit
import os
import shutil
import tempfile
from pathlib import Path

KEPT = {"GRAPHHELM_CLI", "GRAPHHELM_TEST_TIME_SCALE"}  # how to run the tests, not where they report

for name in [n for n in os.environ if n.upper().startswith("GRAPHHELM_") and n.upper() not in KEPT]:
    del os.environ[name]

ROOT = Path(tempfile.mkdtemp(prefix="gh-hook-test-"))
atexit.register(shutil.rmtree, ROOT, ignore_errors=True)  # a waiter may still hold a file; the OS temp keeps it

# The hooks climb from a test's folder to the first team file. One that holds no object ends the
# climb with "no team", so a test without its own team file never reaches the one above ROOT.
(ROOT / ".graphhelm").mkdir()
(ROOT / ".graphhelm" / "team.json").write_text("[]", encoding="utf-8")

# Local app data sits beside the home, not below it: the Store Python cannot start otherwise.
for name, folder in (("HOME", "home"), ("USERPROFILE", "home"), ("LOCALAPPDATA", "local"),
                     ("APPDATA", "roaming"), ("XDG_STATE_HOME", "xdg-state"),
                     ("TEMP", "tmp"), ("TMP", "tmp"), ("TMPDIR", "tmp")):
    (ROOT / folder).mkdir(exist_ok=True)
    os.environ[name] = str(ROOT / folder)
tempfile.tempdir = os.environ["TMPDIR"]

# The fenced home has no git config, and tests commit in their scratch repositories.
for role in ("AUTHOR", "COMMITTER"):
    os.environ[f"GIT_{role}_NAME"] = "hook test"
    os.environ[f"GIT_{role}_EMAIL"] = "hook-test@example.invalid"
