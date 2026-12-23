"""The merge guard (#3072): one row per edge of the rule written in `keel_merge_guard.py`.

Most rows run the hook as a process against a stand-in `gh` that lives in its own folder, answers from
fixed data only, logs every call and never calls anything. Offline; nothing is merged or marked.
The generated test runs in-process.
"""
import itertools
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = Path(__file__).resolve().parent
PLUGINS = HERE.parents[1]
sys.path.insert(0, str(HERE))
import keel_merge_guard as guard  # noqa: E402

NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
GIT = shutil.which("git")
GUARD_FILE = ".graphhelm/keel-guard.json"
MARK = "graphhelm/reached-tests"
ASKS = json.dumps({"schema": "graphhelm-keel-guard/1", "requiredMark": MARK, "protectedPaths": []})
SILENT = json.dumps({"schema": "graphhelm-keel-guard/1", "protectedPaths": ["x"]})
HEAD = "a" * 40
OTHER = "b" * 40
H = "--squash --match-head-commit " + HEAD
MERGE = "gh pr merge 5 " + H
URL = "https://github.com/o/r/pull/5"

FAKE_GH = '''import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
with open(os.path.join(here, "calls.log"), "a", encoding="utf-8") as log:
    log.write(json.dumps(args) + "\\n")
with open(os.path.join(here, "scenario.json"), encoding="utf-8") as source:
    case = json.load(source)
time.sleep(case["slow"])
path = args[-1]
name = "/".join(path.split("/")[1:3])
if "/contents/" in path:
    if case["contentsError"] or name not in case["guarded"]:
        sys.stderr.write("gh: %s\\n" % (case["contentsError"] or "Not Found (HTTP 404)"))
        sys.exit(1)
    print(case["file"])
elif "/status" in path:
    if case["statusError"]:
        sys.stderr.write("gh: " + case["statusError"] + "\\n")
        sys.exit(1)
    marked = case["statuses"] if path.split("/")[-2] == case["head"] else []
    print(json.dumps({"statuses": marked}))
elif path.count("/") == 2 and name in case["exists"]:
    print("{}")
else:
    sys.stderr.write("gh: Not Found (HTTP 404)\\n")
    sys.exit(1)
'''


def status(state, context=MARK):
    return {"context": context, "state": state, "description": "d"}


def git(repo, *args):
    subprocess.run([GIT, "-C", str(repo), *args], check=True, capture_output=True, timeout=30,
                   creationflags=NO_WINDOW)


def checkout(repo, listed):
    """A repository whose origin/main and working tree hold `listed` as the guard file, or none."""
    repo.mkdir()
    git(repo, "init", "-q", "-b", "work")
    git(repo, "config", "user.email", "t@t")
    git(repo, "config", "user.name", "t")
    (repo / "README.md").write_text("x", encoding="utf-8")
    if listed is not None:
        (repo / ".graphhelm").mkdir()
        (repo / GUARD_FILE).write_text(listed, encoding="utf-8")
    git(repo, "add", "-A")
    git(repo, "commit", "-q", "-m", "one")
    git(repo, "update-ref", "refs/remotes/origin/main", "HEAD")
    return repo


