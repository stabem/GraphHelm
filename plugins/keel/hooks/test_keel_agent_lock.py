"""Table test for the Keel agent lock (#2987) and the route card (#2995).

Cost: pure functions, file reads and two hook-command subprocesses for the card; offline, no host needed.
"""
import json
import os
import re
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import keel_agent_lock as lock  # noqa: E402
import keel_route_card as route_card  # noqa: E402

COPY = HERE.parents[1] / "graphhelm" / "hooks" / "keel_agent_lock.py"
ROUTE_COPY = HERE.parents[1] / "graphhelm" / "hooks" / "keel_route_card.py"
PLUGINS = HERE.parents[1]
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0

REFUSED = [
    ("cat <<EOF\nx\nEOF", "heredoc"),
    ("cat <<-EOF\nx\nEOF", "heredoc"),
    ("cat << 'EOF'\nx\nEOF", "heredoc"),
    ('cat <<"EOF"\nx\nEOF', "heredoc"),
    ("cat <<\\EOF\nx\nEOF", "heredoc"),
    ('git commit -m "$(cat <<\'EOF\'\nmsg\nEOF\n)"', "heredoc"),
    ("echo `cat <<EOF\nx\nEOF`", "heredoc"),
    ("sleep 5", "sleep"),
    ("sleep 0.5 && echo done", "sleep"),
    ("make; sleep 2", "sleep"),
    ("if x; then sleep 1; fi", "sleep"),
    ("time sleep 5", "sleep"),
    ("/usr/bin/sleep 5", "sleep"),
    ("x=$(sleep 5)", "sleep"),
    ("Start-Sleep -Seconds 5", "sleep"),
    ("start-sleep 5", "sleep"),
    ("git stash", "stash"),
    ("git stash pop", "stash"),
    ("git stash push -m x", "stash"),
    ("git stash drop", "stash"),
    ("git -C x stash pop", "stash"),
    ("git -c core.pager=cat stash apply", "stash"),
    ("cd x && git stash", "stash"),
    ("timeout 5 sleep 1", "sleep"),
    ("timeout -s KILL 5 sleep 1", "sleep"),
    ("timeout --signal=KILL --kill-after 2 5 sleep 1", "sleep"),
    ("make && timeout 5m git stash", "stash"),
]
PASSED = [
    ("", None),
    ("echo hi", None),
    ('git commit -m "use << in the message"', None),
    ("git commit -m 'git stash and sleep 5 and cat <<EOF'", None),
    ('echo "sleep 5"', None),
    ("cat <<< word", None),
    ("echo $((1<<2))", None),
    ("echo a # <<EOF", None),
    ("git stash list", None),
    ("git stash show -p", None),
    ("git -C x stash list", None),
    ("git checkout stash-fix", None),
    ("git log --grep stash", None),
    ("grep sleep f", None),
    ("cat tools/sleep.txt", None),
    ("python sleep.py 5", None),
    ("./sleep.sh 5", None),
    ("echo sleep 5", None),
    ("git status", None),
    ("timeout 30 python x.py", None),
    ("timeout -s KILL 30 python sleep.py", None),
    ("timeout 5", None),
]


def agent_call(subagent_type, prompt, tool="Agent"):
    return json.dumps({"tool_name": tool, "tool_input": {"subagent_type": subagent_type, "prompt": prompt}}).encode()


