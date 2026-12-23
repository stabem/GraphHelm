"""Protected paths (#3073): the hook runs as its hooks.json starts it, on a real payload, in a real git repository.

Cost: one hook process per case and one short git process in it; offline.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
PLUGINS = HERE.parents[1]
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
GUARD_FILE = ".graphhelm/keel-guard.json"
MARK = "graphhelm/reached-tests"
LIST = [".claude/settings.json", ".claude/settings.local.json", "tools/judge/"]
SHA = "a" * 40
WRITE = "gh api repos/o/r/statuses/%s -f state=success -f context=%s" % (SHA, MARK)


def guard(paths=LIST):
    data = {"schema": "graphhelm-keel-guard/1", "requiredMark": MARK}
    if paths is not None:
        data["protectedPaths"] = paths
    return json.dumps(data)


def hook_command(plugin):
    """The process the host starts: the command and args of the plugin's own hooks.json."""
    root = PLUGINS / plugin
    for entry in json.loads((root / "hooks" / "hooks.json").read_text("utf-8"))["hooks"]["PreToolUse"]:
        for hook in entry["hooks"]:
            args = hook.get("args", [])
            if any(arg.endswith("keel_agent_lock.py") for arg in args):
                return [sys.executable] + [arg.replace("${CLAUDE_PLUGIN_ROOT}", str(root)) for arg in args]
    raise AssertionError("no agent lock in " + plugin)


def git(repo, *args):
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, timeout=30,
                   creationflags=NO_WINDOW)