class Hook(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        cls.addClassCleanup(temp.cleanup)
        cls.top = Path(temp.name).resolve()
        cls.guarded = checkout(cls.top / "guarded", ASKS)
        cls.unguarded = checkout(cls.top / "unguarded", None)
        cls.keyless = checkout(cls.top / "keyless", SILENT)
        cls.older = checkout(cls.top / "older", ASKS)  # a branch cut before the guard file
        git(cls.older, "rm", "-q", GUARD_FILE)
        git(cls.older, "commit", "-q", "-m", "older")
        cls.broken = checkout(cls.top / "broken", "{not json")
        cls.fake = cls.top / "standin"
        cls.fake.mkdir()
        script = cls.fake / "fake_gh.py"
        script.write_text(FAKE_GH, encoding="utf-8")
        if os.name == "nt":
            (cls.fake / "gh.cmd").write_text('@"%s" "%%~dp0fake_gh.py" %%*\n' % sys.executable, encoding="utf-8")
        else:
            (cls.fake / "gh").write_text('#!/bin/sh\nexec "%s" "%s" "$@"\n' % (sys.executable, script),
                                         encoding="utf-8")
            (cls.fake / "gh").chmod(0o755)

    def run_hook(self, event, plugin="keel", path=None, env=None, **scenario):
        case = {"head": HEAD, "statuses": [status("success")], "guarded": ["o/r"], "file": ASKS,
                "exists": ["o/r", "un/guarded"], "contentsError": "", "statusError": "", "slow": 0, **scenario}
        (self.fake / "scenario.json").write_text(json.dumps(case), encoding="utf-8")
        (self.fake / "calls.log").write_text("", encoding="utf-8")
        search = os.pathsep.join([str(self.fake), str(Path(GIT).parent)])
        environment = {**os.environ, "PATH": search if path is None else path, **(env or {})}
        environment.pop("GH_REPO", None)
        done = subprocess.run([sys.executable, str(PLUGINS / plugin / "hooks" / "keel_agent_lock.py")],
                              input=json.dumps(event).encode(), capture_output=True, env=environment,
                              cwd=str(self.top), timeout=60, creationflags=NO_WINDOW)
        self.assertEqual(done.returncode, 0, done.stderr)
        calls = [json.loads(line) for line in (self.fake / "calls.log").read_text("utf-8").splitlines()]
        if not done.stdout.strip():
            return None, calls
        reply = json.loads(done.stdout)
        self.assertEqual(reply["hookSpecificOutput"]["permissionDecision"], "deny", reply)
        return reply["hookSpecificOutput"]["permissionDecisionReason"], calls

    def shell(self, command, where=None, tool="Bash", agent=None, **scenario):
        event = {"tool_name": tool, "tool_input": {"command": command}, "cwd": str(where or self.guarded)}
        if agent:
            event["agent_type"] = agent
        return self.run_hook(event, **scenario)

    def passes(self, command, where=None, **scenario):
        reason, calls = self.shell(command, where, **scenario)
        self.assertIsNone(reason, command)
        return calls

    def refused(self, command, words, where=None, **scenario):
        reason, calls = self.shell(command, where, **scenario)
        self.assertIsNotNone(reason, command)
        self.assertIn(words, reason, command)
        self.assertIn("The one form that passes: gh pr merge <number> --squash --match-head-commit", reason)
        return calls

    # The accepted shape, by what GitHub says of the head it names.

    def test_a_green_mark_lets_the_accepted_command_through_with_one_status_call(self):
        for agent in (None, "keel:keel-reviewer", "general-purpose"):
            for tool in ("Bash", "PowerShell"):
                with self.subTest(agent=agent, tool=tool):
                    calls = self.passes(MERGE, tool=tool, agent=agent)
                    self.assertEqual(calls, [["api", "repos/{owner}/{repo}/commits/%s/status?per_page=100" % HEAD]])

    def test_a_head_without_a_green_mark_is_refused(self):
        rows = (({"statuses": [status("pending")]}, "is pending on head"),
                ({"statuses": [status("failure")]}, "is failure on head"),
                ({"statuses": [status("error")]}, "is error on head"),
                ({"statuses": []}, "is not tested yet"),
                ({"statuses": [status("success", "other/mark")]}, "is not tested yet"),
                ({"statusError": "HTTP 500"}, "cannot read the status"))
        for scenario, words in rows:
            with self.subTest(words=words, scenario=scenario):
                self.refused(MERGE, words, **scenario)
        self.refused(MERGE.replace(HEAD, OTHER), "is not tested yet")

    def test_a_slow_or_absent_gh_refuses(self):
        event = {"tool_name": "Bash", "tool_input": {"command": MERGE}, "cwd": str(self.guarded)}
        reason, _ = self.run_hook(event, slow=8, env={"KEEL_GUARD_SECONDS": "1"})
        self.assertIn("did not answer in time", reason)
        reason, _ = self.run_hook(event, path=str(Path(GIT).parent))
        self.assertIn("could not check this merge", reason)

    def test_the_accepted_shape_in_any_order_after_one_cd(self):
        sha = "--match-head-commit " + HEAD
        flags = (sha, "--squash", "-R o/r", "--delete-branch", "--subject 'merge: pr merge'",
                 '--body "a pr that says merge -R x/y, cd there"')
        for order in (flags, flags[::-1]):
            command = "gh pr merge 5 " + " ".join(order)
            with self.subTest(command=command):
                self.passes(command)
        guarded = self.guarded.as_posix()
        for command, where in (("cd %s && %s" % (guarded, MERGE), self.unguarded),
                               ("cd '%s' && %s --body 'two\nlines'" % (self.guarded, MERGE), self.unguarded),
                               ("cd ../guarded && " + MERGE, self.keyless),
                               (MERGE + " --repo o/r", self.unguarded)):
            with self.subTest(command=command):
                calls = self.passes(command, where)
                self.assertIn("/commits/%s/status" % HEAD, calls[-1][-1])
                self.refused(command, "is not tested yet", where, statuses=[])

    def test_every_other_matched_command_is_refused_where_the_mark_is_asked(self):
        rows = ("gh pr merge 5 --squash", "gh pr merge 5 --match-head-commit " + HEAD, "gh pr merge " + H,
                MERGE + " --auto", MERGE + " --admin", MERGE + " --squash", MERGE + " -d", MERGE + " --body",
                MERGE[:-1], MERGE + " --body=x", 'gh pr merge 5 %s --body "$X"' % H,
                "gh pr merge 5 %s --body \u2018x\u2019" % H, "gh.exe pr merge 5 " + H, "GH_DEBUG=1 " + MERGE,
                MERGE + " | cat", MERGE + "; ls", "ls && " + MERGE, MERGE + " \\\n --delete-branch",
                "gh pr mer\"ge\" 5", "gh pr mer\\ge 5", "gh pr mer\\\nge 5", "gh pr $'merge' 5",
                'bash -c "gh pr merge 5"', "eval 'gh pr merge 5'", "echo \"pr merge\"",
                "git commit -m 'fix pr merge'", "gh pr view 5; git merge main", "gh pr $verb 5", "gh pr @args",
                "gh pr %VERB% 5", "gh pr ready 5 && gh pr merge 5", "gh api repos/o/r/pulls/5/merge",
                "gh api graphql -f query='mutation { mergePullRequest(input:{}) }'",
                "gh api graphql -f query=enablePullRequestAutoMerge", "git merge origin pr merge")
        for command in rows:
            with self.subTest(command=command):
                self.refused(command, "Keel merge guard")

    def test_commands_the_rule_does_not_match_are_left_alone(self):
        rows = ("gh pr view 5", "git merge origin/main", "gh pr list --search is:merged",
                "gh pr view 5 --json mergeable,mergeStateStatus", "gh pr create --body-file b.md",
                "gh pr view 5\ngit merge main", "git log --merges", "gh PR view 5 && git merge x",
                # Not seen, and the texts say so: the words are not spelled out in the text.
                "python -c \"subprocess.run(['gh','pr','merge','5'])\"", "node -e \"run(['gh','pr','merge'])\"",
                "sh land.sh", "gh land 5", "m=merge; p=pr; gh $p $m 5")
        for command in rows:
            with self.subTest(command=command):
                self.assertEqual(self.passes(command), [])

    # Which project.

    def test_the_folder_decides_guarded_unguarded_unknown_and_older_branch(self):
        for where in (self.guarded, self.older):
            self.passes(MERGE, where)
            self.refused(MERGE, "is not tested yet", where, statuses=[])
        for where in (self.unguarded, self.keyless, self.top):
            for command in (MERGE, "gh pr merge 5 --auto --merge", "gh pr merge 5 --squash | cat"):
                with self.subTest(where=where.name, command=command):
                    self.assertEqual(self.passes(command, where, statuses=[]), [])
        for command, where in ((MERGE, self.top / "gone"), ("cd /tmp/no-such-clone && " + MERGE, None),
                               ("cd nowhere && " + MERGE, self.unguarded),
                               ("git clone u x && cd x && gh pr merge 5", self.unguarded),
                               ("cd ../guarded; gh pr merge 5", self.unguarded),
                               ("pushd ../guarded\ngh pr merge 5", self.unguarded),
                               ("(cd / && ls); " + MERGE, self.unguarded)):
            with self.subTest(command=command):
                self.refused(command, "cannot tell which folder", where)
        self.refused(MERGE, "could not be read", self.broken)

    def test_a_named_repository_that_asks_for_the_mark_is_judged_by_it(self):
        for command in ("gh pr merge 5 -R o/r --merge", "gh pr merge 5 --repo=o/r", "gh pr merge 5 -sRo/r",
                        "GH_REPO=o/r gh pr merge 5", "gh -R o/r pr merge 5", "gh pr -R o/r merge 5",
                        "gh api -X PUT repos/o/r/pulls/5/merge -f sha=" + HEAD):
            with self.subTest(command=command):
                self.refused(command, "this is not the accepted merge command", self.unguarded)
        self.refused(MERGE + " -R o/r", "is not tested yet", self.unguarded, statuses=[])

    def test_a_named_repository_passes_only_when_the_file_is_proven_absent(self):
        for command in (MERGE + " -R un/guarded", "gh pr merge 5 -R un/guarded --auto",
                        "gh api -X PUT repos/un/guarded/pulls/5/merge"):
            with self.subTest(command=command):
                calls = self.passes(command, self.unguarded)
                self.assertEqual(calls[-1], ["api", "repos/un/guarded"])
        self.refused(MERGE + " -R no/where", "cannot read", self.unguarded)
        self.refused(MERGE + " -R un/guarded", "cannot read", self.unguarded, contentsError="HTTP 500")
        self.refused(MERGE + " -R o/r", "could not check this merge", self.unguarded, file="{x")
        self.refused(MERGE + " -R o/r", "not a non-empty string", self.unguarded,
                     file=json.dumps({"requiredMark": ""}))

    def test_a_repository_named_any_other_way_is_refused_everywhere(self):
        rows = ('gh pr merge 5 -R "$R"', "gh pr merge 5 -R o/r.git", "gh pr merge 5 -R github.com/o/r",
                "gh pr merge %s %s" % (URL, H), "gh pr merge 5 -R https://github.com/o/r.git " + H,
                "R=o/r; gh api -X PUT \"repos/$R/pulls/5/merge\"",
                "curl -X PUT \"https://api.github.com/repos/$R/pulls/5/merge\"",
                "gh api -X PUT repos/{owner}/{repo}/pulls/5/merge", "gh api -X PUT $u/pulls/5/merge")
        for command in rows:
            for where in (self.guarded, self.unguarded):
                with self.subTest(command=command, where=where.name):
                    self.refused(command, "cannot tell which repository", where)

    # Every form of the two refusals of this pull request.

    def test_the_forms_of_both_refusals(self):
        api = "gh api %s repos/o/r/pulls/5/merge -f sha=" + HEAD
        # (command, whether it also passes from an unguarded folder)
        rows = (("gh pr view %s#issuecomment-1 && %s" % (URL, MERGE), False),
                ("echo PR#5; " + MERGE, True), (MERGE + " # land it\ndf -h", True),
                (MERGE + " -b $'it\\'s'", True), ("gh pr merge 5 -R un/guarded --repo o/r " + H, False),
                ("(cd / && ls); " + MERGE, False), ("gh pr merge 5 -R https://github.com/o/r.git " + H, False),
                (api % "-iX PUT", False), (api % "-iXPUT", False),
                ("gh pr merge %s/files -R un/guarded %s" % (URL, H), False),
                ("gh pr merge %s/files %s" % (URL, H), False),
                ("gh pr merge %s#issuecomment-1 %s" % (URL, H), False),
                ("gh pr merge '%s?x=1' %s" % (URL, H), False),
                ("gh pr merge %s %s" % (URL.replace("https", "http"), H), False),
                ('R=o/r; gh api -X PUT "repos/$R/pulls/5/merge" -f sha=' + HEAD, False),
                ('curl -X PUT "https://api.github.com/repos/$R/pulls/5/merge"', False),
                ("cd /tmp/no-such-clone && gh pr merge 5 " + H, False),
                ("git clone u x && cd x && gh pr merge 5 " + H, False))
        for command, free in rows:
            with self.subTest(command=command, folder="guarded"):
                self.refused(command, "Keel merge guard", statuses=[status("failure")])
            with self.subTest(command=command, folder="unguarded"):
                reason, _ = self.shell(command, self.unguarded, statuses=[status("failure")])
                self.assertEqual(reason is None, free, reason)

    # Merge tools, the other rules, and what ships.

    def test_a_merge_tool_is_refused_where_the_mark_is_asked(self):
        def call(tool, tool_input, where):
            return self.run_hook({"tool_name": tool, "tool_input": tool_input, "cwd": str(where)})[0]

        ours, free = {"owner": "o", "repo": "r"}, {"owner": "un", "repo": "guarded"}
        for tool, tool_input, where in (("mcp__github__merge_pull_request", ours, self.unguarded),
                                        ("mcp__github__merge_pull_request", free, self.guarded),
                                        ("mcp__ccd_pr__set_auto_merge", {}, self.guarded),
                                        ("mcp__github__enable_pr_auto_merge", ours, self.unguarded),
                                        ("mcp__github__merge_pull_request", {"owner": "o"}, self.unguarded)):
            with self.subTest(tool=tool, tool_input=tool_input, where=where.name):
                self.assertIn("Keel merge guard", call(tool, tool_input, where))
        self.assertIsNone(call("mcp__github__merge_pull_request", free, self.unguarded))
        self.assertIsNone(call("mcp__ccd_pr__set_auto_merge", {}, self.unguarded))
        self.assertIsNone(call("mcp__github__disable_pr_auto_merge", ours, self.guarded))

    def test_who_may_merge_is_asked_first(self):
        reason, calls = self.shell(MERGE, agent="keel:keel-author")
        self.assertIn("only the approving reviewer merges", reason)
        self.assertEqual(calls, [])

    def test_the_graphhelm_plugin_guards_the_same_way(self):
        event = {"tool_name": "Bash", "tool_input": {"command": MERGE}, "cwd": str(self.guarded)}
        self.assertIn("is not tested yet", self.run_hook(event, plugin="graphhelm", statuses=[])[0])
        self.assertIsNone(self.run_hook(event, plugin="graphhelm")[0])
        for name in ("keel_merge_guard.py", "keel_protected_paths.py"):
            self.assertEqual((PLUGINS / "graphhelm" / "hooks" / name).read_bytes(), (HERE / name).read_bytes(), name)

    def test_hooks_json_gives_the_hook_twice_the_time_gh_gets(self):
        for plugin in ("keel", "graphhelm"):
            hooks = json.loads((PLUGINS / plugin / "hooks" / "hooks.json").read_text("utf-8"))["hooks"]["PreToolUse"]
            times = [hook["timeout"] for entry in hooks for hook in entry["hooks"]
                     if any(arg.endswith("keel_agent_lock.py") for arg in hook.get("args", []))]
            self.assertEqual(times, [2 * guard.GUARD_SECONDS], plugin)

    def test_this_repository_asks_for_the_reached_tests_mark(self):
        own = json.loads((PLUGINS.parent / GUARD_FILE).read_text("utf-8"))
        self.assertEqual(own["requiredMark"], MARK)


class Generated(unittest.TestCase):
    def test_no_spelled_out_merge_is_silent_where_the_mark_is_asked(self):
        programs = ("gh", "gh.exe", "'C:/Program Files/GitHub CLI/gh.exe'", '"$GH"')
        selectors = ("5", URL, "my-branch", "")
        targets = ("", "-R o/r", "--repo=o/r", "-R $R")
        wrappers = ("{}", 'bash -c "{}"', "eval '{}'", "$({})", "xargs {}", "pwsh -Command '{}'")
        separators = ("{}", "echo a; {}", "{} && echo b", "{} | cat", "{}\necho c", "echo a &\n{}")

        def red(*args):
            raise guard._Refused("red")

        cases = silent = 0
        with mock.patch.object(guard, "_folder_mark", return_value=MARK), \
                mock.patch.object(guard, "_repository_mark", return_value=MARK), \
                mock.patch.object(guard, "_require_green", side_effect=red):
            for program, selector, target, wrapper, separator in itertools.product(
                    programs, selectors, targets, wrappers, separators):
                inner = " ".join(part for part in (program, "pr merge", selector, target, H) if part)
                command = separator.format(wrapper.format(inner))
                cases += 1
                silent += guard.merge_refusal("Bash", {"command": command}, str(HERE)) is None
        self.assertEqual((cases, silent), (2304, 0))


if __name__ == "__main__":
    unittest.main()