BAD_BRIEFS = [
    "no identity line at all",
    "Session: keel-author fix the lock",
    "Session: keel-reviewer",
    "`Session: keel-author <task>` is what I was given",
    "Session: <keel-scout> [x]",
    "Session: keel:keel-author [a1]",
    "Session: Keel-Author [a1]",
    "Session:",
    "Session: `keel-author`",
    # #2995: an unfilled template is refused. The first case was a good brief in #2987 (the `<` was
    # stripped); it is refused now by intent.
    "Do the task.\nSession: <session name> [ref]",
    "Session: <your ListAgents name [ref]> · Head: <sha8>",
    "Session: Real name [a1] (keel-author subagent)\nSession: <your session name> [ref]",
    "Session: <your session name> [ref] (keel-author subagent)\nSession: Real name [a1]",
    "`Session: <your session name> [ref] (keel-author subagent)`",
    "Quote of the template: `Session: <name>` and nothing else",
]
GOOD_BRIEFS = [
    "Session: Token economy [a39368] (keel-author subagent) · Head: f4c6ea82",
    "`Session: Token economy GraphHelm subagents [a39368] (keel-author subagent)`",
    "Session: orchestrator without a ref (keel-reviewer subagent)",
    "Wrong: `Session: keel-author`\nSession: Real name [a1] (keel-reviewer subagent)",
    # a filled line with a placeholder after the name is the identity line, not a template
    "Session: Token economy [a1] (keel-author subagent) · Head: <sha8 of your head>",
    # the template quoted in a code span, after or before a filled line, is not refused
    "Session: Real name [a1] (keel-author subagent)\nDo not write `Session: <your session name> [ref]` literally.",
    "Wrong: `Session: <your session name>`\nSession: Real name [a1] (keel-reviewer subagent)",
    "Session: Real name [a1] (keel-author subagent)\n`Session: <name>`",
]
CALLERS = {
    "keel:keel-author": True,
    "keel:keel-reviewer": True,
    "keel:keel-scout": True,
    "graphhelm:keel-author": True,
    "graphhelm:keel-reviewer": True,
    None: False,
    "": False,
    "keel-author": False,
    "other:keel-author": False,
    "keel:keel-authority": False,
    "keel:keel-journey-qa": False,
    "graphhelm:keel-journey-qa": False,
    "general-purpose": False,
    7: False,
}


# The lock as it was on main before the merge lock read parsed commands (#3165), against this one.
# main at daaf8650. One letter per variant in VARIANTS: h heredoc, s sleep, t stash, m merge, . passes.
# (command from main's tests, what main refused, what this lock refuses)
COMPARED = (
    ('$a = \'x\'; Write-Output "it\'s << fine"', '.......h', '.......h'),
    ('./sleep.sh 5', '........', '........'),
    ('/usr/bin/sleep 5', 'ssss....', 'sssssss.'),
    ('Get-Content C:\\sleep\\a.txt', '........', '........'),
    ('Start-Sleep -Seconds 5', 'ssss....', 'sssssss.'),
    ('bash -c "gh pr merge 12"', 'mmmmmmmm', 'mmmmmmmm'),
    ("cat << 'EOF'\nx\nEOF", 'hhhhhhh.', 'hhhhhhh.'),
    ('cat <<"EOF"\nx\nEOF', 'hhhhhhh.', 'hhhhhhh.'),
    ('cat <<-EOF\nx\nEOF', 'hhhhhhh.', 'hhhhhhh.'),
    ('cat <<< word', '........', '........'),
    ('cat <<EOF', 'hhhhhhh.', 'hhhhhhh.'),
    ('cat <<EOF\nx\nEOF', 'hhhhhhh.', 'hhhhhhh.'),
    ('cat <<\\EOF\nx\nEOF', 'hhhhhhh.', 'hhhhhhh.'),
    ('cat tools/sleep.txt', '........', '........'),
    ('cd x && gh pr merge 12', 'mmmmmmmm', 'mmmmmmmm'),
    ('cd x && git stash', 'ttttttt.', 'ttttttt.'),
    ('echo "sleep 5"', '........', '........'),
    ('echo $((1<<2))', '........', '........'),
    ("echo 'ção' && sleep 1", 'sssssss.', 'sssssss.'),
    ('echo `cat <<EOF\nx\nEOF`', 'hhhhhhh.', 'hhhhhhh.'),
    ('echo a # <<EOF', '........', '........'),
    ('echo sleep 5', '........', '........'),
    ('gh api -X PUT repos/o/r/pulls/12/merge -f merge_method=squash', 'mmmmmmmm', 'mmmmmmmm'),
    ('gh api repos/o/r/pulls/12', '........', '........'),
    ('gh api repos/o/r/pulls/12/merge -X PUT', 'mmmmmmmm', 'mmmmmmmm'),
    ('gh pr merge 12 --squash --match-head-commit abc', 'm..mmmmm', 'm..mmmmm'),
    ('gh pr view 12', '........', '........'),
    ('git -C x stash list', '........', '........'),
    ('git -C x stash pop', 't..t....', 't..tttt.'),
    ('git -c core.pager=cat stash apply', 't..t....', 't..tttt.'),
    ('git checkout stash-fix', '........', '........'),
    ('git commit -F msg.txt', '........', '........'),
    ('git commit -m "$(cat <<\'EOF\'\nmsg\nEOF\n)"', 'hhhhhhh.', 'hhhhhhh.'),
    ('git commit -m "use << in the message"', '........', '........'),
    ("git commit -m 'git stash and sleep 5 and cat <<EOF'", '.......h', '.......h'),
    ('git log --grep stash', '........', '........'),
    ('git stash', 't..t....', 't..tttt.'),
    ('git stash drop', 't..t....', 't..tttt.'),
    ('git stash list', '........', '........'),
    ('git stash pop', 't..t....', 't..tttt.'),
    ('git stash push -m x', 't..t....', 't..tttt.'),
    ('git stash show -p', '........', '........'),
    ('git status', '........', '........'),
    ('grep sleep f', '........', '........'),
    ('if x; then sleep 1; fi', 'sssssss.', 'sssssss.'),
    ('make && timeout 5m git stash', 'ttttttt.', 'ttttttt.'),
    ('make; sleep 2', 's..ssss.', 's..ssss.'),
    ('python sleep.py 5', '........', '........'),
    ("sh -c 'gh pr merge 12 --squash'", 'mmmmmmmm', 'mmmmmmmm'),
    ('sleep', '.ss.....', '.ss.....'),
    ('sleep 0.5 && echo done', 'ssss....', 'sssssss.'),
    ('sleep 3', 'ssss....', 'sssssss.'),
    ('sleep 5', 'ssss....', 'sssssss.'),
    ('start-sleep 5', 'ssss....', 'sssssss.'),
    ('time sleep 5', 's..s....', 's..ssss.'),
    ('timeout --signal=KILL --kill-after 2 5 sleep 1', 's..s....', 's..ssss.'),
    ('timeout -s KILL 30 python sleep.py', '........', '........'),
    ('timeout -s KILL 5 sleep 1', 's..s....', 's..ssss.'),
    ('timeout 5 sleep 1', 's..s....', 's..ssss.'),
    ('x=$(sleep 5)', 'ssss....', 'sssssss.'),
)
VARIANTS = (lambda c: c,  # bare, a substitution or a quoted word as argument, assignments, wrappers
            lambda c: " ".join([c.split(" ")[0], "$(pwd)", *c.split(" ")[1:]]),
            lambda c: " ".join([c.split(" ")[0], '"q"', *c.split(" ")[1:]]),
            lambda c: "A=1 " + c,
            lambda c: "A=$(pwd) " + c,
            lambda c: "timeout $(echo 5) " + c,
            lambda c: f"echo $({c})",
            lambda c: f"bash -c '{c}'")
