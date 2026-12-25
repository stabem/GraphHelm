"""The merge lock for every session (#3165): the hook processes of both hooks.json files, fed PreToolUse
payloads, in real git checkouts, with the lock present and broken.

What the host does with a non-zero exit of an `onFailure: "block"` hook is not observable here; these
tests assert the exit the host is given. Cost: short subprocesses, one of them 15 s (the hang); offline.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
PLUGINS = HERE.parents[1]
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
COMMAND = "python tools/reached-tests/merge_if_green.py"

MERGES = [
    ("Bash", "gh pr merge 5 --squash"),
    ("Bash", "timeout 60 gh pr merge 5"),
    ("Bash", "cd x && gh pr merge 5 --admin"),
    ("Bash", "gh -R o/r pr merge 5"),
    ("Bash", "gh pr --repo=o/r merge 5"),
    ("Bash", 'bash -c "gh pr merge 5"'),
    ("Bash", "gh api -X PUT repos/o/r/pulls/5/merge"),
    ("Bash", 'gh api --method PUT "repos/o/r/pulls/$N/merge"'),
    ("PowerShell", "gh pr merge 5 --squash"),
    ("PowerShell", 'pwsh -Command "gh pr merge 5"'),
    ("mcp__github__merge_pull_request", None),
    ("PowerShell", "$r = gh pr merge 5 --squash"),
    ("PowerShell", "$r=gh api -X PUT repos/o/r/pulls/5/merge"),
    ("Bash", 'bash -c "gh -R o/r pr merge 5"'),
    ("Bash", 'gh api graphql -f query="mutation{mergePullRequest(input:{pullRequestId:1}){clientMutationId}}"'),
    ("Bash", "gh api -X PUT repos/{owner}/{repo}/pulls/${N}/merge"),
    ("Bash", '"C:/Program Files/GitHub CLI/gh.exe" pr merge 5'),
    ("Bash", 'echo "$(gh pr merge 5)"'),
    ("Bash", "gh -R $(x) pr merge 5"),
    ("Bash", 'gh -R "$(x)" pr merge 5'),
    ("Bash", "gh -R `x` pr merge 5"),
    ("Bash", "gh api -X PUT repos/$(x)/pulls/5/merge"),
    ("PowerShell", "gh -R (x) pr merge 5"),
]
NOT_MERGES = [
    ("Bash", "echo $HOME"),
    ("Bash", "git merge origin/main"),
    ("Bash", "gh pr view 5 --json mergeable"),
    ("Bash", "gh api repos/o/r/pulls/5"),
    ("PowerShell", "gh pr list"),
]
# Text that only mentions a merge: a verdict comment, a search. Not typed by the session.
MENTIONS = [
    ('gh pr comment 5 --body "never run gh pr merge by hand"'),
    ("grep -rn 'gh pr merge' docs"),
    ("git commit -m 'docs: gh pr merge is refused'"),
    ('gh api repos/o/r/issues/5/comments -f body="see pulls/5/merge"'),
    ('bash ci/x.sh && gh pr comment 5 --body "never gh pr merge"'),
    ('bash -c "echo gh pr merge"'),
    ('gh api graphql -f query="{viewer{login}}" -f note="mergePullRequest(x)"'),
]
# Fed to a plain session only: a Keel agent is refused the heredoc itself.
HEREDOC_MENTION = "git commit -m \"$(cat <<'EOF'\ndocs: the merge\ngh pr merge is refused\nEOF\n)\""
CALLERS = (None, "general-purpose", "keel:keel-reviewer", "graphhelm:keel-reviewer", "keel:keel-author")


def payload(tool, command, cwd, agent=None):
    event = {"hook_event_name": "PreToolUse", "tool_name": tool, "cwd": str(cwd),
             "tool_input": {} if command is None else {"command": command}}
    if agent:
        event["agent_type"] = agent
    return json.dumps(event).encode()


def pre_tool_use(plugin):
    return json.loads((PLUGINS / plugin / "hooks" / "hooks.json").read_text("utf-8"))["hooks"]["PreToolUse"]


def lock_handlers(plugin):
    """(matcher, handler) for every handler of the plugin that runs the merge lock."""
    return [(entry["matcher"], hook) for entry in pre_tool_use(plugin) for hook in entry["hooks"]
            if any(arg.endswith("keel_agent_lock.py") for arg in hook.get("args", []))]


def run(handler, root, raw):
    """The process the host starts for this handler, with the plugin installed at `root`."""
    argv = [sys.executable] + [arg.replace("${CLAUDE_PLUGIN_ROOT}", str(root)) for arg in handler["args"]]
    # A stated folder: `python -c` puts the current one on sys.path, and started from hooks/ the siblings a broken
    # install lacks would be found there (#3176).
    return subprocess.run(argv, input=raw, cwd=root, capture_output=True, timeout=60, creationflags=NO_WINDOW)


def reason(done):
    reply = json.loads(done.stdout or b"{}")
    return reply.get("hookSpecificOutput", {}).get("permissionDecisionReason")


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, timeout=30,
                   creationflags=NO_WINDOW)


class Projects(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.top = Path(temp.name).resolve()
        self.named = self.make("named", {"mergeCommand": COMMAND})
        self.plain = self.make("plain", {"protectedPaths": []})

    def make(self, name, guard):
        repo = self.top / name
        (repo / ".graphhelm").mkdir(parents=True)
        git(repo, "init", "-q")
        (repo / ".graphhelm" / "keel-guard.json").write_text(json.dumps(guard), encoding="utf-8")
        return repo

    def publish(self, repo):
        git(repo, "add", ".")
        git(repo, "-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "x")
        git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")


class Working(Projects):
    def test_every_caller_is_refused_a_typed_merge_and_told_the_command(self):
        for plugin in ("keel", "graphhelm"):
            handlers = lock_handlers(plugin)
            broad, narrow = handlers[0][1], handlers[1][1]
            for tool, command in MERGES:
                for agent in CALLERS:
                    with self.subTest(plugin=plugin, command=command or tool, agent=agent):
                        done = run(broad, PLUGINS / plugin, payload(tool, command, self.named, agent))
                        self.assertIn(COMMAND, reason(done) or "", done.stdout + done.stderr)
                with self.subTest(plugin=plugin, command=command or tool, entry="merge"):
                    done = run(narrow, PLUGINS / plugin, payload(tool, command, self.named))
                    self.assertEqual(done.returncode, 0, done.stderr)
                    self.assertIn(COMMAND, reason(done) or "")

    def test_a_project_that_names_no_command_is_as_before(self):
        for _, handler in lock_handlers("keel"):
            for tool, command in MERGES:
                with self.subTest(command=command or tool):
                    done = run(handler, PLUGINS / "keel", payload(tool, command, self.plain))
                    self.assertEqual((done.returncode, done.stdout), (0, b""), done.stderr)
        broad = lock_handlers("keel")[0][1]
        done = run(broad, PLUGINS / "keel", payload("Bash", "gh pr merge 5", self.plain, "keel:keel-author"))
        self.assertIn("only the approving reviewer", reason(done))

    def test_a_mention_and_an_ordinary_command_are_not_refused(self):
        calls = [("Bash", text) for text in MENTIONS] + NOT_MERGES
        calls = [(tool, command, agent) for tool, command in calls for agent in (None, "keel:keel-reviewer")]
        for _, handler in lock_handlers("keel")[:2]:
            for tool, command, agent in calls + [("Bash", HEREDOC_MENTION, None)]:
                with self.subTest(command=command, agent=agent):
                    done = run(handler, PLUGINS / "keel", payload(tool, command, self.named, agent))
                    self.assertEqual((done.returncode, done.stdout), (0, b""), done.stderr)

    def test_the_command_on_origin_main_outlives_the_working_copy(self):
        self.publish(self.named)
        (self.named / ".graphhelm" / "keel-guard.json").unlink()
        inside = self.named / "apps"
        inside.mkdir()
        done = run(lock_handlers("keel")[0][1], PLUGINS / "keel", payload("Bash", "gh pr merge 5", inside))
        self.assertIn(COMMAND, reason(done) or "", done.stdout)

    def test_this_repository_names_its_command(self):
        guard = json.loads((PLUGINS.parent / ".graphhelm" / "keel-guard.json").read_text("utf-8"))
        self.assertEqual(guard["mergeCommand"], COMMAND)
        self.assertTrue((PLUGINS.parent / COMMAND.split()[1]).is_file())


class Broken(Projects):
    def copy(self, plugin, name):
        root = self.top / name
        shutil.copytree(PLUGINS / plugin / "hooks", root / "hooks")
        return root

    def assert_refused(self, plugin, root, merges=MERGES, cwd=None):
        cwd = cwd or self.named
        for _, handler in lock_handlers(plugin)[1:]:
            for tool, command in merges:
                if ("mcp" in tool) != ("if" not in handler):
                    continue
                with self.subTest(plugin=plugin, command=command or tool):
                    done = run(handler, root, payload(tool, command, cwd))
                    # Neither 0 nor 2: `onFailure: "block"` refuses it, an older host goes on as before.
                    self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
                    self.assertIn(b"Way out:", done.stderr)

    def assert_others_run(self, plugin, root):
        for _, handler in lock_handlers(plugin):
            for tool, command in NOT_MERGES:
                with self.subTest(plugin=plugin, command=command):
                    done = run(handler, root, payload(tool, command, self.named))
                    self.assertEqual(done.returncode, 0, done.stderr)
                    self.assertNotIn(b"permissionDecision", done.stdout)

    def test_a_missing_script_refuses_the_merge_and_nothing_else(self):
        for plugin in ("keel", "graphhelm"):
            root = self.copy(plugin, plugin)
            (root / "hooks" / "keel_agent_lock.py").unlink()
            self.assert_refused(plugin, root)
            self.assert_others_run(plugin, root)

    def test_a_script_that_crashes_refuses_the_merge(self):
        for name, broken in (("raises", "raise RuntimeError('x')\n"), ("exits", "raise SystemExit(0)\n"),
                             ("syntax", "def (\n"), ("empty", "")):
            root = self.copy("keel", name)
            (root / "hooks" / "keel_agent_lock.py").write_text(broken, encoding="utf-8")
            self.assert_refused("keel", root)
            self.assert_others_run("keel", root)

    def test_a_crash_inside_the_decision_refuses_the_merge(self):
        root = self.copy("keel", "no-sibling")
        (root / "hooks" / "keel_protected_paths.py").unlink()
        self.assert_refused("keel", root)

    def test_a_guard_file_that_cannot_be_read_refuses_the_merge(self):
        for name, text in (("garbled", "{"), ("number", '{"mergeCommand": 5}')):
            repo = self.make(name, {})
            (repo / ".graphhelm" / "keel-guard.json").write_text(text, encoding="utf-8")
            self.assert_refused("keel", PLUGINS / "keel", cwd=repo)

    def test_a_hang_is_ended_with_a_way_out(self):
        root = self.copy("keel", "hangs")
        (root / "hooks" / "keel_agent_lock.py").write_text("import time\ntime.sleep(50)\n", encoding="utf-8")
        handler = lock_handlers("keel")[1][1]
        done = run(handler, root, payload("Bash", "gh pr merge 5", self.named))
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn(b"no answer in 15 s", done.stderr)
        self.assertLess(15, handler["timeout"])


class Wiring(unittest.TestCase):
    def test_only_the_merge_entries_block_on_failure(self):
        for plugin in ("keel", "graphhelm"):
            blocking = [(entry["matcher"], hook.get("if")) for entry in pre_tool_use(plugin)
                        for hook in entry["hooks"] if hook.get("onFailure") == "block"]
            with self.subTest(plugin=plugin):
                self.assertEqual(blocking, [("Bash|PowerShell", "Bash(gh *)"),
                                            ("Bash|PowerShell", "PowerShell(gh *)"),
                                            ("mcp__.*merge.*", None)])
                self.assertNotIn("onFailure", lock_handlers(plugin)[0][1])
                # The working lock sees every shell command: no `if` keeps it from a wrapped or captured one.
                matcher, broad = lock_handlers(plugin)[0]
                self.assertNotIn("if", broad)
                self.assertLessEqual({"Bash", "PowerShell"}, set(matcher.split("|")))

    def test_both_plugins_wire_the_same_handlers(self):
        self.assertEqual(lock_handlers("keel"), lock_handlers("graphhelm"))
        for name in ("keel_agent_lock.py", "keel_protected_paths.py"):
            self.assertEqual((HERE / name).read_bytes().replace(b"\r\n", b"\n"),
                             (PLUGINS / "graphhelm" / "hooks" / name).read_bytes().replace(b"\r\n", b"\n"))


if __name__ == "__main__":
    unittest.main()