class Project(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.top = Path(temp.name).resolve()
        self.repo = self.make("repo", guard())

    def make(self, name, listed, published=True):
        """A checkout on branch issue-7-x; `published` puts the guard file on origin/main too."""
        repo = self.top / name
        repo.mkdir()
        git(repo, "init", "-q", "-b", "issue-7-x")
        git(repo, "config", "user.email", "t@t")
        git(repo, "config", "user.name", "t")
        self.put(repo, "README.md", "x")
        if listed is not None:
            self.put(repo, GUARD_FILE, listed)
        for path in (".claude/settings.json", "tools/judge/run.py", "src/app.py"):
            self.put(repo, path, "x\n")
        git(repo, "add", "-A")
        git(repo, "commit", "-q", "-m", "one")
        if published:
            git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")
        return repo

    def put(self, repo, path, text):
        target = repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def card(self, *scope, repo=None):
        self.put(repo or self.repo, ".graphhelm/cards/issue-7.json",
                 json.dumps({"promise": "p", "scopePaths": list(scope), "proof": "t"}))

    def run_hook(self, event, plugin="keel", cwd=None):
        cwd = str(cwd or self.repo)
        done = subprocess.run(hook_command(plugin), input=json.dumps({"cwd": cwd, **event}).encode(),
                              capture_output=True, cwd=cwd, timeout=60, creationflags=NO_WINDOW)
        self.assertEqual(done.returncode, 0, done.stderr)
        return json.loads(done.stdout) if done.stdout.strip() else None

    def refused(self, event, **how):
        reply = self.run_hook(event, **how)
        self.assertIsNotNone(reply, event)
        self.assertEqual(reply.get("hookSpecificOutput", {}).get("permissionDecision"), "deny", reply)
        return reply["hookSpecificOutput"]["permissionDecisionReason"]

    def edit(self, path, tool="Edit", agent=None, repo=None):
        key = "notebook_path" if tool == "NotebookEdit" else "file_path"
        full = path if os.path.isabs(path) else str((repo or self.repo) / path)
        event = {"tool_name": tool, "tool_input": {key: full}}
        if agent:
            event["agent_type"] = agent
        return event

    def shell(self, command, tool="Bash", agent=None):
        event = {"tool_name": tool, "tool_input": {"command": command}}
        if agent:
            event["agent_type"] = agent
        return event


class Edits(Project):
    def test_a_listed_file_the_card_does_not_name_is_refused_for_every_session(self):
        self.card("src/app.py")
        for agent in (None, "keel:keel-author", "keel:keel-reviewer", "general-purpose"):
            for tool in ("Edit", "Write", "MultiEdit", "NotebookEdit"):
                with self.subTest(agent=agent, tool=tool):
                    reason = self.refused(self.edit(".claude/settings.json", tool, agent))
                    for words in (".claude/settings.json", "protectedPaths", "scopePaths",
                                  ".graphhelm/cards/issue-7.json"):
                        self.assertIn(words, reason)
                    for shell_hint in ("sed", "Bash", "shell", "redirect"):
                        self.assertNotIn(shell_hint, reason)

    def test_the_exact_path_on_the_card_frees_that_file_only(self):
        self.card(".claude/settings.json", "tools\\judge\\run.py")
        for path in (".claude/settings.json", "tools/judge/run.py", "src/app.py"):
            with self.subTest(path=path):
                self.assertIsNone(self.run_hook(self.edit(path)))
        self.refused(self.edit("tools/judge/other.py"))

    def test_a_folder_or_a_glob_on_the_card_frees_nothing(self):
        for scope in (["tools/"], ["tools/judge/"], ["tools/judge"], ["tools/judge/*"], ["**"], []):
            with self.subTest(scope=scope):
                self.card(*scope)
                self.refused(self.edit("tools/judge/run.py"))

    def test_taking_the_list_out_of_the_working_copy_frees_nothing(self):
        for text in (guard([]), guard(None), "not json", None):
            with self.subTest(text=text):
                if text is None:
                    (self.repo / GUARD_FILE).unlink()
                else:
                    self.put(self.repo, GUARD_FILE, text)
                self.refused(self.edit(".claude/settings.json"))

    def test_an_entry_added_in_the_working_copy_counts_at_once(self):
        self.assertIsNone(self.run_hook(self.edit("src/app.py")))
        self.put(self.repo, GUARD_FILE, guard(["src/app.py"]))
        self.refused(self.edit("src/app.py"))
        local = self.make("never-published", guard(["src/app.py"]), published=False)
        self.refused(self.edit("src/app.py", repo=local))

    def test_the_list_protects_itself(self):
        self.refused(self.edit(GUARD_FILE))

    def test_a_listed_file_that_does_not_exist_yet_is_refused(self):
        for path in (".claude/settings.local.json", "tools/judge/new/deeper.py"):
            with self.subTest(path=path):
                self.refused(self.edit(path, "Write"))

    def test_another_spelling_of_the_path_is_the_same_file(self):
        spellings = [str(self.repo) + "/src/../.claude/settings.json", str(self.repo / "tools" / "judge" / "run.py")]
        if os.name == "nt":
            spellings += [str(self.repo / ".claude" / "settings.json").replace("\\", "/"),
                          str(self.repo / ".CLAUDE" / "Settings.JSON"), str(self.repo / "TOOLS" / "Judge" / "new.py"),
                          str(self.repo / ".claude" / "settings.json") + ".",
                          str(self.repo / ".claude" / "settings.json") + "::$DATA"]
        for path in spellings:
            with self.subTest(path=path):
                self.refused(self.edit(path))
        self.refused({"tool_name": "Edit", "tool_input": {"file_path": ".claude/settings.json"}})

    def test_the_repository_is_the_one_that_holds_the_file(self):
        other = self.make("elsewhere", None)
        self.refused(self.edit(".claude/settings.json"), cwd=other)
        self.assertIsNone(self.run_hook(self.edit(".claude/settings.json", repo=other)))
        self.card(".claude/settings.json", repo=other)
        self.refused(self.edit(".claude/settings.json"), cwd=other)

    def test_a_link_to_a_listed_file_is_that_file(self):
        link = self.top / "innocent.json"
        try:
            os.symlink(self.repo / ".claude" / "settings.json", link)
        except OSError as error:
            self.skipTest("this host does not let a test create a symlink: %s" % error)
        self.refused(self.edit(str(link)))

    @unittest.skipUnless(os.name == "nt", "directory junctions are a Windows thing")
    def test_a_junction_to_a_listed_folder_is_that_folder(self):
        link = self.top / "innocent"
        subprocess.run(["cmd", "/c", "mklink", "/J", str(link), str(self.repo / "tools" / "judge")],
                       check=True, capture_output=True, timeout=30, creationflags=NO_WINDOW)
        self.addCleanup(os.rmdir, link)
        self.refused(self.edit(str(link / "run.py")))

    def test_a_project_with_no_list_is_untouched(self):
        plain = self.top / "plain"
        plain.mkdir()
        for repo in (self.make("none", None), self.make("no-key", guard(None)),
                     self.make("no-origin", None, published=False), plain):
            for event in (self.edit(".claude/settings.json", repo=repo), self.edit(GUARD_FILE, repo=repo)):
                with self.subTest(repo=repo.name, event=event):
                    self.assertIsNone(self.run_hook(event, cwd=repo))

    def test_one_unreadable_source_uses_the_other_and_two_let_it_through_saying_so(self):
        broken = self.make("broken", "not json")
        reply = self.run_hook(self.edit(".claude/settings.json", repo=broken))
        self.assertNotIn("hookSpecificOutput", reply)
        self.assertIn(GUARD_FILE, reply["systemMessage"])
        self.put(broken, GUARD_FILE, guard())
        self.refused(self.edit(".claude/settings.json", repo=broken))

    def test_both_plugins_refuse_as_their_hooks_json_starts_them(self):
        for plugin in ("keel", "graphhelm"):
            with self.subTest(plugin=plugin):
                self.refused(self.edit(".claude/settings.json"), plugin=plugin)


class Mark(Project):
    def test_writing_the_required_mark_by_hand_is_refused_for_every_session(self):
        for command, tool in ((WRITE, "Bash"), (WRITE, "PowerShell"),
                              ("gh api --method POST /repos/o/r/statuses/$SHA -f context='%s' -f state=success" % MARK, "Bash"),
                              ('gh api "repos/{owner}/{repo}/statuses/%s" -f context=graphhelm/"reached-tests"' % SHA, "Bash"),
                              ("gh api repos/o/r/statuses/%s --input body.json" % SHA, "Bash"),
                              ("gh api repos/o/r/statuses/%s -f state=success -f context=$MARK" % SHA, "Bash"),
                              ("curl -X POST https://api.github.com/repos/o/r/statuses/%s -d '{\"context\":\"%s\"}'"
                               % (SHA, MARK), "Bash"),
                              ("curl https://api.github.com/repos/o/r/statuses/%s -d @body.json" % SHA, "Bash"),
                              ('gh api repos/o/r/statuses/%s -f state=success -f context="$MARK"' % SHA, "Bash"),
                              ('curl https://api.github.com/repos/o/r/statuses/%s -d "{\\"context\\":\\"$M\\"}"' % SHA,
                               "Bash"),
                              ('curl https://api.github.com/repos/o/r/statuses/%s -d "$BODY"' % SHA, "Bash"),
                              ("Invoke-RestMethod -Method Post https://api.github.com/repos/o/r/statuses/%s -InFile b.json"
                               % SHA, "PowerShell")):
            for agent in (None, "keel:keel-reviewer"):
                with self.subTest(command=command, tool=tool, agent=agent):
                    reason = self.refused(self.shell(command, tool, agent))
                    self.assertIn(MARK, reason)
                    self.assertIn("pr_mark.py", reason)

    def test_reading_a_status_and_the_tools_of_the_mark_stay_allowed(self):
        for command in ("gh api repos/o/r/commits/%s/status" % SHA,
                        "gh api repos/o/r/commits/%s/statuses?per_page=100 --jq '.[] | select(.context==\"%s\")'"
                        % (SHA, MARK),
                        "python tools/reached-tests/pr_mark.py --github o/r",
                        'python tools/reached-tests/pr_mark.py --override 5 --reason "%s is red"' % MARK,
                        "gh api repos/o/r/statuses/%s -f state=success -f context=other/check" % SHA,
                        'git commit -m "refuse gh api repos/o/r/statuses/x for %s"' % MARK,
                        "git status"):
            with self.subTest(command=command):
                self.assertIsNone(self.run_hook(self.shell(command)))

    def test_a_project_without_the_file_may_write_any_status(self):
        plain = self.make("none", None)
        self.assertIsNone(self.run_hook(self.shell(WRITE), cwd=plain))

    def test_taking_the_file_out_of_the_working_copy_frees_nothing(self):
        (self.repo / GUARD_FILE).unlink()
        self.refused(self.shell(WRITE))


class Shipped(unittest.TestCase):
    def test_the_graphhelm_plugin_ships_the_same_files(self):
        for name in ("keel_card.py", "keel_protected_paths.py"):
            with self.subTest(name=name):
                self.assertEqual((PLUGINS / "graphhelm" / "hooks" / name).read_bytes().replace(b"\r\n", b"\n"),
                                 (HERE / name).read_bytes().replace(b"\r\n", b"\n"))

    def test_a_broken_protected_check_says_so_and_leaves_the_agent_rules_standing(self):
        sys.path.insert(0, str(HERE))
        import keel_agent_lock as lock
        with mock.patch.dict(sys.modules, {"keel_protected_paths": None}):
            skipped = lock.decide(json.dumps({"tool_name": "Edit", "tool_input": {"file_path": "a"}}).encode())
            stash = lock.decide(json.dumps({"tool_name": "Bash", "agent_type": "keel:keel-author",
                                            "tool_input": {"command": "git stash"}}).encode())
        self.assertIn("keel protected paths skipped", json.loads(skipped)["systemMessage"])
        self.assertIn('"deny"', stash)

    def test_this_repository_lists_what_decides_a_pass(self):
        root = PLUGINS.parent
        listed = json.loads((root / ".graphhelm" / "keel-guard.json").read_text("utf-8"))["protectedPaths"]
        for entry in (".claude/settings.json", ".claude/settings.local.json", GUARD_FILE, "plugins/keel/hooks/",
                      "plugins/graphhelm/hooks/", "plugins/graphhelm-codex-hooks/hooks/",
                      "plugins/journey-review/hooks/", "tools/reached-tests/", "tools/diff-hygiene/",
                      "core/policy/src/keel.rs", "apps/cli/src/commands/keel.rs"):
            self.assertIn(entry, listed)
        for entry in listed:
            if entry != ".claude/settings.local.json":  # untracked: each machine has its own, or none
                with self.subTest(entry=entry):
                    self.assertTrue((root / entry).is_dir() if entry.endswith("/") else (root / entry).is_file())


if __name__ == "__main__":
    unittest.main()