LETTERS = {"heredoc": "h", "sleep": "s", "stash": "t", "merge": "m"}
# The reviewer's cases. Main refused the first table; the second is new: a substitution hides nothing.
KEPT = {
    "stash": ('git stash', 'git -C $(pwd) stash', 'git -C `pwd` stash', 'git stash push -m $(date)', 'git stash push -m "x"', 'A=1 git stash', 'timeout 60 git stash', 'env git stash', 'cd $(pwd) && git stash', '(git stash)',),
    "sleep": ('sleep 5', 'sleep $(echo 5)', 'sleep `echo 5`', 'sleep "5"', 'A=1 sleep 5', 'timeout 60 sleep 5', 'nohup sleep $(echo 5)', 'true; sleep $((2 + 3))',),
    "merge": ('gh pr merge 5', 'gh pr merge $(cat n)', 'gh pr merge "$N"', 'A=1 gh pr merge 5', 'bash -c "gh pr merge 5"', 'echo $(gh pr merge 5)', 'gh api repos/$(x)/pulls/5/merge',),
}
ADDED = {
    "stash": ('echo $(git stash)', 'A=$(pwd) git stash',),
    "sleep": ('echo $(sleep 5)', 'timeout $(echo 5) sleep 9', 'echo "$(sleep 5)"',),
    "merge": ('gh -R $(x) pr merge 5',),
}
# (tool, command, the rule for an agent that may not merge, `typed_merge`), each as the shell reads it.
AS_THE_SHELL_READS = (
    # A wrapper's options, with or without a value, stand before the command it runs.
    ("Bash", "sudo -E git stash", "stash", False),
    ("Bash", "sudo -nu root git stash", "stash", False),
    ("Bash", "sudo -uroot git stash", "stash", False),
    ("Bash", "sudo --user root git stash", "stash", False),
    ("Bash", "sudo -u git stash", None, False),  # runs `stash` as the user git
    ("Bash", "/usr/bin/env -u A B=1 git stash", "stash", False),
    ("Bash", "nice -n 5 sleep 1", "sleep", False),
    ("Bash", "nice -n5 sleep 1", "sleep", False),
    ("Bash", "time -f %e -p sleep 1", "sleep", False),
    ("Bash", "ls | xargs -0 -n 1 git stash push", "stash", False),
    # An option with an optional value takes none from the next word; an escaped value is still a value.
    ("Bash", "ls | xargs --max-lines git stash", "stash", False),
    ("Bash", "ls | xargs --process-slot-var S git stash", "stash", False),
    ("Bash", "ls | xargs -d \\n git stash", "stash", False),
    ("Bash", "ls | xargs -d \\; git stash", "stash", False),
    ("Bash", "nice -n \\5 sleep 1", "sleep", False),
    ("Bash", "nice --adj 5 sleep 1", "sleep", False),
    ("Bash", "env -a x git stash", "stash", False),
    ("Bash", "command -v sleep git", None, False),  # looks the names up, runs nothing
    ("Bash", "sudo -E gh pr merge 5", "merge", True),
    ("Bash", "env -i gh pr merge 5", "merge", True),
    # A shift is no heredoc, and what stands after it is still read.
    ("Bash", "(( mask = 1<<3 ))", None, False),
    ("Bash", "(( mask = (a + 1)<<n ))\necho \"$(git stash)\"", "stash", False),
    ("Bash", "((cat <<EOF\nx\nEOF\n); ls)", "heredoc", False),
    ("Bash", "x=$(<<EOF cat\nx\nEOF\n)", "heredoc", False),
    ("Bash", "true;((cat <<EOF\nx\nEOF\n); ls)", "heredoc", False),
    ("Bash", "echo $((1+2)); cat <<EOF\nx\nEOF", "heredoc", False),
    ("Bash", 'echo "$(echo ((1)); cat <<EOF\nx\nEOF)"', "heredoc", False),
    # A PowerShell block comment runs nothing and hides nothing; inside a word it is no comment.
    ("PowerShell", "<#\nStart-Sleep 5\n#>\ngit status", None, False),
    ("PowerShell", "<# don't #>\ngit stash", "stash", False),
    ("PowerShell", "<# don't #>\ngh pr merge 5", "merge", True),
    ("PowerShell", "echo a<# ; git stash #>", "stash", False),
    ("PowerShell", "echo a` <# ; git stash #>", "stash", False),
    # In PowerShell a backtick and a blank outside a word is white space, so a comment may follow it.
    ("PowerShell", "Get-Item a ` # don't\ngit stash", "stash", False),
    ("PowerShell", "Get-Item a ` # don't\nStart-Sleep 5", "sleep", False),
    ("PowerShell", "Get-Item a ` # git stash", None, False),
    ("PowerShell", "Get-Item a ` <# don't #>\ngh pr merge 5", "merge", True),
    ("PowerShell", "echo a` # ; git stash", "stash", False),
    ("PowerShell", "echo 1` <# \ngit stash", "stash", False),
    # There a comment also follows a quoted word, a closed block or a variable that starts the command.
    ("PowerShell", "echo \"q\"# don't\ngit stash", "stash", False),
    ("PowerShell", "echo a\"q\"# ; git stash", "stash", False),
    ("PowerShell", "$v=<# don't #>1\ngit stash", "stash", False),
    ("PowerShell", "echo $v# ; git stash", "stash", False),
    ("PowerShell", "if ($a) {ls}# don't\ngit stash", "stash", False),
    # A `#` inside a word, also after an escaped character, starts no comment.
    ("Bash", "# git stash; sleep 5", None, False),
    ("Bash", "# don't\ngit stash", "stash", False),
    ("Bash", "echo a#b; gh pr merge 5 --squash", "merge", True),
    ("Bash", "echo \\a#b; git stash", "stash", False),
    ("Bash", "echo a\\ #b; gh pr merge 5", "merge", True),
    ("Bash", "echo a \\\n# don't\ngit stash", "stash", False),
    # Quotes, escapes and here-strings end where the shell ends them.
    ("Bash", 'echo "x\\"y"; cat <<EOF\nx\nEOF', "heredoc", False),
    ("Bash", 'echo "a $(echo "$(sleep 5)") b"', "sleep", False),
    ("Bash", 'echo \\a"b <<EOF"', None, False),
    ("Bash", "echo @'\nx'y; gh pr merge 5", "merge", True),
    ("PowerShell", '$r = @"\nsay "hi\n"@\ngit stash', "stash", False),
    ("PowerShell", '$r = @"\na "b\n"@\ngh pr merge 5', "merge", True),
    ("PowerShell", "$(( << cmd\nsleep 5", "sleep", False),
    # `gh` options that take a value, and a shell told to run a merge.
    ("Bash", "gh --preview x pr merge 5", "merge", True),
    ("Bash", "gh api graphql --field query='mutation{mergePullRequest(input:{})}'", "merge", True),
    ("Bash", "cmd /q /c gh pr merge 5", "merge", True),
    ("Bash", "gh pr", None, False),
)


class KeelAgentLock(unittest.TestCase):
    def test_a_command_is_read_as_the_shell_reads_it(self):
        for tool, command, rule, merges in AS_THE_SHELL_READS:
            with self.subTest(tool=tool, command=command):
                found = lock.refusal(command, tool, may_merge=False)
                self.assertEqual(found and found[0], rule)
                self.assertIs(lock.typed_merge(command, tool), merges)

    def test_no_refusal_is_lost_against_main(self):
        for command, before, after in COMPARED:
            found = [lock.refusal(variant(command), "Bash", may_merge=False) for variant in VARIANTS]
            with self.subTest(command=command):
                self.assertEqual("".join(LETTERS[f[0]] if f else "." for f in found), after)
                self.assertEqual([a for b, a in zip(before, after) if b != "."], [b for b in before if b != "."])

    def test_no_refusal_is_lost(self):
        for table in (KEPT, ADDED):
            for rule, commands in table.items():
                for command in commands:
                    with self.subTest(command=command):
                        found = lock.refusal(command, "Bash", may_merge=False)
                        self.assertEqual(found and found[0], rule)
        for command in ("echo $((sleep + 1))", 'echo "$(( sleep * 2 ))"'):
            with self.subTest(command=command):
                self.assertIsNone(lock.refusal(command, "Bash", may_merge=False))

    def test_a_nul_byte_and_a_huge_command_are_decided(self):
        self.assertEqual(lock.refusal("git stash \x000\x00", "Bash")[0], "stash")
        self.assertTrue(lock.typed_merge("echo \x001\x00; gh pr merge 5", "Bash"))
        for tool, text in (("Bash", "x <<w\n" * 30000), ("PowerShell", "x @'\n" * 30000), ("Bash", "$(" * 50000),
                           ("PowerShell", " <#" * 50000), ("PowerShell", "a#" * 90000), ("Bash", "((" * 50000),
                           ("Bash", "((" + "(a)" * 50000), ("Bash", "$((" * 50000), ("Bash", "$(('('))" * 22000)):
            with self.subTest(text=text[:10]):  # quadratic reading would not end within the runner's time limit
                self.assertFalse(lock.typed_merge(text, tool))
                lock.refusal(text, tool)
        # Above the bound the merge rule reads the text: a mention is refused too.
        self.assertTrue(lock.typed_merge("x " * lock.MAX_READ + "# gh pr merge", "Bash"))
        self.assertFalse(lock.typed_merge("x " * lock.MAX_READ, "Bash"))

    def test_who_is_bound(self):
        for agent_type, bound in CALLERS.items():
            with self.subTest(agent_type=agent_type):
                self.assertIs(lock.is_keel_agent(agent_type), bound)

    def test_refused_and_passed_commands_in_bash(self):
        for command, rule in REFUSED:
            with self.subTest(command=command):
                found = lock.refusal(command, "Bash")
                self.assertIsNotNone(found)
                self.assertEqual(found[0], rule)
                self.assertTrue(found[1])
        for command, _ in PASSED:
            with self.subTest(command=command):
                self.assertIsNone(lock.refusal(command, "Bash"))

    def test_powershell_keeps_sleep_and_stash_but_not_the_heredoc_rule(self):
        self.assertEqual(lock.refusal("Start-Sleep -Seconds 5", "PowerShell")[0], "sleep")
        self.assertEqual(lock.refusal("git stash pop", "PowerShell")[0], "stash")
        self.assertEqual(lock.refusal("sleep 3", "PowerShell")[0], "sleep")
        self.assertIsNone(lock.refusal("git stash list", "PowerShell"))
        self.assertIsNone(lock.refusal("Get-Content C:\\sleep\\a.txt", "PowerShell"))
        self.assertIsNone(lock.refusal("$a = 'x'; Write-Output \"it's << fine\"", "PowerShell"))

    def test_message_names_the_rule_and_the_allowed_form(self):
        self.assertIn("file", lock.refusal("cat <<EOF", "Bash")[1])
        self.assertIn("itself", lock.refusal("sleep 5", "Bash")[1])
        self.assertIn("branch", lock.refusal("git stash", "Bash")[1])

    def test_decision_denies_only_a_bound_caller_with_exit_zero_json(self):
        event = {"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "sleep 5"}}
        main_session = json.dumps(event).encode()
        self.assertIsNone(lock.decide(main_session))
        agent = json.dumps({**event, "agent_type": "keel:keel-author"}).encode()
        reply = json.loads(lock.decide(agent))
        out = reply["hookSpecificOutput"]
        self.assertEqual((out["hookEventName"], out["permissionDecision"]), ("PreToolUse", "deny"))
        self.assertIn("sleep", out["permissionDecisionReason"])
        clean = json.dumps({**event, "agent_type": "keel:keel-author", "tool_input": {"command": "ls"}}).encode()
        self.assertIsNone(lock.decide(clean))
        other_tool = json.dumps({**event, "agent_type": "keel:keel-author", "tool_name": "Read"}).encode()
        self.assertIsNone(lock.decide(other_tool))

    def test_only_the_reviewer_may_merge(self):
        merges = ["gh pr merge 12 --squash --match-head-commit abc",
                  "cd x && gh pr merge 12",
                  "gh api -X PUT repos/o/r/pulls/12/merge -f merge_method=squash",
                  "gh api repos/o/r/pulls/12/merge -X PUT"]
        for command in merges:
            for agent in ("keel:keel-author", "graphhelm:keel-author", "keel:keel-scout"):
                with self.subTest(command=command, agent=agent):
                    raw = json.dumps({"agent_type": agent, "tool_name": "Bash",
                                      "tool_input": {"command": command}}).encode()
                    out = json.loads(lock.decide(raw))["hookSpecificOutput"]
                    self.assertEqual(out["permissionDecision"], "deny")
                    self.assertIn("reviewer", out["permissionDecisionReason"])
            for agent in ("keel:keel-reviewer", "graphhelm:keel-reviewer", None):
                with self.subTest(command=command, agent=agent):
                    raw = json.dumps({"agent_type": agent, "tool_name": "Bash",
                                      "tool_input": {"command": command}}).encode()
                    self.assertIsNone(lock.decide(raw))
        for command in ('bash -c "gh pr merge 12"', "sh -c 'gh pr merge 12 --squash'",
                        "curl -X PUT https://api.github.com/repos/o/r/pulls/12/merge"):
            with self.subTest(command=command):
                self.assertEqual(lock.refusal(command, "Bash", may_merge=False)[0], "merge")
                self.assertIsNone(lock.refusal(command, "Bash", may_merge=True))
        for tool in ("mcp__github__merge_pull_request", "mcp__plugin_x__Merge_PR"):
            with self.subTest(tool=tool):
                raw = json.dumps({"agent_type": "keel:keel-author", "tool_name": tool, "tool_input": {}}).encode()
                self.assertEqual(json.loads(lock.decide(raw))["hookSpecificOutput"]["permissionDecision"], "deny")
                raw = json.dumps({"agent_type": "keel:keel-reviewer", "tool_name": tool, "tool_input": {}}).encode()
                self.assertIsNone(lock.decide(raw))
        for command in ("gh pr view 12", "gh api repos/o/r/pulls/12", "git commit -F msg.txt"):
            with self.subTest(command=command):
                self.assertIsNone(lock.refusal(command, "Bash", may_merge=False))

    def test_no_keel_agent_edits_an_approved_journey_but_drafts_stay_open(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            jdir = Path(tmp) / ".graphhelm" / "journeys"
            jdir.mkdir(parents=True)
            (jdir / "ok.journey.yaml").write_text("id: ok\nstatus: approved\n", encoding="utf-8")
            (jdir / "ok.json").write_text("{}", encoding="utf-8")
            (jdir / "draft.journey.yaml").write_text("id: d\nstatus: draft\n", encoding="utf-8")
            approved = [".graphhelm/journeys/ok.journey.yaml", ".graphhelm/journeys/ok.json",
                        str(jdir / "ok.journey.yaml")]
            if os.name == "nt":  # the same file on a disk that ignores letter case
                approved.append(".GraphHelm/Journeys/ok.journey.yaml")
            open_ = [".graphhelm/journeys/draft.journey.yaml", ".graphhelm/journeys/new.journey.yaml",
                     ".graphhelm/journeys/new.json", "core/graph/src/lib.rs"]
            for tool, key in (("Edit", "file_path"), ("Write", "file_path"), ("MultiEdit", "file_path"),
                              ("NotebookEdit", "notebook_path")):
                for path in approved:
                    for agent in ("keel:keel-author", "keel:keel-reviewer", "keel:keel-scout"):
                        with self.subTest(tool=tool, path=path, agent=agent):
                            raw = json.dumps({"agent_type": agent, "tool_name": tool, "cwd": tmp,
                                              "tool_input": {key: path}}).encode()
                            out = json.loads(lock.decide(raw))["hookSpecificOutput"]
                            self.assertEqual(out["permissionDecision"], "deny")
                            self.assertIn("approved", out["permissionDecisionReason"])
                    with self.subTest(tool=tool, path=path, caller="main session"):
                        self.assertIsNone(lock.decide(json.dumps({"tool_name": tool, "cwd": tmp,
                                                                  "tool_input": {key: path}}).encode()))
                for path in open_:
                    with self.subTest(tool=tool, path=path):
                        raw = json.dumps({"agent_type": "keel:keel-author", "tool_name": tool, "cwd": tmp,
                                          "tool_input": {key: path}}).encode()
                        self.assertIsNone(lock.decide(raw))

    def test_both_hooks_json_send_edits_to_the_lock(self):
        for plugin in ("keel", "graphhelm"):
            hooks = json.loads((PLUGINS / plugin / "hooks" / "hooks.json").read_text(encoding="utf-8"))
            matchers = [entry["matcher"] for entry in hooks["hooks"]["PreToolUse"]
                        if any("keel_agent_lock.py" in " ".join(h.get("args", [])) and "onFailure" not in h
                               for h in entry["hooks"])]
            with self.subTest(plugin=plugin):
                self.assertEqual(len(matchers), 1)
                self.assertTrue({"Edit", "Write", "MultiEdit", "NotebookEdit", "Bash", "mcp__.*merge.*"} <= set(matchers[0].split("|")))

    def test_a_brief_that_starts_a_keel_agent_needs_a_session_name_that_is_not_a_role(self):
        for agent in ("keel-author", "keel:keel-reviewer", "graphhelm:keel-scout", "keel-journey-qa"):
            for brief in BAD_BRIEFS:
                with self.subTest(agent=agent, brief=brief):
                    out = json.loads(lock.decide(agent_call(agent, brief)))["hookSpecificOutput"]
                    self.assertEqual(out["permissionDecision"], "deny")
                    self.assertIn("Session:", out["permissionDecisionReason"])
                    self.assertIn("(keel-author subagent)", out["permissionDecisionReason"])
            for brief in GOOD_BRIEFS:
                with self.subTest(agent=agent, brief=brief):
                    self.assertIsNone(lock.decide(agent_call(agent, brief)))
        self.assertIn("deny", lock.decide(agent_call("keel-author", 5)))

    def test_any_other_agent_is_never_refused(self):
        for agent in ("general-purpose", "Explore", "other:keel-author", "keel:keel-authority", "", None, 7):
            with self.subTest(agent=agent):
                self.assertIsNone(lock.decide(agent_call(agent, "Session: keel-author")))
        for raw in (b'{"tool_name": "Agent"}', b'{"tool_name": "Agent", "tool_input": []}'):
            self.assertIsNone(lock.decide(raw))
        self.assertIsNone(lock.decide(json.dumps({"tool_name": "Agent", "tool_input": {"prompt": "x"}}).encode()))
        self.assertIsNone(lock.decide(json.dumps({"tool_name": "Read", "tool_input": {
            "subagent_type": "keel-author", "prompt": "x"}}).encode()))

    def test_a_broken_input_lets_the_command_through_and_says_so(self):
        for raw in (b"", b"not json", b"[]", b'{"agent_type": "keel:keel-author", "tool_name": "Bash"}',
                    b'{"agent_type": "keel:keel-author", "tool_name": "Bash", "tool_input": {"command": 5}}',
                    b"\xff\xfe"):
            with self.subTest(raw=raw):
                reply = lock.decide(raw)
                if reply is not None:
                    self.assertNotIn("permissionDecision", reply)
                    self.assertIn("skipped", reply)

    def test_non_ascii_command_is_read_as_utf8(self):
        raw = json.dumps({"agent_type": "keel:keel-author", "tool_name": "Bash",
                          "tool_input": {"command": "echo '\u00e7\u00e3o' && sleep 1"}}).encode()
        self.assertIn("deny", lock.decide(raw))

    def test_the_graphhelm_plugin_ships_the_same_file(self):
        # A plugin cannot read a sibling plugin's files, so each ships the file; this is the one source.
        self.assertEqual(COPY.read_bytes().replace(b"\r\n", b"\n"),
                         (HERE / "keel_agent_lock.py").read_bytes().replace(b"\r\n", b"\n"))


STEPS = ("read-only question", "write", "mechanical write", "review, then merge", "journey QA")


def rows():
    out = {}
    for line in route_card.CARD.splitlines():
        cells = [cell.strip() for cell in line.split(" | ")]
        if len(cells) == 4:
            for step in STEPS:
                if cells[0] == step or cells[0].startswith(step + " ("):
                    out[step] = cells
    return out


def agent_model(agent):
    namespace, name = agent.split(":")
    text = (PLUGINS / ("keel" if namespace == "keel" else "graphhelm") / "agents" / (name + ".md")).read_text("utf-8")
    return re.search(r"^model: (\w+)$", text, re.MULTILINE).group(1)


class RouteCard(unittest.TestCase):
    def test_the_card_has_one_row_per_step_and_is_short(self):
        self.assertEqual(tuple(rows()), STEPS)
        self.assertLessEqual(len(route_card.CARD.splitlines()), 25)

    def test_every_agent_exists_with_the_model_the_card_names(self):
        for step, (_, agent, model, _) in rows().items():
            with self.subTest(step=step):
                if step == "mechanical write":
                    self.assertTrue(model.startswith("haiku"))  # a per-call override of the author's model
                    self.assertEqual(agent, rows()["write"][1])
                else:
                    self.assertEqual(agent_model(agent), model)

    def test_every_skill_the_card_names_is_shipped_by_the_keel_plugin(self):
        for step, (_, _, _, skills) in rows().items():
            for skill in re.findall(r"keel:([\w-]+)", skills):
                with self.subTest(step=step, skill=skill):
                    self.assertTrue((PLUGINS / "keel" / "skills" / skill / "SKILL.md").is_file())

    def test_the_default_family_is_keel_and_the_exception_is_named(self):
        self.assertIn("default family is `keel:`", route_card.CARD)
        self.assertEqual([step for step, row in rows().items() if row[1].startswith("graphhelm:")], ["journey QA"])
        self.assertFalse((PLUGINS / "keel" / "agents" / "keel-journey-qa.md").exists())

    def test_the_hook_command_from_hooks_json_prints_the_card_as_session_context(self):
        for plugin in ("keel", "graphhelm"):
            with self.subTest(plugin=plugin):
                spec = json.loads((PLUGINS / plugin / "hooks" / "hooks.json").read_text("utf-8"))
                entries = [e for e in spec["hooks"]["SessionStart"]
                           if "keel_route_card.py" in json.dumps(e)]
                self.assertEqual(len(entries), 1)
                self.assertEqual(entries[0]["matcher"], "startup|resume|clear|compact")
                hook = entries[0]["hooks"][0]
                root = str(PLUGINS / plugin)
                args = [a.replace("${CLAUDE_PLUGIN_ROOT}", root) for a in hook["args"]]
                done = subprocess.run([sys.executable, *args], input=b"", capture_output=True, timeout=30, creationflags=NO_WINDOW)
                self.assertEqual(done.returncode, 0)
                self.assertEqual(done.stderr, b"")
                out = json.loads(done.stdout.decode("ascii"))["hookSpecificOutput"]
                self.assertEqual((out["hookEventName"], out["additionalContext"]), ("SessionStart", route_card.CARD))

    def test_a_script_that_cannot_run_prints_nothing_and_exits_zero(self):
        spec = json.loads((PLUGINS / "keel" / "hooks" / "hooks.json").read_text("utf-8"))
        hook = [e for e in spec["hooks"]["SessionStart"]][0]["hooks"][0]
        args = [a.replace("${CLAUDE_PLUGIN_ROOT}", str(HERE / "missing")) for a in hook["args"]]
        done = subprocess.run([sys.executable, *args], input=b"", capture_output=True, timeout=30, creationflags=NO_WINDOW)
        self.assertEqual((done.returncode, done.stdout, done.stderr), (0, b"", b""))

    def test_the_graphhelm_plugin_ships_the_same_file(self):
        self.assertEqual(ROUTE_COPY.read_bytes().replace(b"\r\n", b"\n"),
                         (HERE / "keel_route_card.py").read_bytes().replace(b"\r\n", b"\n"))


if __name__ == "__main__":
    unittest.main()
