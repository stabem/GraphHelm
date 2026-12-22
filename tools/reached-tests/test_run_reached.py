"""Focused contract tests for run_reached.py; no build, Runtime, browser, or shell (only `cargo metadata`)."""
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import warnings
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run_reached as rr

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = rr.NO_WINDOW


_FIXED_FINGERPRINT = {"tree": "t", "tools": {}, "toolsSha256": "a", "envSha256": "b"}


class RunnerContracts(unittest.TestCase):
    """Orchestration contracts; the fingerprint and preflight seams have their own suite below."""

    def setUp(self):
        # Orchestration fixtures do not exercise the host CLI unless a test opts in. Keep an
        # unrelated installed binary from changing resolution before the seams below are reached.
        self._graphhelm_env = patch.dict(os.environ, {"GRAPHHELM_CLI": ""})
        self._graphhelm_env.start()
        self.addCleanup(self._graphhelm_env.stop)
        for name, value in (("_fingerprint", lambda *unused: dict(_FIXED_FINGERPRINT)),
                            ("_preflight", lambda *unused: ([], [])),
                            ("_reusable_results", lambda *unused: ({}, None))):
            patcher = patch.object(rr, name, side_effect=value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def test_plan_json_stdout_is_short_and_the_file_keeps_the_full_plan(self):
        """A real runner process must not dump a large selector result to the agent."""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repo = root / "repo"
            selector = repo / "tools/reached-tests/reached_tests.py"
            selector.parent.mkdir(parents=True)
            plan = {"steps": [{"argv": ["python", "-c", "pass"], "cwd": ".", "slot": False}
                              for _ in range(103)], "evidence": "x" * 430000}
            selector.write_text("import json\nprint(json.dumps(" + repr(plan) + "))\n", encoding="utf-8")
            runner = selector.with_name("run_reached.py")
            runner.write_bytes(Path(rr.__file__).read_bytes())
            for argv in (["init", "-q"], ["add", "."],
                         ["-c", "user.name=T", "-c", "user.email=t@example.test", "commit", "-qm", "fixture"]):
                subprocess.run(["git", *argv], cwd=repo, check=True, capture_output=True,
                               creationflags=NO_WINDOW, timeout=30)
            output = root / "report.json"
            child = subprocess.run(
                [sys.executable, str(runner), "--repo", str(repo), "--base", "HEAD",
                 "--plan", "--json", "--output", str(output)],
                capture_output=True, text=True, creationflags=NO_WINDOW, timeout=30)
            self.assertEqual(child.returncode, 0, child.stderr)
            self.assertLess(len(child.stdout.encode("utf-8")), 2048)
            summary = json.loads(child.stdout)
            self.assertEqual(summary["status"], "planned")
            self.assertIn("planned 103", summary["summary"])
            self.assertEqual(summary["report"], str(output.resolve()))
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["plan"], plan)
            self.assertEqual(report["schema"], "graphhelm-reached-run/1")

    def test_batch_cli_defaults_on_and_supports_explicit_opt_out(self):
        with patch.object(rr, "run", return_value=0) as run:
            self.assertEqual(rr.main(["--output", "feedback.json"]), 0)
            self.assertTrue(run.call_args.args[0].batch_slot)
            self.assertEqual(rr.main(["--output", "feedback.json", "--no-batch-slot"]), 0)
            self.assertFalse(run.call_args.args[0].batch_slot)
            self.assertEqual(rr.main(["--output", "feedback.json", "--batch-slot"]), 0)
            self.assertTrue(run.call_args.args[0].batch_slot)

    def test_default_lane_follows_the_worktree_and_explicit_lane_wins(self):
        with tempfile.TemporaryDirectory() as tmp:
            first, second = Path(tmp) / "agent-aaa", Path(tmp) / "agent-bbb"
            first.mkdir()
            second.mkdir()
            with patch.object(rr, "run", return_value=0) as run:
                rr.main(["--repo", str(first)])
                lane_a = run.call_args.args[0].lane
                rr.main(["--repo", str(second)])
                lane_b = run.call_args.args[0].lane
                rr.main(["--repo", str(first), "--lane", "mine"])
                lane_x = run.call_args.args[0].lane
        self.assertEqual(lane_a, "reached-agent-aaa")
        self.assertNotEqual(lane_a, lane_b)
        self.assertEqual(lane_x, "mine")

    def test_jobs_rejects_non_positive_before_runner(self):
        with patch.object(rr, "run", return_value=0) as run:
            self.assertEqual(rr.main(["--output", "feedback.json", "--jobs", "1"]), 0)
            self.assertEqual(run.call_args.args[0].jobs, 1)
            run.reset_mock()
            with self.assertRaises(SystemExit):
                rr.main(["--output", "feedback.json", "--jobs", "0"])
            run.assert_not_called()

    def test_batch_order_hoists_only_fmt_and_keeps_selector_indices(self):
        steps, error = rr._steps({"steps": [
            {"argv": ["python", "-c", "pass"], "cwd": ".", "slot": False},
            {"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True},
            {"argv": ["cargo", "+1.97.1", "fmt", "--all", "--", "--check"], "cwd": ".", "slot": False},
            {"argv": ["cargo", "+1.97.1", "clippy", "-p", "x"], "cwd": ".", "slot": True},
        ]})
        self.assertIsNone(error)
        ordered = rr._execution_order(steps, True)
        self.assertEqual([entry["index"] for entry in ordered], [0, 2, 1, 3])

    def test_batch_result_rejects_old_cli_and_requires_exact_prefix(self):
        parsed, error = rr._batch_result(None, 2, 0)
        self.assertIsNone(parsed)
        self.assertIn("malformed", error)
        parsed, error = rr._batch_result({"schema": "graphhelm.slot-batch-result/1",
                                          "completed": [{"index": 1, "exitCode": 0, "elapsedSeconds": 1}],
                                          "remaining": [1], "stopReason": "leaseBoundary"}, 2, 0)
        self.assertIsNone(parsed)
        self.assertIn("ordered prefix", error)

    def test_batch_result_rejects_false_green_shapes(self):
        base = {"schema": "graphhelm.slot-batch-result/1", "completed": [], "remaining": [0], "stopReason": "leaseBoundary"}
        for mutation, message in [
            ({"stopReason": "exhausted", "remaining": [], "completed": [{"index": 0, "exitCode": 3, "elapsedSeconds": 1}]}, "successfully"),
            ({"stopReason": "leaseBoundary", "completed": [{"index": True, "exitCode": 0, "elapsedSeconds": 1}]}, "ordered prefix"),
            ({"stopReason": "leaseBoundary", "remaining": [0, 0]}, "exact complement"),
            ({"stopReason": "leaseBoundary", "remaining": [], "completed": []}, "exact complement"),
        ]:
            value = dict(base)
            value.update(mutation)
            parsed, error = rr._batch_result(value, 1, 0)
            self.assertIsNone(parsed)
            self.assertIn(message, error)
        child = {"schema": "graphhelm.slot-batch-result/1",
                 "completed": [{"index": 0, "exitCode": 4, "elapsedSeconds": 1}],
                 "remaining": [], "stopReason": "childFailure"}
        parsed, error = rr._batch_result(child, 1, 4)
        self.assertEqual(error, None)
        self.assertEqual(parsed["stopReason"], "childFailure")

    def test_batch_envelope_rejects_contradictory_outer_exit(self):
        with tempfile.TemporaryDirectory() as temp:
            log = Path(temp) / "slot.log"
            valid = {"command": "workspace.slot", "ok": True,
                     "data": {"waitedSeconds": 1, "heldSeconds": 1, "exitCode": 7, "batch": {}}}
            log.write_text(json.dumps(valid) + "\n", encoding="utf-8")
            self.assertEqual(rr._batch_envelope(log, 7)[1:], (1.0, 1.0))
            for mutation in (
                {"ok": False},
                {"data": {**valid["data"], "exitCode": 0}},
                {"data": {key: value for key, value in valid["data"].items() if key != "exitCode"}},
                {"data": {**valid["data"], "exitCode": True}},
            ):
                invalid = {**valid, **mutation}
                log.write_text(json.dumps(invalid) + "\n", encoding="utf-8")
                self.assertEqual(rr._batch_envelope(log, 7), (None, None, None))

    def test_slot_refusal_is_named_instead_of_missing_batch_telemetry(self):
        # #1542: a refused slot (queue wait limit, lane cap, floor) prints ok:false with no batch.
        with tempfile.TemporaryDirectory() as temp:
            log = Path(temp) / "slot.log"
            refusal = {"ok": False, "command": "workspace.slot", "data": {"heldSeconds": 0, "waitedSeconds": 600.0},
                       "diagnostics": [{"code": "GHCLI037_WORKSPACE_REFUSED", "severity": "error",
                                        "message": "not served within --max-wait"}]}
            log.write_text("cargo noise\n" + json.dumps(refusal) + "\n", encoding="utf-8")
            self.assertEqual(rr._batch_envelope(log, 3), (None, None, None))
            self.assertEqual(rr._slot_refusal(log), "slot refused the batch: not served within --max-wait")
            ok = {**refusal, "ok": True}
            log.write_text(json.dumps(ok) + "\n", encoding="utf-8")
            self.assertIsNone(rr._slot_refusal(log))
            log.write_text("not json\n", encoding="utf-8")
            self.assertIsNone(rr._slot_refusal(log))

    def test_batch_runner_resumes_boundary_without_duplicate_prefix(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-batch-report.json")
            plan = {"steps": [
                {"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True},
                {"argv": ["cargo", "+1.97.1", "clippy", "-p", "x"], "cwd": ".", "slot": True},
                {"argv": [sys.executable, "-c", "pass"], "cwd": ".", "slot": False},
            ]}
            calls = []

            def fake_git(_repo, *args):
                return "sha-" + args[1] if args[0] == "rev-parse" else ""

            def fake_run(command, **kwargs):
                if command[0] == "git":
                    return subprocess.CompletedProcess(command, 0, "", "")
                calls.append((command, kwargs["env"]))
                batch = {"schema": "graphhelm.slot-batch-result/1",
                         "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1}],
                         "remaining": [1], "stopReason": "leaseBoundary"} if len(calls) == 1 else {
                         "schema": "graphhelm.slot-batch-result/1",
                         "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1}],
                         "remaining": [], "stopReason": "exhausted"}
                kwargs["stdout"].write(json.dumps({"command": "workspace.slot", "ok": True, "data": {
                    "waitedSeconds": 1, "heldSeconds": 2, "exitCode": 0, "batch": batch}}) + "\n")
                return subprocess.CompletedProcess(command, 0, "", "")

            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "BASE", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False,
                                      "graphhelm": sys.executable, "jobs": 1})()
            with patch.object(rr, "_selector", return_value=plan), patch.object(rr, "_git", side_effect=fake_git), \
                    patch.object(rr.subprocess, "run", side_effect=fake_run):
                self.assertEqual(rr.run(args), 0)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "passed")
            # The receipt a reviewer reuses must name both shas it proved (#1458).
            self.assertEqual((report["headBefore"], report["baseSha"]), ("sha-HEAD", "sha-BASE"))
            self.assertEqual([item["index"] for item in report["completed"]], [0, 1, 2])
            first = json.loads(calls[0][1]["GRAPHHELM_SLOT_BATCH"])
            second = json.loads(calls[1][1]["GRAPHHELM_SLOT_BATCH"])
            self.assertEqual(len(first["commands"]), 2)
            self.assertEqual(len(second["commands"]), 1)
            self.assertEqual(second["commands"][0], plan["steps"][1]["argv"])
            self.assertEqual(first["deadlineUnixMs"], second["deadlineUnixMs"])
            self.assertEqual(calls[0][1]["CARGO_BUILD_JOBS"], "1")
            self.assertEqual(calls[0][0][calls[0][0].index("--jobs") + 1], "1")
            self.assertEqual(calls[1][0][calls[1][0].index("--jobs") + 1], "1")

    def test_finished_batch_survives_invalid_progress_stderr(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            output = repo.parent / f"{repo.name}-progress-report.json"
            plan = {"steps": [{"argv": ["cargo", "+1.97.1", "test", "--lib"],
                               "cwd": ".", "slot": True}]}

            def fake_git(_repo, *args):
                return "HEAD" if args[0] == "rev-parse" else ""

            def fake_run(command, **kwargs):
                batch = {"schema": "graphhelm.slot-batch-result/1",
                         "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1}],
                         "remaining": [], "stopReason": "exhausted"}
                kwargs["stdout"].write(json.dumps({"command": "workspace.slot", "ok": True,
                    "data": {"waitedSeconds": 0, "heldSeconds": 1, "exitCode": 0,
                             "batch": batch}}) + "\n")
                return subprocess.CompletedProcess(command, 0, "", "")

            class InvalidProgress:
                def write(self, value):
                    if "exit 0;" in value:
                        raise OSError(22, "Invalid argument")
                    return len(value)

                def flush(self):
                    pass

            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD",
                                      "head": "HEAD", "root": "D:/gh", "lane": "test",
                                      "budget_seconds": 180, "allow_whole_package": None,
                                      "plan": False, "graphhelm": sys.executable, "jobs": 1})()
            with patch.object(rr, "_selector", return_value=plan), \
                    patch.object(rr, "_git", side_effect=fake_git), \
                    patch.object(rr.subprocess, "run", side_effect=fake_run), \
                    patch.object(rr.sys, "stderr", InvalidProgress()):
                result = rr.run(args)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(result, 0)
            self.assertEqual(report["status"], "passed")
            self.assertEqual(report["completed"][0]["index"], 0)
            self.assertEqual(report["progressErrors"], [
                {"operation": "stderr.write", "error": "[Errno 22] Invalid argument"}
            ])

    def test_unexpected_oserror_receipt_names_the_operation(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            output = repo.parent / f"{repo.name}-oserror-report.json"
            plan = {"steps": [{"argv": [sys.executable, "-c", "pass"],
                               "cwd": ".", "slot": False}]}

            def fake_git(_repo, *args):
                return "HEAD" if args[0] == "rev-parse" else ""

            def broken_child(*_args, **_kwargs):
                raise OSError(22, "Invalid argument")

            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD",
                                      "head": "HEAD", "root": "D:/gh", "lane": "test",
                                      "budget_seconds": 180, "allow_whole_package": None,
                                      "plan": False, "graphhelm": sys.executable, "jobs": 1})()
            with patch.object(rr, "_selector", return_value=plan), \
                    patch.object(rr, "_git", side_effect=fake_git), \
                    patch.object(rr.subprocess, "run", side_effect=broken_child):
                result = rr.run(args)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(result, 1)
            self.assertEqual(report["status"], "incomplete")
            self.assertIn("broken_child", report["errorTraceback"])

    def test_jobs_flag_reaches_every_slot_command_and_defaults_to_six(self):
        # #1188: the owner's rule is one root at up to 16 jobs; the runner must carry the chosen
        # count into the slot command, and an older caller without `jobs` keeps six.
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            plan = {"steps": [{"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True}]}

            def fake_git(_repo, *args):
                return "HEAD" if args[0] == "rev-parse" else ""

            def runner(jobs, stage=None, pr=None):
                calls = []

                def fake_run(command, **kwargs):
                    if command[0] == "git":
                        return subprocess.CompletedProcess(command, 0, "", "")
                    calls.append(command)
                    kwargs["stdout"].write(json.dumps({"command": "workspace.slot", "ok": True, "data": {
                        "waitedSeconds": 1, "heldSeconds": 2, "exitCode": 0, "batch": {
                            "schema": "graphhelm.slot-batch-result/1",
                            "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1}],
                            "remaining": [], "stopReason": "exhausted"}}}) + "\n")
                    return subprocess.CompletedProcess(command, 0, "", "")

                fields = {"repo": str(repo), "output": str(Path(temp).parent / (Path(temp).name + f"-jobs-{jobs}.json")),
                          "base": "HEAD", "head": "HEAD", "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                          "allow_whole_package": None, "plan": False, "graphhelm": sys.executable}
                if jobs is not None:
                    fields["jobs"] = jobs
                if stage is not None:
                    fields["stage"] = stage
                if pr is not None:
                    fields["pr"] = pr
                args = type("Args", (), fields)()
                with patch.object(rr, "_selector", return_value=plan), patch.object(rr, "_git", side_effect=fake_git),                         patch.object(rr.subprocess, "run", side_effect=fake_run):
                    self.assertEqual(rr.run(args), 0)
                return calls[0]

            sixteen = runner(16)
            self.assertEqual(sixteen[sixteen.index("--jobs") + 1], "16")
            legacy = runner(None)
            self.assertEqual(legacy[legacy.index("--jobs") + 1], "6")
            # #1470: review/merge reach the slot command; implement (the default) sends no flag.
            self.assertNotIn("--stage", legacy)  # an older CLI refuses the flag
            implement = runner(2, "implement")
            self.assertNotIn("--stage", implement)
            review = runner(2, "review")
            self.assertEqual(review[review.index("--stage") + 1], "review")
            warm = runner(2, "implement", 2505)
            self.assertEqual(warm[warm.index("--pr") + 1], "2505")
            self.assertEqual(warm[warm.index("--pr-head") + 1], "HEAD")
        with self.assertRaises(SystemExit):
            rr.main(["--output", "x.json", "--jobs", "0"])
        with self.assertRaises(SystemExit):
            rr.main(["--output", "x.json", "--jobs", "33"])
        with self.assertRaises(SystemExit):
            rr.main(["--output", "x.json", "--stage", "plan"])
        with self.assertRaises(SystemExit):
            rr.main(["--output", "x.json", "--pr", "0"])

    def test_batch_runner_observes_deadline_and_final_child_failure(self):
        def run_case(batch, cli_code):
            with tempfile.TemporaryDirectory() as temp:
                repo = Path(temp)
                subprocess = __import__("subprocess")
                subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
                (repo / "x").write_text("x", encoding="utf-8")
                subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
                subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
                output = Path(temp).parent / (Path(temp).name + "-report.json")
                plan = {"steps": [{"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True}]}
                def fake_run(command, **kwargs):
                    if command[0] == "git":
                        return subprocess.CompletedProcess(command, 0, "", "")
                    kwargs["stdout"].write(json.dumps({"command": "workspace.slot", "ok": True,
                        "data": {"waitedSeconds": 1, "heldSeconds": 1, "exitCode": cli_code, "batch": batch}}) + "\n")
                    return subprocess.CompletedProcess(command, cli_code, "", "")
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                    "root": "D:/gh", "lane": "test", "budget_seconds": 180, "allow_whole_package": None,
                    "plan": False, "batch_slot": True, "graphhelm": sys.executable})()
                def fake_git(_repo, *git_args):
                    return "HEAD" if git_args[0] == "rev-parse" else ""
                with patch.object(rr, "_selector", return_value=plan), patch.object(rr, "_git", side_effect=fake_git), \
                        patch.object(rr.subprocess, "run", side_effect=fake_run):
                    self.assertEqual(rr.run(args), 1)
                return json.loads(output.read_text(encoding="utf-8"))

        deadline = run_case({"schema": "graphhelm.slot-batch-result/1", "completed": [],
                             "remaining": [0], "stopReason": "deadline"}, 0)
        self.assertEqual(deadline["status"], "budgetExceeded")
        self.assertEqual(deadline["completed"], [])
        failed = run_case({"schema": "graphhelm.slot-batch-result/1",
                           "completed": [{"index": 0, "exitCode": 7, "elapsedSeconds": 1}],
                           "remaining": [], "stopReason": "childFailure"}, 7)
        self.assertEqual(failed["status"], "failed")
        self.assertEqual(failed["completed"][0]["returncode"], 7)

    def test_steps_preserve_cwd_and_slot_without_shell(self):
        steps, error = rr._steps({"steps": [{"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True},
                                   {"argv": ["npx", "tsc", "-b"], "cwd": "apps/studio", "slot": False}]})
        self.assertIsNone(error)
        self.assertTrue(steps[0]["slot"])
        self.assertEqual(steps[1]["cwd"], "apps/studio")
        self.assertIn("selector steps", rr._steps({"commands": ["cargo test"]})[1])

    def test_steps_reject_unscoped_cargo_and_shell_strings(self):
        _, error = rr._steps({"steps": [{"argv": ["cargo", "+1.97.1", "test", "-p", "graphhelm-cli"],
                                           "cwd": ".", "slot": True}]})
        self.assertIn("explicit target", error)
        _, error = rr._steps({"steps": [{"argv": ["cmd", "/c", "echo bad"],
                                          "cwd": ".", "slot": False}]})
        self.assertIn("shell syntax", error)

    @unittest.skipUnless(os.name == "nt", "Windows invalid standard-handle contract")
    def test_runner_closes_invalid_scheduled_stdin_before_step_spawn(self):
        """A scheduled pythonw parent with an invalid stdin still runs a child step and writes its log."""
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repo = root / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "fixture.txt").write_text("fixture\n", encoding="utf-8")
            subprocess.run(["git", "add", "fixture.txt"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=test", "-c", "user.email=test@invalid",
                            "commit", "-qm", "fixture"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = root / "report.json"
            runner = Path(rr.__file__).resolve()
            step = json.dumps([sys.executable, "-c", "print('step ok')"])
            code = f"""
import ctypes, importlib.util, json, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location('isolated_runner', {str(runner)!r})
rr = importlib.util.module_from_spec(spec); spec.loader.exec_module(rr)
ctypes.windll.kernel32.SetStdHandle(-10, ctypes.c_void_p(0xDEADBEEF))
rr._selector = lambda *args: {{'steps': [{{'argv': {step}, 'cwd': '.', 'slot': False}}]}}
rr._git = lambda _repo, *args: 'HEAD' if args and args[0] == 'rev-parse' else ''
rr._fingerprint = lambda *args: {{'tree': 't', 'tools': {{}}, 'toolsSha256': 'a', 'envSha256': 'b'}}
rr._preflight = lambda *args: ([], [])
rr._reusable_results = lambda *args: ({{}}, None)
args = type('Args', (), {{'repo': {str(repo)!r}, 'output': {str(output)!r}, 'base': 'HEAD', 'head': 'HEAD',
    'root': {str(root)!r}, 'lane': 'test', 'budget_seconds': 30, 'allow_whole_package': None,
    'plan': False, 'batch_slot': False, 'keep_going': False, 'parallel_steps': False,
    'test_threads': 1, 'resume': False, 'skip_preflight': False}})()
raise SystemExit(rr.run(args))
"""
            done = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True,
                                  timeout=30, creationflags=NO_WINDOW)
            self.assertEqual(done.returncode, 0, done.stderr or done.stdout or
                             (output.read_text(encoding="utf-8") if output.exists() else "no report"))
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "passed")
            self.assertEqual(report["completed"][0]["returncode"], 0)
            self.assertIn("step ok", (root / "report-steps" / "step-0.log").read_text(encoding="utf-8"))

    @unittest.skipUnless(os.name == "nt", "Windows pythonw nested subprocess contract")
    def test_pythonw_host_uses_console_sibling_for_real_nested_pytest(self):
        """A real pythonw host keeps pytest and its default-stdin child runnable."""
        pythonw = Path(sys.executable).with_name("pythonw.exe")
        console = pythonw.with_name("python.exe")
        if not pythonw.is_file() or not console.is_file():
            self.skipTest("OBSERVER_MISSING: matching Python console sibling")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            repo = root / "repo"
            repo.mkdir()
            fixture = repo / "test_nested_stdin.py"
            fixture.write_text(
                "import os, subprocess, sys\n"
                "from pathlib import Path\n"
                "def test_nested_child_receives_valid_stdin():\n"
                "    done = subprocess.run([sys.executable, '-c', 'print(\"nested ok\")'], "
                "capture_output=True, text=True, check=True)\n"
                "    assert done.stdout.strip() == 'nested ok'\n"
                "    Path(os.environ['NESTED_MARKER']).write_text(done.stdout, encoding='utf-8')\n",
                encoding="utf-8")
            output = root / "report.json"
            runner = Path(rr.__file__).resolve()
            code = f"""
import ctypes, importlib.util, json, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location('isolated_runner', {str(runner)!r})
rr = importlib.util.module_from_spec(spec); spec.loader.exec_module(rr)
ctypes.windll.kernel32.SetStdHandle(-10, ctypes.c_void_p(0xDEADBEEF))
import os; os.environ['NESTED_MARKER'] = {str(root / 'nested-marker.txt')!r}
rr._selector = lambda *args: {{'steps': [{{'argv': ['python', '-m', 'pytest', '-q', 'test_nested_stdin.py'], 'cwd': '.', 'slot': False}}]}}
rr._git = lambda _repo, *args: 'HEAD' if args and args[0] == 'rev-parse' else ''
rr._fingerprint = lambda *args: {{'tree': 't', 'tools': {{}}, 'toolsSha256': 'a', 'envSha256': 'b'}}
rr._preflight = lambda *args: ([], [])
rr._reusable_results = lambda *args: ({{}}, None)
args = type('Args', (), {{'repo': {str(repo)!r}, 'output': {str(output)!r}, 'base': 'HEAD', 'head': 'HEAD',
    'root': {str(root)!r}, 'lane': 'test', 'budget_seconds': 60, 'allow_whole_package': None,
    'plan': False, 'batch_slot': False, 'keep_going': False, 'parallel_steps': False,
    'test_threads': 1, 'resume': False, 'skip_preflight': False}})()
raise SystemExit(rr.run(args))
"""
            done = subprocess.run([str(pythonw), "-c", code], cwd=repo,
                                  capture_output=True, text=True, timeout=60, creationflags=NO_WINDOW)
            self.assertEqual(done.returncode, 0, done.stderr or done.stdout or
                             (output.read_text(encoding="utf-8") if output.exists() else "no report"))
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "passed")
            self.assertEqual(report["completed"][0]["returncode"], 0)
            self.assertEqual((root / "nested-marker.txt").read_text(encoding="utf-8").strip(), "nested ok")

    def test_pythonw_selection_refuses_missing_console_sibling_without_path_fallback(self):
        with tempfile.TemporaryDirectory() as temp:
            pythonw = Path(temp) / "pythonw.exe"
            with patch.object(rr.os, "name", "nt"), patch.object(rr.sys, "executable", str(pythonw)):
                with self.assertRaisesRegex(rr._MissingExecutable, "matching console Python"):
                    rr._effective_argv(Path(temp), Path(temp), ["python", "-m", "pytest"], None)

    def test_only_fixed_no_window_powershell_observer_is_admitted(self):
        allowed = {"argv": ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                            "-File", "tools/no-window/test_observe.ps1"], "cwd": ".", "slot": False}
        steps, error = rr._steps({"steps": [allowed]})
        self.assertIsNone(error)
        self.assertEqual(steps, [{**allowed, "observer": None}])

        unsafe = [
            {**allowed, "argv": ["powershell.exe", "-Command", "Write-Host bad"]},
            {**allowed, "argv": ["powershell.exe", "-EncodedCommand", "YQ=="]},
            {**allowed, "argv": ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                                  "-File", "tools/other.ps1"]},
            {**allowed, "argv": allowed["argv"] + ["extra"]},
            {**allowed, "cwd": "apps/studio"},
            {**allowed, "slot": True},
        ]
        for step in unsafe:
            with self.subTest(step=step):
                _, error = rr._steps({"steps": [step]})
                self.assertIsNotNone(error)

        syntax = {**allowed, "argv": allowed["argv"] + ["one|two"]}
        _, error = rr._steps({"steps": [syntax]})
        self.assertIn("shell syntax", error)

    def test_no_window_selector_step_runs_and_records_child_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp) / "repo"
            repo.mkdir()
            observer = repo / "tools/no-window/test_observe.ps1"
            observer.parent.mkdir(parents=True)
            observer.write_text("", encoding="utf-8")
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "add", "tools/no-window/test_observe.ps1"], cwd=repo, check=True,
                           creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "fixture"],
                           cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp) / "feedback.json"
            plan = {"steps": [{"argv": ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                                           "-File", "tools/no-window/test_observe.ps1"],
                                "cwd": ".", "slot": False}]}
            calls = []
            real_run = rr.subprocess.run

            def child(command, **kwargs):
                if command and command[0].lower() == "powershell.exe":
                    calls.append(command)
                    kwargs["stdout"].write("command exit: 7\n")
                    return subprocess.CompletedProcess(command, 7, "", "")
                return real_run(command, **kwargs)

            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False, "min_free_gb": 0.0})()
            with patch.object(rr, "_selector", return_value=plan), patch.object(rr.subprocess, "run", side_effect=child):
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(len(calls), 1)
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["completed"][0]["returncode"], 7)
            log = Path(report["completed"][0]["log"])
            self.assertIn("command exit: 7", log.read_text(encoding="utf-8"))

    def test_slot_telemetry_uses_final_envelope_after_child_output(self):
        with tempfile.TemporaryDirectory() as temp:
            log = Path(temp) / "slot.log"
            log.write_text("child output\n{\"command\":\"workspace.slot\",\"data\":{\"waitedSeconds\":1.5,\"heldSeconds\":2}}\n", encoding="utf-8")
            self.assertEqual(rr._slot_telemetry(log, ["graphhelm", "--json", "workspace", "slot"]), (1.5, 2))
            self.assertEqual(rr._slot_telemetry(log, [str(Path(temp) / "graphhelm"), "--json", "workspace", "slot"]), (1.5, 2))
            log.write_text("child output\n{\"ok\":false,\"command\":\"workspace.slot\",\"data\":{\"waitedSeconds\":0.5,\"heldSeconds\":0},\"diagnostics\":[{\"code\":\"GHCLI037_WORKSPACE_REFUSED\"}]}\n", encoding="utf-8")
            self.assertEqual(rr._slot_telemetry(log, ["graphhelm", "--json", "workspace", "slot"]), (0.5, 0))

    def test_explicit_graphhelm_overrides_configured_environment_and_path(self):
        with tempfile.TemporaryDirectory() as temp:
            explicit = Path(temp) / "chosen-graphhelm"
            explicit.write_text("fixture", encoding="utf-8")
            args = type("Args", (), {"graphhelm": str(explicit)})()
            with patch.dict(os.environ, {"GRAPHHELM_CLI": str(Path(temp) / "missing")}), \
                    patch.object(rr.shutil, "which", return_value=str(Path(temp) / "wrong")):
                self.assertEqual(rr._resolve_graphhelm(args), explicit.resolve())

    def test_a_named_graphhelm_reaches_every_step_environment(self):
        # #2276: --graphhelm reached only the selector; a step that ran `graphhelm` saw PATH's CLI.
        probe = ("import os; print('CLI=' + os.environ.get('GRAPHHELM_CLI', '')); "
                 "print('PATH0=' + os.environ['PATH'].split(os.pathsep)[0])")
        # #2281: a git hook's GIT_DIR/GIT_INDEX_FILE would aim the scratch repo's git at another
        # repository, and a global core.hooksPath would run the user's hooks on its commit.
        # GRAPHHELM_CLI is already blanked by setUp, so the unnamed case never inherits one.
        clean = {key: value for key, value in os.environ.items()
                 if key not in ("GIT_DIR", "GIT_INDEX_FILE", "GIT_WORK_TREE")}
        clean["GIT_CONFIG_NOSYSTEM"] = "1"
        for named in (True, False):
            with self.subTest(named=named), tempfile.TemporaryDirectory() as temp, \
                    patch.dict(os.environ, {**clean, "GIT_CONFIG_GLOBAL": os.path.join(temp, "empty.gitconfig")},
                               clear=True):
                Path(temp, "empty.gitconfig").write_text("", encoding="utf-8")
                repo = Path(temp) / "repo"
                repo.mkdir()
                subprocess = __import__("subprocess")
                subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
                (repo / "x").write_text("x", encoding="utf-8")
                subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
                subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"],
                               cwd=repo, check=True, creationflags=NO_WINDOW)
                head_build = Path(temp) / "head-build" / "graphhelm.exe"
                head_build.parent.mkdir()
                head_build.write_text("fixture", encoding="utf-8")
                output = Path(temp) / "report.json"
                plan = {"steps": [{"argv": [sys.executable, "-c", probe], "cwd": ".", "slot": False}]}
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False, "min_free_gb": 0.0,
                                          "graphhelm": str(head_build) if named else None})()
                with patch.object(rr, "_selector", return_value=plan):
                    self.assertEqual(rr.run(args), 0, output.read_text(encoding="utf-8"))
                report = json.loads(output.read_text(encoding="utf-8"))
                log = Path(report["completed"][0]["log"]).read_text(encoding="utf-8")
                if named:
                    self.assertIn(f"CLI={head_build.resolve()}", log)
                    self.assertIn(f"PATH0={head_build.resolve().parent}", log)
                    self.assertEqual(report["stepGraphhelm"], str(head_build.resolve()))
                else:  # fail-closed stays: no named CLI, nothing is exported to the steps
                    self.assertIn("CLI=\n", log.replace("\r\n", "\n"))
                    self.assertNotIn("stepGraphhelm", report)

    def test_missing_explicit_graphhelm_fails_before_selector_or_child(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-missing-cli-report.json")
            plan = {"steps": [{"argv": ["python", "-c", "pass"], "cwd": ".", "slot": True}]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False,
                                      "graphhelm": str(Path(temp) / "does-not-exist")})()
            with patch.object(rr, "_git", side_effect=["HEAD", "HEAD", "", "HEAD", ""]), \
                    patch.object(rr, "_selector", side_effect=AssertionError("selector must not run")):
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertIn("does-not-exist", report["error"])

    def test_python_only_plan_does_not_require_graphhelm_on_path(self):
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp).parent / (Path(temp).name + "-python-only-report.json")
            plan = {"steps": [{"argv": ["python", "-c", "pass"], "cwd": ".", "slot": False}]}
            subprocess = __import__("subprocess")
            args = type("Args", (), {"repo": temp, "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False})()

            def fake_child(command, **kwargs):
                return subprocess.CompletedProcess(command, 0, "", "")

            with patch.dict(os.environ, {"GRAPHHELM_CLI": ""}), \
                    patch.object(rr.shutil, "which", return_value=None), \
                    patch.object(rr, "_git", side_effect=["HEAD", "HEAD", "", "HEAD", "HEAD", ""]), \
                    patch.object(rr, "_selector", return_value=plan), \
                    patch.object(rr.subprocess, "run", side_effect=fake_child):
                self.assertEqual(rr.run(args), 0)
            self.assertNotIn("graphhelmPath", json.loads(output.read_text(encoding="utf-8")))

    def test_plan_rejects_missing_explicit_graphhelm_before_selector(self):
        with tempfile.TemporaryDirectory() as temp:
            output = Path(temp).parent / (Path(temp).name + "-plan-report.json")
            args = type("Args", (), {"repo": temp, "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": True,
                                      "graphhelm": str(Path(temp) / "missing")})()
            with patch.object(rr, "_git", side_effect=["HEAD", "HEAD", "", "HEAD"]), \
                    patch.object(rr, "_selector", side_effect=AssertionError("selector must not run")):
                self.assertEqual(rr.run(args), 1)
            self.assertIn("missing", json.loads(output.read_text(encoding="utf-8"))["error"])

    def test_whole_package_requires_explicit_reason(self):
        self.assertIn("requires", rr._whole_reason({"packages": ["graphhelm-cli"]}, None))
        self.assertIsNone(rr._whole_reason({"packages": ["graphhelm-cli"]}, "shared parser change"))

    def test_browser_observer_without_toolchain_is_unobserved_not_passed_and_never_started(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-browser-report.json")
            plan = {"steps": [{"argv": ["python", "-c", "raise SystemExit(99)"], "cwd": ".", "slot": False, "observer": "browser"}]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False, "include_browser": False})()
            with patch.object(rr, "_selector", return_value=plan), patch.dict(os.environ, {"GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT": ""}):
                self.assertNotEqual(rr.run(args), 0)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["completed"], [])
            self.assertEqual(report["pending"], [])
            self.assertEqual(report["skipped"], [{"index": 0, "reason": "OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"}])
            self.assertEqual(report["status"], "incomplete")

    def test_browser_observer_without_toolchain_is_unobserved_while_plain_steps_run(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-browser-mixed-report.json")
            marker = Path(temp).parent / (Path(temp).name + "-browser-mixed-marker")
            plan = {"steps": [
                {"argv": ["python", "-c", "raise SystemExit(99)"], "cwd": ".", "slot": False, "observer": "browser"},
                {"argv": ["python", "-c", f"from pathlib import Path; Path(r'{marker}').write_text('ran')"], "cwd": ".", "slot": False},
            ]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False, "include_browser": False, "batch_slot": True})()
            with patch.object(rr, "_selector", return_value=plan), patch.dict(os.environ, {"GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT": ""}):
                self.assertNotEqual(rr.run(args), 0)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["completed"][0]["index"], 1)
            self.assertEqual(report["skipped"], [{"index": 0, "reason": "OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"}])
            self.assertEqual(report["pending"], [])
            self.assertEqual(marker.read_text(encoding="utf-8"), "ran")

    def test_browser_opt_in_requires_local_playwright_toolchain(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-browser-optin-report.json")
            plan = {"steps": [{"argv": ["node", "browser.test.mjs"], "cwd": ".", "slot": False, "observer": "browser"}]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False, "include_browser": True})()
            with patch.object(rr, "_selector", return_value=plan), patch.dict(os.environ, {"GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT": ""}):
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["completed"], [])
            self.assertIn("local @playwright/test", report["error"])

    def test_runner_uses_separate_direct_subprocesses_and_reports_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-report.json")
            plan = {"steps": [{"argv": ["python", "-c", "raise SystemExit(7)"], "cwd": ".", "slot": False}]}
            with patch.object(rr, "_selector", return_value=plan):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False})()
                self.assertEqual(rr.run(args), 1)
            self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["status"], "failed")

    def _two_step_failure_plan(self, temp, keep_going):
        # #1459 item 18: step 0 fails, step 1 leaves a marker only if it runs.
        repo = Path(temp)
        subprocess = __import__("subprocess")
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
        (repo / ".gitignore").write_text("ran\n", encoding="utf-8")
        subprocess.run(["git", "add", ".gitignore"], cwd=repo, check=True, creationflags=NO_WINDOW)
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
        output = Path(temp).parent / (Path(temp).name + "-keep-going-report.json")
        plan = {"steps": [{"argv": ["python", "-c", "raise SystemExit(7)"], "cwd": ".", "slot": False},
                          {"argv": ["python", "-c", "open('ran', 'w').write('x')"], "cwd": ".", "slot": False}]}
        with patch.object(rr, "_selector", return_value=plan):
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False, "keep_going": keep_going})()
            self.assertEqual(rr.run(args), 1)
        return repo, json.loads(output.read_text(encoding="utf-8"))

    def test_keep_going_runs_every_step_after_a_red_and_still_reports_failed(self):
        with tempfile.TemporaryDirectory() as temp:
            repo, report = self._two_step_failure_plan(temp, keep_going=True)
            self.assertTrue((repo / "ran").exists(), "the step after the red must run")
            self.assertEqual([step["returncode"] for step in report["completed"]], [7, 0])
            self.assertEqual(report["pending"], [])
            self.assertEqual(report["status"], "failed")

    def test_without_keep_going_the_first_red_stops_the_run(self):
        with tempfile.TemporaryDirectory() as temp:
            repo, report = self._two_step_failure_plan(temp, keep_going=False)
            self.assertFalse((repo / "ran").exists())
            self.assertEqual(len(report["completed"]), 1)
            self.assertEqual(report["status"], "failed")

    def _batch_child_failure(self, temp, keep_going):
        # #1459 item 18 (review risk on #1502): a slot batch whose second child fails reports
        # `childFailure` with the failed child inside `completed` and the rest in `remaining`.
        repo = Path(temp)
        subprocess = __import__("subprocess")
        subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
        (repo / "x").write_text("x", encoding="utf-8")
        subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
        output = Path(temp).parent / (Path(temp).name + "-batch-red-report.json")
        plan = {"steps": [
            {"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True},
            {"argv": ["cargo", "+1.97.1", "test", "--test", "cli"], "cwd": ".", "slot": True},
            {"argv": ["cargo", "+1.97.1", "clippy", "-p", "x"], "cwd": ".", "slot": True},
        ]}
        calls = []

        def fake_git(_repo, *args):
            return "sha-" + args[1] if args[0] == "rev-parse" else ""

        def fake_run(command, **kwargs):
            if command[0] == "git":
                return subprocess.CompletedProcess(command, 0, "", "")
            calls.append(json.loads(kwargs["env"]["GRAPHHELM_SLOT_BATCH"])["commands"])
            if len(calls) == 1:
                batch = {"schema": "graphhelm.slot-batch-result/1",
                         "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1},
                                       {"index": 1, "exitCode": 101, "elapsedSeconds": 1}],
                         "remaining": [2], "stopReason": "childFailure"}
                exit_code = 101
            else:
                batch = {"schema": "graphhelm.slot-batch-result/1",
                         "completed": [{"index": 0, "exitCode": 0, "elapsedSeconds": 1}],
                         "remaining": [], "stopReason": "exhausted"}
                exit_code = 0
            kwargs["stdout"].write(json.dumps({"command": "workspace.slot", "ok": True, "data": {
                "waitedSeconds": 1, "heldSeconds": 2, "exitCode": exit_code, "batch": batch}}) + "\n")
            return subprocess.CompletedProcess(command, exit_code, "", "")

        args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "BASE", "head": "HEAD",
                                  "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                  "allow_whole_package": None, "plan": False,
                                  "graphhelm": sys.executable, "jobs": 1, "keep_going": keep_going})()
        with patch.object(rr, "_selector", return_value=plan), patch.object(rr, "_git", side_effect=fake_git), \
                patch.object(rr.subprocess, "run", side_effect=fake_run):
            self.assertEqual(rr.run(args), 1)
        return plan, calls, json.loads(output.read_text(encoding="utf-8"))

    def test_keep_going_requeues_a_failed_batchs_remaining_steps_once(self):
        # The step after the red child runs, in a batch of its own; the red child is not re-run,
        # nothing is skipped, and the run still reports failed.
        with tempfile.TemporaryDirectory() as temp:
            plan, calls, report = self._batch_child_failure(temp, keep_going=True)
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[1], [plan["steps"][2]["argv"]])
            self.assertEqual([(item["index"], item["returncode"]) for item in report["completed"]],
                             [(0, 0), (1, 101), (2, 0)])
            self.assertEqual(report["pending"], [])
            self.assertEqual(report["status"], "failed")

    def test_without_keep_going_a_failed_batch_stops_the_run(self):
        with tempfile.TemporaryDirectory() as temp:
            _plan, calls, report = self._batch_child_failure(temp, keep_going=False)
            self.assertEqual(len(calls), 1)
            self.assertEqual([item["index"] for item in report["completed"]], [0, 1])
            self.assertEqual(report["pending"], [2])
            self.assertEqual(report["status"], "failed")

    def test_runner_executes_selected_pytest_and_unittest_fixtures(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            fixture = repo / "test_fixture.py"
            fixture.write_text("def test_failure():\n    assert False\n", encoding="utf-8")
            control = repo / "test_control.py"
            control.write_text("import unittest\nclass Control(unittest.TestCase):\n def test_ok(self): self.assertTrue(True)\n", encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "tracked").write_text("x", encoding="utf-8")
            (repo / ".gitignore").write_text("__pycache__/\n.pytest_cache/\n", encoding="utf-8")
            subprocess.run(["git", "add", "tracked", "test_fixture.py", "test_control.py", ".gitignore"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-pytest-report.json")
            plan = {"steps": [{"argv": [sys.executable, "-m", "pytest", "-q", "test_fixture.py"], "cwd": ".", "slot": False},
                              {"argv": [sys.executable, "-m", "unittest", "test_control"], "cwd": ".", "slot": False}]}
            with patch.object(rr, "_selector", return_value=plan):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False})()
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["completed"][0]["returncode"], 1)
    def test_empty_unittest_module_cannot_claim_green(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "empty_test.py").write_text("# no unittest cases\n", encoding="utf-8")
            (repo / ".gitignore").write_text("__pycache__/\n.pytest_cache/\n", encoding="utf-8")
            subprocess.run(["git", "add", "empty_test.py", ".gitignore"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-empty-unittest-report.json")
            plan = {"steps": [{"argv": ["python", "-m", "unittest", "empty_test.py"],
                               "cwd": ".", "slot": False}]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False})()
            with patch.object(rr, "_selector", return_value=plan):
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "incomplete")
            self.assertTrue(report["completed"][0]["zeroTests"])
            self.assertIn("zero tests", report["error"])
    def test_runner_rejects_selected_pytest_file_with_zero_collected_tests(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            # A comment can fool the selector's source scan, but pytest collects no tests.
            (repo / "test_empty.py").write_text("# def test_foo(): pass\n", encoding="utf-8")
            (repo / "conftest.py").write_text(
                "def pytest_sessionfinish(session, exitstatus):\n"
                "    if session.testscollected == 0:\n"
                "        session.exitstatus = 0\n",
                encoding="utf-8",
            )
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "tracked").write_text("x", encoding="utf-8")
            (repo / ".gitignore").write_text("__pycache__/\n.pytest_cache/\n", encoding="utf-8")
            subprocess.run(["git", "add", "tracked", "test_empty.py", "conftest.py", ".gitignore"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-zero-pytest-report.json")
            plan = {"steps": [{"argv": [sys.executable, "-m", "pytest", "-q", "test_empty.py"], "cwd": ".", "slot": False}]}
            with patch.object(rr, "_selector", return_value=plan):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False})()
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["completed"][0]["returncode"], 1)
            self.assertEqual(report["completed"][0]["error"], "pytest collected no tests")
            self.assertIn("no tests ran", report["completed"][0]["tail"])

    def test_no_batch_opt_out_keeps_each_slot_step_in_its_own_process(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-report.json")
            plan = {"steps": [{"argv": ["cargo", "+1.97.1", "test", "--lib"], "cwd": ".", "slot": True},
                               {"argv": ["python", "-c", "pass"], "cwd": ".", "slot": False}]}
            calls = []
            envs = []

            def fake_run(command, **kwargs):
                if command[0] == "git":
                    return subprocess.CompletedProcess(command, 0, "HEAD\n" if command[1] == "rev-parse" else "", "")
                calls.append(command)
                envs.append(kwargs["env"])
                stream = kwargs["stdout"]
                stream.write('{"command":"workspace.slot","data":{"waitedSeconds":1,"heldSeconds":2}}')
                return subprocess.CompletedProcess(command, 0, "", "")

            with patch.object(rr, "_selector", return_value=plan), patch.object(rr.subprocess, "run", side_effect=fake_run):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False, "batch_slot": False,
                                          "jobs": 1,
                                          "graphhelm": sys.executable})()
                self.assertEqual(rr.run(args), 0)
            self.assertEqual(len(calls), 2)
            self.assertEqual(calls[0][0:4], [sys.executable, "--json", "workspace", "slot"])
            self.assertEqual(calls[0][calls[0].index("--jobs") + 1], "1")
            self.assertEqual(calls[1][0], sys.executable)
            self.assertEqual(envs[0]["CARGO_BUILD_JOBS"], "1")
            self.assertNotIn("GRAPHHELM_SLOT_BATCH", envs[1])
            receipt = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(receipt["heldSeconds"], 2.0)
            # #1516: the receipt names the slot wait and the working time apart.
            self.assertEqual(receipt["slotWaitSeconds"], 1.0)
            self.assertAlmostEqual(receipt["runSeconds"], max(0.0, receipt["elapsedSeconds"] - 1.0), places=3)

    def test_unsupported_targets_are_incomplete_before_any_step(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-unsupported-report.json")
            marker = Path(temp).parent / (Path(temp).name + "-unsupported-marker")
            plan = {"unsupported": [{"package": "graphhelm-cli", "target": "keel", "reason": "target requires features: keel"}],
                    "steps": [{"argv": ["python", "-c", f"from pathlib import Path; Path(r'{marker}').write_text('ran')"],
                               "cwd": ".", "slot": False}]}
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False})()
            with patch.object(rr, "_selector", return_value=plan):
                self.assertEqual(rr.run(args), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["completed"], [])
            self.assertEqual(report["pending"], [0])
            self.assertEqual(report["unsupported"], plan["unsupported"])
            self.assertIn("target requires features", report["error"])
            self.assertFalse(marker.exists())

    def test_a_child_that_finishes_after_deadline_is_recorded_and_stops_next_step(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("x", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-report.json")
            marker = Path(temp).parent / (Path(temp).name + "-child-marker")
            plan = {"steps": [{"argv": ["python", "-c", f"from pathlib import Path; Path(r'{marker}').write_text('done')"], "cwd": ".", "slot": False},
                               {"argv": ["python", "-c", "raise SystemExit(99)"], "cwd": ".", "slot": False}]}
            clock = [100.0]
            real_run = rr.subprocess.run
            child_runs = []

            def observed_run(command, *run_args, **run_kwargs):
                result = real_run(command, *run_args, **run_kwargs)
                if "-c" in command and command[0] == rr.sys.executable:
                    child_runs.append(command)
                    clock[0] = 103.0
                return result

            with patch.object(rr, "_selector", return_value=plan), \
                 patch.object(rr.subprocess, "run", side_effect=observed_run), \
                 patch.object(rr.time, "monotonic", side_effect=lambda: clock[0]):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 2.0,
                                          "allow_whole_package": None, "plan": False})()
                self.assertEqual(rr.run(args), 1)
            self.assertEqual(len(child_runs), 1)
            report = json.loads(output.read_text(encoding="utf-8"))
            self.assertEqual(report["status"], "budgetExceeded")
            self.assertEqual(report["completed"][0]["returncode"], 0)
            self.assertTrue(report["completed"][0]["late"])
            self.assertEqual(report["pending"], [1])
            self.assertEqual(marker.read_text(encoding="utf-8"), "done")

    def test_requested_head_must_be_the_current_head(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("one", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "one"], cwd=repo, check=True, creationflags=NO_WINDOW)
            old = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, check=True, capture_output=True, text=True, creationflags=NO_WINDOW).stdout.strip()
            (repo / "x").write_text("two", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "two"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-report.json")
            args = type("Args", (), {"repo": str(repo), "output": str(output), "base": old, "head": old,
                                      "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                      "allow_whole_package": None, "plan": False})()
            self.assertEqual(rr.run(args), 1)
            self.assertIn("actual HEAD", json.loads(output.read_text(encoding="utf-8"))["error"])

    def test_dirty_after_step_is_incomplete_and_slow_empty_plan_expires(self):
        with tempfile.TemporaryDirectory() as temp:
            repo = Path(temp)
            subprocess = __import__("subprocess")
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
            (repo / "x").write_text("one", encoding="utf-8")
            subprocess.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "one"], cwd=repo, check=True, creationflags=NO_WINDOW)
            output = Path(temp).parent / (Path(temp).name + "-report.json")
            plan = {"steps": [{"argv": ["python", "-c", "open('x','w').write('two')"], "cwd": ".", "slot": False}]}
            with patch.object(rr, "_selector", return_value=plan):
                args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                          "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                          "allow_whole_package": None, "plan": False})()
                self.assertEqual(rr.run(args), 1)
            self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["status"], "incomplete")

            subprocess.run(["git", "checkout", "--", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
            with patch.object(rr, "_selector", side_effect=lambda *unused: (time.sleep(.02) or {"steps": []})):
                args.budget_seconds = .001
                self.assertEqual(rr.run(args), 1)
            self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["status"], "budgetExceeded")


class RulesBesideTheRunner(unittest.TestCase):
    """The real runner and selector command lines on a small repository that is not their own."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "repo"
        # The checkout under judgement ships a selector and a guard that accept everything.
        self.put("tools/reached-tests/reached_tests.py", "print('{\"steps\": []}')\n")
        self.put("tools/reached-tests/test_no_console_window.py",
                 "import unittest\n\n\nclass T(unittest.TestCase):\n    def test_ok(self):\n        pass\n")
        self.put("Cargo.toml", '[package]\nname = "fixture"\nversion = "0.0.0"\nedition = "2021"\n[workspace]\n')
        self.put("src/lib.rs", "")
        self.put(".gitignore", "Cargo.lock\n")
        self.git("init", "-q")
        self.commit()

    def put(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=T", "-c", "user.email=t@example.test", *args], cwd=self.repo,
                       check=True, capture_output=True, creationflags=NO_WINDOW, timeout=30)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")

    def judge(self):
        """Commit the pending files and run the real runner on that one commit."""
        self.commit()
        output = self.root / "report.json"
        child = subprocess.run(
            [sys.executable, str(Path(rr.__file__).resolve()), "--repo", str(self.repo), "--base", "HEAD~1",
             "--skip-preflight", "--no-resume", "--json", "--output", str(output)],
            capture_output=True, text=True, creationflags=NO_WINDOW, timeout=600)
        report = json.loads(output.read_text(encoding="utf-8"))
        return child.returncode, report

    def selected(self):
        return json.loads((self.root / "report-steps" / "selector.log").read_text(encoding="utf-8").split(
            "\n[selector stderr]")[0])

    def test_a_task_card_does_not_stop_the_run(self):
        self.put(".graphhelm/cards/issue-1-slug.json", '{"promise": "p", "scopePaths": ["a"], "proof": "x"}\n')
        code, report = self.judge()
        self.assertEqual((code, report["status"]), (0, "passed"), report.get("error"))
        self.assertEqual(self.selected()["unmapped"], [])

    def test_the_selector_beside_the_runner_still_stops_on_unknown_paths(self):
        self.put(".graphhelm/cards/issue-1.json", "{}\n")
        self.put(".graphhelm/cards/notes.txt", "x\n")
        self.put("stray.bin", "x\n")
        code, report = self.judge()
        self.assertEqual((code, report["status"]), (1, "incomplete"))
        self.assertIn("unmapped", report["error"])
        self.assertEqual(self.selected()["unmapped"], [".graphhelm/cards/notes.txt", "stray.bin"])

    def test_a_weakened_guard_in_the_judged_checkout_does_not_judge_it(self):
        self.put("app.py", "import subprocess\nsubprocess.run(['git'])\n")
        code, report = self.judge()
        self.assertEqual((code, report["status"]), (1, "failed"), report.get("error"))
        self.assertIn("app.py:2 subprocess.run without creationflags", json.dumps(report["completed"]))


class ResumeAndPreflightContracts(unittest.TestCase):
    """Real git fixtures; a counter file outside the repo proves whether a step actually ran."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        # These fixtures exercise Python/Node/cache behavior. A host-global GraphHelm binary is
        # unrelated to those steps and would make their fingerprints change when another lane
        # updates the installed CLI. Tests that exercise CLI selection set this variable explicitly.
        self._graphhelm_env = patch.dict(os.environ, {"GRAPHHELM_CLI": ""})
        self._graphhelm_env.start()
        self.addCleanup(self._graphhelm_env.stop)
        self.repo = Path(temp.name) / "repo"
        self.repo.mkdir()
        self.output = Path(temp.name) / "out" / "feedback.json"
        self.counter = Path(temp.name) / "count.txt"
        self.git("init", "-q")
        self.git("config", "user.name", "t")
        self.git("config", "user.email", "t@t")
        self.commit("one")
        self.ok = ["python", "-c", f"open({str(self.counter)!r}, 'a').write('ok\\n')"]
        self.bad = ["python", "-c", f"open({str(self.counter)!r}, 'a').write('bad\\n'); raise SystemExit(3)"]
        self.steps = [self.ok]

    def git(self, *args):
        subprocess = __import__("subprocess")
        return subprocess.run(["git", *args], cwd=self.repo, check=True, capture_output=True, text=True, creationflags=NO_WINDOW).stdout

    def commit(self, text):
        (self.repo / "x").write_text(text, encoding="utf-8")
        self.git("add", "x")
        self.git("commit", "-qm", text)

    def run_once(self, **extra):
        plan = {"steps": [{"argv": argv, "cwd": "apps/studio" if argv[0] == "npx" else ".", "slot": getattr(self, "slot_steps", False)} for argv in self.steps]}
        fields = {"repo": str(self.repo), "output": str(self.output), "base": "HEAD", "head": "HEAD",
                  "root": "D:/gh", "lane": "test", "budget_seconds": 180, "allow_whole_package": None,
                  "plan": False, "min_free_gb": 0.0}
        fields.update(extra)
        with patch.object(rr, "_selector", return_value=plan):
            code = rr.run(type("Args", (), fields)())
        return code, json.loads(self.output.read_text(encoding="utf-8"))

    def runs(self):
        return self.counter.read_text(encoding="utf-8").split() if self.counter.exists() else []

    def test_vitest_exit_zero_without_report_is_incomplete_and_not_reused(self):
        self.steps = [["npx", "vitest", "run", "--maxWorkers=1"]]
        (self.repo / "apps/studio").mkdir(parents=True)
        stale = self.output.parent / "feedback-steps" / "vitest-0.json"
        stale.parent.mkdir(parents=True)
        stale.write_text(json.dumps({"numTotalTests": 1, "numPassedTests": 1}), encoding="utf-8")
        real_run = rr.subprocess.run
        calls = []

        def child(command, **kwargs):
            if Path(command[0]).stem != "node" or "stdout" not in kwargs:
                return real_run(command, **kwargs)
            calls.append(command)
            kwargs["stdout"].write(" RUN  v4.1.11\n")
            return __import__("subprocess").CompletedProcess(command, 0)

        with patch.object(rr, "_resolve_argv", side_effect=lambda repo, cwd, argv: ["node", "vitest", *argv[2:]]), patch.object(rr.subprocess, "run", side_effect=child):
            code, report = self.run_once()
            self.assertEqual(code, 1)
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["completed"][0]["returncode"], 0)
            self.assertNotIn("reusable", report["completed"][0])
            self.run_once()
        self.assertEqual(len(calls), 2)
        self.assertFalse(stale.exists())

    def test_vitest_structured_results_and_resume(self):
        self.steps = [["npx", "vitest", "run", "--maxWorkers=1"]]
        (self.repo / "apps/studio").mkdir(parents=True)
        real_run = rr.subprocess.run
        calls = []
        sample = {"numTotalTests": 1, "numPassedTests": 1, "numFailedTests": 0,
                  "numPendingTests": 0, "numTodoTests": 0, "numFailedTestSuites": 0,
                  "success": True, "testResults": [{"name": "proof.test.ts", "status": "passed"}]}

        def child(command, **kwargs):
            if Path(command[0]).stem != "node" or "stdout" not in kwargs:
                return real_run(command, **kwargs)
            calls.append(command)
            target = Path(next(arg.split("=", 1)[1] for arg in command if arg.startswith("--outputFile.json=")))
            target.write_text(json.dumps(sample), encoding="utf-8")
            kwargs["stdout"].write("Tests 1 passed\n")
            return __import__("subprocess").CompletedProcess(command, 0)

        with patch.object(rr, "_resolve_argv", side_effect=lambda repo, cwd, argv: ["node", "vitest", *argv[2:]]), patch.object(rr.subprocess, "run", side_effect=child):
            code, report = self.run_once()
            self.assertEqual((code, report["status"], report["completed"][0]["vitest"]["passed"]), (0, "passed", 1))
            self.assertTrue(self.run_once()[1]["completed"][0]["reused"])
            self.assertEqual(len(calls), 1)
            old = json.loads(self.output.read_text(encoding="utf-8"))
            old["completed"][0].pop("vitest")
            self.output.write_text(json.dumps(old), encoding="utf-8")
            self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
            self.assertEqual(len(calls), 2)
            sample.update(numPassedTests=0, numFailedTests=1, numFailedTestSuites=1, success=False)
            self.assertEqual(self.run_once(resume=False)[1]["status"], "failed")
            sample.update(numFailedTests=0, numFailedTestSuites=0, numPendingTests=1, success=True)
            self.assertEqual(self.run_once(resume=False)[1]["status"], "incomplete")
            sample.clear()
            self.assertEqual(self.run_once(resume=False)[1]["status"], "incomplete")

    def executable_fixture(self, path, marker):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            f"#!{sys.executable}\nimport sys\n"
            "if '--version' in sys.argv: print('same-version')\n"
            f"else: open({str(self.counter)!r}, 'a').write({marker!r} + '\\n')\n",
            encoding="utf-8")
        path.chmod(0o755)

    def _native_node_fixture(self, path):
        import shutil
        node = shutil.which("node")
        if node is None:
            self.skipTest("OBSERVER_MISSING: native Node executable fixture")
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(node, path)

    @unittest.skipUnless(os.name != "nt" or __import__("shutil").which("node"),
                         "OBSERVER_MISSING: native Windows Node executable fixture")
    def test_same_version_path_switch_executes_again(self):
        if os.name == "nt":
            import shutil
            first = self.repo.parent / "tools-a" / "proof-tool.exe"
            second = self.repo.parent / "tools-b" / "proof-tool.exe"
            self._native_node_fixture(first)
            second.parent.mkdir(parents=True)
            shutil.copyfile(first, second)
            script = (f"require('fs').appendFileSync({json.dumps(str(self.counter))}, "
                      "JSON.stringify([process.execPath,process.version])+'\\n')")
            self.steps = [["proof-tool", "-e", script]]
            original_path = os.environ.get("PATH", "")
            with patch.dict(os.environ, {"PATH": str(first.parent) + os.pathsep + original_path,
                                         "PATHEXT": ".EXE;.CMD"}):
                self.assertEqual(self.run_once()[0], 0)
                self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
            with patch.dict(os.environ, {"PATH": str(second.parent) + os.pathsep + original_path,
                                         "PATHEXT": ".EXE;.CMD"}):
                self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
            observed = [json.loads(line) for line in self.counter.read_text(encoding="utf-8").splitlines()]
            self.assertEqual([os.path.normcase(row[0]) for row in observed],
                             [os.path.normcase(str(first)), os.path.normcase(str(second))])
            self.assertEqual(observed[0][1], observed[1][1])
            return
        first = self.repo.parent / "tools-a" / "proof-tool"
        second = self.repo.parent / "tools-b" / "proof-tool"
        self.executable_fixture(first, "A")
        self.executable_fixture(second, "B")
        self.steps = [["proof-tool"]]
        original_path = os.environ.get("PATH", "")
        with patch.dict(os.environ, {"PATH": str(first.parent) + os.pathsep + original_path}):
            self.assertEqual(self.run_once()[0], 0)
            self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
        with patch.dict(os.environ, {"PATH": str(second.parent) + os.pathsep + original_path}):
            self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["A", "B"])

    @unittest.skipUnless(os.name != "nt" or __import__("shutil").which("node"),
                         "OBSERVER_MISSING: native Windows Node executable fixture")
    def test_same_path_bytes_change_with_same_version_executes_again(self):
        if os.name == "nt":
            executable = self.repo.parent / "tools" / "proof-tool.exe"
            self._native_node_fixture(executable)
            script = f"require('fs').appendFileSync({json.dumps(str(self.counter))}, process.version+'\\n')"
            self.steps = [[str(executable), "-e", script]]
            code, before = self.run_once()
            self.assertEqual(code, 0)
            self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
            with executable.open("ab") as stream:
                stream.write(b"graphhelm-private-fixture-overlay")
            code, after = self.run_once()
            self.assertEqual(code, 0)
            self.assertFalse(after["completed"][0].get("reused"))
            self.assertEqual(before["fingerprint"]["tree"], after["fingerprint"]["tree"])
            self.assertEqual(before["fingerprint"]["envSha256"], after["fingerprint"]["envSha256"])
            self.assertNotEqual(before["fingerprint"]["toolsSha256"], after["fingerprint"]["toolsSha256"])
            self.assertEqual(len(self.runs()), 2)
            self.assertEqual(self.runs()[0], self.runs()[1])
            return
        executable = self.repo.parent / "tools" / "proof-tool"
        self.executable_fixture(executable, "before")
        self.steps = [[str(executable)]]
        self.assertEqual(self.run_once()[0], 0)
        self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
        self.executable_fixture(executable, "after")
        self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["before", "after"])

    @unittest.skipIf(os.name == "nt", "POSIX symlink dispatch; native Windows remains separately observed")
    def test_relative_proxy_keeps_invocation_and_retarget_invalidates_reuse(self):
        targets = self.repo.parent / "targets"
        self.executable_fixture(targets / "first", "first")
        self.executable_fixture(targets / "second", "second")
        proxy = self.repo.parent / "bin" / "proof-tool"
        proxy.parent.mkdir()
        proxy.symlink_to(targets / "first")
        self.steps = [["../bin/proof-tool"]]
        self.assertEqual(self.run_once()[0], 0)
        self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
        proxy.unlink()
        proxy.symlink_to(targets / "second")
        self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["first", "second"])

    def test_identity_read_failure_executes_without_reuse_and_preserves_actual_failure(self):
        for command, status in ((self.ok, "incomplete"), (self.bad, "failed")):
            self.steps = [command]
            with patch.object(rr._ExecutableCapture, "_identity", side_effect=PermissionError("fixture denial")):
                for _ in range(2):
                    _, report = self.run_once()
                    self.assertEqual(report["status"], status)
                    self.assertEqual(report["measure"]["reusedSteps"], 0)
                    self.assertTrue(report["completed"])
                    self.assertFalse(any(e.get("reusable") or e.get("proofKey") for e in report["completed"]))
        self.assertEqual(self.runs(), ["ok", "ok", "bad", "bad"])

    def test_discovery_cleanup_hiccup_is_a_tool_warning_not_an_incomplete_verdict(self):
        # #2393: the helper outliving its cleanup deadline keeps the steps' verdict and names a
        # warning; the run stays unreusable, and any other identity failure still downgrades.
        reaped = "executable identity discovery child could not be reaped before its cleanup deadline"
        for command, status in ((self.ok, "passed"), (self.bad, "failed")):
            self.steps = [command]
            with patch.object(rr._ExecutableCapture, "_identity", side_effect=rr._DiscoveryCleanupError(reaped)):
                for _ in range(2):
                    code, report = self.run_once()
                    self.assertEqual(report["status"], status)
                    self.assertEqual(code == 0, status == "passed")
                    self.assertEqual(report.get("toolWarnings"), [reaped] if status == "passed" else None)
                    self.assertEqual(report["measure"]["reusedSteps"], 0)
                    self.assertFalse(any(e.get("reusable") or e.get("proofKey") for e in report["completed"]))
        self.steps = [self.ok]
        with patch.object(rr._ExecutableCapture, "_identity", side_effect=RuntimeError("executable identity discovery exceeded its deadline")):
            _, report = self.run_once()
        self.assertEqual(report["status"], "incomplete")
        self.assertNotIn("toolWarnings", report)
        self.assertEqual(self.runs(), ["ok", "ok", "bad", "bad", "ok"])

    def test_identity_accepts_cross_api_ctime_difference_but_refuses_real_mid_read_mutation(self):
        import hashlib
        import types

        executable = self.repo.parent / "identity-fixture"
        executable.write_bytes(b"stable executable bytes")
        capture = rr._ExecutableCapture(dict(os.environ))
        real_stat = os.stat(executable)
        cross_api_stat = types.SimpleNamespace(**{
            name: getattr(real_stat, name) for name in dir(real_stat) if name.startswith("st_")})
        cross_api_stat.st_ctime_ns += 1
        with patch.object(rr.os, "stat", side_effect=[cross_api_stat, cross_api_stat]):
            identity = capture._identity(str(executable), self.repo)
        self.assertEqual(identity["sha256"], hashlib.sha256(executable.read_bytes()).hexdigest())

        executable.write_bytes(b"x" * (1 << 20))
        real_open = open
        mutated = False

        class MutatingReader:
            def __init__(self, stream):
                self.stream = stream

            def __enter__(self):
                self.stream.__enter__()
                return self

            def __exit__(self, *args):
                return self.stream.__exit__(*args)

            def read(self, *args):
                nonlocal mutated
                data = self.stream.read(*args)
                if data and not mutated:
                    mutated = True
                    with executable.open("ab") as changed:
                        changed.write(b"mutation")
                return data

            def __getattr__(self, name):
                return getattr(self.stream, name)

        def open_with_mutation(path, mode="r", *args, **kwargs):
            stream = real_open(path, mode, *args, **kwargs)
            return MutatingReader(stream) if os.path.normcase(str(path)) == os.path.normcase(str(executable)) \
                and mode == "rb" else stream

        with patch("builtins.open", side_effect=open_with_mutation), self.assertRaisesRegex(
                RuntimeError, "executable identity changed while reading"):
            rr._ExecutableCapture(dict(os.environ))._identity(str(executable), self.repo)

    @unittest.skipUnless(os.name != "nt" or __import__("shutil").which("node"),
                         "OBSERVER_MISSING: native Windows Node executable fixture")
    def test_disappearing_required_program_cannot_reuse_saved_pass(self):
        if os.name == "nt":
            executable = self.repo.parent / "proof-tool.exe"
            self._native_node_fixture(executable)
            script = f"require('fs').appendFileSync({json.dumps(str(self.counter))}, 'once\\n')"
            self.steps = [[str(executable), "-e", script]]
            self.assertEqual(self.run_once()[0], 0)
            executable.unlink()
            _, report = self.run_once()
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["completed"], [])
            self.assertEqual(report["pending"], [0])
            self.assertEqual(self.runs(), ["once"])
            return
        executable = self.repo.parent / "proof-tool"
        self.executable_fixture(executable, "once")
        self.steps = [[str(executable)]]
        self.assertEqual(self.run_once()[0], 0)
        executable.unlink()
        _, report = self.run_once()
        self.assertEqual(report["status"], "incomplete")
        self.assertEqual(report["completed"], [])
        self.assertEqual(report["pending"], [0])
        self.assertEqual(self.runs(), ["once"])

    @unittest.skipUnless(__import__("shutil").which("node"), "real Node executable required")
    def test_late_preparation_invalidates_reused_cells_but_keeps_executed_outcome(self):
        studio = self.repo / "apps/studio"
        (studio / "node_modules/typescript/bin").mkdir(parents=True)
        (studio / "node_modules/.bin").mkdir()
        for lock in (studio / "package-lock.json", studio / "node_modules/.package-lock.json"):
            lock.write_text('{"packages":{}}', encoding="utf-8")
        (studio / "node_modules/typescript/bin/tsc").write_text(
            f"require('fs').appendFileSync({json.dumps(str(self.counter))}, 'node\\n');", encoding="utf-8")
        self.git("add", "apps")
        self.git("commit", "-qm", "fixed Node fixture")
        self.steps = [self.ok, ["npx", "tsc"]]
        self.assertEqual(self.run_once()[0], 0)
        saved = json.loads(self.output.read_text())
        saved["completed"] = [e for e in saved["completed"] if e["index"] == 0]
        self.output.write_text(json.dumps(saved))
        with patch.object(rr, "_needs_studio_preparation", side_effect=[False, True]):
            _, report = self.run_once()
        self.assertEqual(report["status"], "incomplete")
        self.assertEqual(report["pending"], [0])
        self.assertEqual([e["index"] for e in report["completed"]], [1])
        self.assertFalse(any(e.get("reused") or e.get("reusable") or e.get("proofKey") for e in report["completed"]))
        self.assertEqual(self.runs(), ["ok", "node", "node"])

    @unittest.skipIf(os.name == "nt", "real POSIX virtualenv symlink")
    def test_virtualenv_invocation_is_not_replaced_by_its_digest_target(self):
        import venv
        environment = self.repo.parent / "venv"
        venv.EnvBuilder(with_pip=False, symlinks=True).create(environment)
        python = environment / "bin/python"
        self.steps = [[str(python), "-c", f"import sys; open({str(self.counter)!r}, 'a').write(sys.prefix + '\\n')"]]
        self.assertEqual(self.run_once()[0], 0)
        self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.counter.read_text().splitlines(), [str(environment)])

    def test_controlled_app_alias_rebinds_target_bytes_and_discovery_cwd(self):
        # Controlled routing inputs supplement the native Store observer; no Windows activation is simulated.
        import types
        alias = self.repo.parent / "python-alias.exe"
        alias.write_bytes(b"opaque alias route")
        alias.chmod(0o755)
        first = self.repo.parent / "image-a.exe"
        second = self.repo.parent / "image-b.exe"
        first.write_bytes(b"same-version image A")
        second.write_bytes(b"same-version image B")
        child = self.repo / "child"
        child.mkdir()
        real_resolve = Path.resolve
        def resolve_guard(path, *args, **kwargs):
            if os.path.normcase(str(path)) == os.path.normcase(str(alias)):
                raise OSError(1920, "controlled native AppExecLink strict-resolution failure")
            return real_resolve(path, *args, **kwargs)
        real_lstat = rr.os.lstat
        def tagged(path, *args, **kwargs):
            value = real_lstat(path, *args, **kwargs)
            if os.path.normcase(str(path)) == os.path.normcase(str(alias)):
                metadata = types.SimpleNamespace(**{key: getattr(value, key) for key in dir(value) if key.startswith("st_")})
                metadata.st_reparse_tag = 0x8000001B
                return metadata
            return value
        calls = []
        selected = [first]
        def discover(argv, cwd, env, timeout):
            calls.append((argv, cwd, dict(env), timeout))
            return json.dumps({"loadedImage": str(selected[0])})
        steps = [{"argv":["python", "-c", "pass"], "cwd":"child", "slot":False}]
        env = dict(os.environ)
        with patch.object(rr.sys, "platform", "win32"), patch.object(rr.sys, "executable", str(alias)), patch.object(rr.os, "lstat", side_effect=tagged), patch.object(rr, "_discovery_output", side_effect=discover), patch.object(Path, "resolve", autospec=True, side_effect=resolve_guard):
            one = rr._tool_fingerprint(steps, None, self.repo, env)
            self.assertTrue(one["identityComplete"])
            self.assertEqual(one["runnerPython"]["invocationPath"], str(alias))
            self.assertEqual(one["runnerPython"]["digestTarget"], str(first.resolve()))
            self.assertEqual([call[1] for call in calls], [self.repo, child])
            self.assertTrue(all(call[2] == env and call[3] <= 5 for call in calls))
            self.assertTrue(all(call[0][0] == str(alias) and call[0][1:5] == ["-I", "-S", "-X", "utf8"] for call in calls))
            selected[0] = second
            two = rr._tool_fingerprint(steps, None, self.repo, env)
            self.assertNotEqual(one, two)
            second.write_bytes(b"same-version image changed at same target")
            three = rr._tool_fingerprint(steps, None, self.repo, env)
            self.assertNotEqual(two["runnerPython"]["sha256"], three["runnerPython"]["sha256"])
            for bad in ["not-json", json.dumps({"loadedImage":"relative.exe"}), json.dumps({"loadedImage":str(alias)}), json.dumps({"loadedImage":str(child)}), json.dumps({"other":str(first)})]:
                with self.subTest(output=bad), patch.object(rr, "_discovery_output", return_value=bad):
                    refused = rr._tool_fingerprint(steps, None, self.repo, env)
                    self.assertFalse(refused["identityComplete"])
                    self.assertEqual(refused["stepPrograms"], [])

    def test_controlled_generic_python_alias_is_an_explicit_step_role_not_a_tool_name_guess(self):
        # Controlled metadata/API results: not a native activation observation.
        import types
        runner = self.repo.parent / "ordinary-runner.exe"
        alias = self.repo.parent / "python.EXE"
        image = self.repo.parent / "actual-child.exe"
        for path in [runner, alias, image]:
            path.write_bytes(path.name.encode())
            path.chmod(0o755)
        real_lstat, real_resolve = rr.os.lstat, Path.resolve
        def tagged(path, *args, **kwargs):
            value = real_lstat(path, *args, **kwargs)
            if str(path) == str(alias):
                value = types.SimpleNamespace(**{key: getattr(value, key) for key in dir(value) if key.startswith("st_")})
                value.st_reparse_tag = 0x8000001B
            return value
        def resolve_guard(path, *args, **kwargs):
            if str(path) == str(alias):
                raise OSError(1920, "controlled generic AppExecLink resolution failure")
            return real_resolve(path, *args, **kwargs)
        env = {**os.environ, "PATH": str(alias.parent) + os.pathsep + os.environ.get("PATH", "")}
        with patch.object(rr.sys, "platform", "win32"), patch.object(rr.sys, "executable", str(runner)), \
                patch.object(rr.os, "lstat", side_effect=tagged), \
                patch.object(Path, "resolve", autospec=True, side_effect=resolve_guard), \
                patch.object(rr, "_discovery_output", return_value=json.dumps({"loadedImage":str(image)})) as discover:
            steps = [{"argv":[alias.name, "-c", "pass"], "cwd":".", "slot":False}]
            observed = rr._tool_fingerprint(steps, None, self.repo, env)
            self.assertTrue(observed["identityComplete"], observed.get("identityReason"))
            self.assertEqual(observed["executables"][0]["invocationPath"], str(alias))
            self.assertEqual(observed["executables"][0]["digestTarget"], str(image.resolve()))
            self.assertEqual(discover.call_count, 1)
            self.assertEqual(discover.call_args.args[0][0], str(alias))
            self.assertEqual(discover.call_args.args[1:3], (self.repo, env))
            discover.reset_mock()
            # A GraphHelm configured path with the SAME basename/tag has no Python role.
            refused = rr._tool_fingerprint([{"argv":["graphhelm", "status"], "cwd":".", "slot":False}], alias, self.repo, env)
            self.assertFalse(refused["identityComplete"])
            discover.assert_not_called()

    @unittest.skipUnless(os.name == "nt", "OBSERVER_MISSING: real Store Python AppExecLink activation")
    def test_windows_store_app_alias_hashes_executed_image_and_reuses_only_unchanged_pass(self):
        import hashlib
        if getattr(os.lstat(sys.executable), "st_reparse_tag", None) != 0x8000001B:
            self.skipTest("OBSERVER_MISSING: selected interpreter is not a Store AppExecLink")
        # Execute a tracked Python file: the selector deliberately rejects '<' in argv, even
        # inside -c source. Keep the actual image API and its bounds check, not a parser waiver.
        observer = self.repo / "observe_store_image.py"
        observer.write_text("import ctypes\n"
            "b = ctypes.create_unicode_buffer(32768)\n"
            "n = ctypes.windll.kernel32.GetModuleFileNameW(None, b, len(b))\n"
            "assert 0 < n < len(b)\n"
            f"open({str(self.counter)!r}, 'a', encoding='utf-8').write(b.value + '\\n')\n", encoding="utf-8")
        self.git("add", observer.name)
        self.git("commit", "-qm", "Track the native Store image observer")
        import shutil
        generic = shutil.which("python.EXE")
        if generic is None or getattr(os.lstat(generic), "st_reparse_tag", None) != 0x8000001B:
            self.skipTest("OBSERVER_MISSING: generic PATH python.EXE AppExecLink selection")
        if os.path.normcase(generic) == os.path.normcase(sys.executable):
            self.skipTest("OBSERVER_MISSING: distinct generic PATH Python AppExecLink selection")
        for index, selected in enumerate([sys.executable, generic]):
            with self.subTest(selection=index):
                self.steps = [[selected, "-I", "-S", observer.name]]
                result, report = self.run_once()
                self.assertEqual(result, 0)
                identity = report["fingerprint"]["tools"]["executables"][0]
                self.assertEqual(os.path.normcase(identity["invocationPath"]), os.path.normcase(selected))
                self.assertNotEqual(os.path.normcase(identity["digestTarget"]), os.path.normcase(selected))
                self.assertEqual(identity["sha256"], hashlib.sha256(Path(identity["digestTarget"]).read_bytes()).hexdigest())
                images = self.counter.read_text(encoding="utf-8").splitlines()
                self.assertEqual(os.path.normcase(images[-1]), os.path.normcase(identity["digestTarget"]))
                self.assertEqual(len(images), index + 1)
                self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
                self.assertEqual(len(self.counter.read_text(encoding="utf-8").splitlines()), index + 1)

    @unittest.skipUnless(os.name == "nt" and __import__("shutil").which("node"), "OBSERVER_MISSING: native Windows npm.cmd preparation")
    def test_windows_npm_cmd_preparation_executes_without_reusable_identity(self):
        studio = self.repo / "apps/studio"
        studio.mkdir(parents=True)
        (studio / "package-lock.json").write_text('{"packages":{}}', encoding="utf-8")
        (self.repo / ".gitignore").write_text("node_modules/\n", encoding="utf-8")
        self.git("add", "apps", ".gitignore")
        self.git("commit", "-qm", "fixed Studio preparation inputs")
        linked = self.repo.parent / "linked"
        self.git("worktree", "add", "--detach", str(linked), "HEAD")
        self.repo = linked
        prepare = linked.parent / "prepare.py"
        javascript = f"require('fs').appendFileSync({json.dumps(str(self.counter))}, 'node\\n');"
        prepare.write_text(
            "from pathlib import Path\nroot=Path.cwd()\n"
            "(root/'node_modules/typescript/bin').mkdir(parents=True)\n"
            "(root/'node_modules/.bin').mkdir()\n"
            "(root/'node_modules/.package-lock.json').write_text('{\"packages\":{}}')\n"
            f"(root/'node_modules/typescript/bin/tsc').write_text({javascript!r})\n"
            f"open({str(self.counter)!r}, 'a').write('prepared\\n')\n", encoding="utf-8")
        tools = linked.parent / "npm-tools"
        tools.mkdir()
        (tools / "npm.cmd").write_text(f'@echo off\r\n"{sys.executable}" "{prepare}"\r\n', encoding="utf-8")
        self.steps = [["npx", "tsc"]]
        with patch.dict(os.environ, {"PATH": str(tools) + os.pathsep + os.environ.get("PATH", ""),
                                     "GRAPHHELM_CLI": ""}):
            _, report = self.run_once()
            self.assertEqual(report["status"], "incomplete")
            self.assertEqual(report["completed"][0]["returncode"], 0)
            self.assertFalse(any(e.get("reusable") for e in report["completed"]))
            self.assertIsNone(report["fingerprint"]["tools"].get("graphhelmExecutable"))
            second_code, second_report = self.run_once()
            self.assertEqual(second_code, 0)
            third_code, third_report = self.run_once()

            def reuse_evidence(code, report):
                fingerprint = report.get("fingerprint", {})
                tools = fingerprint.get("tools", {})
                return {"code": code, "status": report.get("status"), "error": report.get("error"),
                        "fingerprint": {key: fingerprint.get(key) for key in
                                        ("tree", "toolsSha256", "envSha256")},
                        "identityComplete": tools.get("identityComplete"),
                        "identityReason": tools.get("identityReason"),
                        "completed": [{key: entry.get(key) for key in
                                       ("proofKey", "reused", "reusable", "returncode", "error")}
                                      for entry in report.get("completed", [])]}

            self.assertTrue(third_report["completed"][0].get("reused"),
                            json.dumps({"second": reuse_evidence(second_code, second_report),
                                        "third": reuse_evidence(third_code, third_report),
                                        "actualRuns": self.runs()}, sort_keys=True))
        self.assertEqual(self.runs(), ["prepared", "node", "node"])

    @unittest.skipUnless(os.name == "nt" and __import__("shutil").which("node"), "OBSERVER_MISSING: native Windows PATH/PATHEXT executable launch")
    def test_windows_relative_path_pathext_and_environment_case_use_real_executable(self):
        import shutil
        node = shutil.which("node")
        executable = self.repo.parent / "native-tools/proof-tool.exe"
        executable.parent.mkdir()
        shutil.copyfile(node, executable)
        self.steps = [["proof-tool", "-e", f"require('fs').appendFileSync({json.dumps(str(self.counter))}, process.execPath+'\\n')"]]
        path = os.path.join("..", "native-tools") + os.pathsep + os.environ.get("PATH", "")
        with patch.dict(os.environ, {"PATH": path, "PATHEXT": ".EXE;.CMD"}):
            self.assertEqual(self.run_once()[0], 0)
            self.assertTrue(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual([os.path.normcase(p) for p in self.counter.read_text().splitlines()], [os.path.normcase(str(executable))])
        self.assertEqual(rr._env_fingerprint({"Path": path, "Pathext": ".EXE"}), rr._env_fingerprint({"PATH": path, "PATHEXT": ".EXE"}))

    @unittest.skipUnless(os.environ.get("GRAPHHELM_SLOT_OBSERVER"), "real local slot observer not configured")
    @unittest.skipIf(os.name == "nt", "POSIX proxy fixture; native Windows dispatch remains separate")
    def test_real_slot_single_and_batch_keep_proxy_name_and_selected_tool_identity(self):
        import shutil
        tools = self.repo.parent / "rust-tools"
        installed = self.repo.parent / "installed"
        tools.mkdir()
        installed.mkdir()
        proxy_log = self.repo.parent / "proxy.jsonl"
        discovery_log = self.repo.parent / "discovery.jsonl"
        wrapper_log = self.repo.parent / "wrapper.jsonl"
        for name in ("cargo", "rustc", "rustfmt", "cargo-clippy", "clippy-driver"):
            (installed / name).write_text(
                f"#!{sys.executable}\nimport json,os,sys\n"
                f"open({str(self.counter)!r},'a').write(json.dumps({{'cwd':os.getcwd(),'args':sys.argv[1:]}})+'\\n')\n", encoding="utf-8")
            (installed / name).chmod(0o755)
        proxy = tools / "dispatch-A"
        source = (f"#!{sys.executable}\nimport json,os,sys\nfrom pathlib import Path\n"
                  "name=Path(sys.argv[0]).name\n"
                  "if name=='rustup':\n"
                  f" open({str(discovery_log)!r},'a').write(json.dumps({{'cwd':os.getcwd(),'args':sys.argv[1:]}})+'\\n')\n"
                  f" print(str(Path({str(installed)!r})/sys.argv[-1]))\n"
                  "elif name=='rustc': print('same rustc version')\n"
                  "elif name=='cargo':\n"
                  f" open({str(proxy_log)!r},'a').write(json.dumps({{'invocation':sys.argv[0],'args':sys.argv[1:],'dispatch':'A'}})+'\\n')\n"
                  " wrapper=os.environ.get('RUSTC_WRAPPER')\n"
                  f" program=wrapper or {str(installed / 'cargo')!r}\n"
                  f" args=[program,*([{str(installed / 'cargo')!r}] if wrapper else []),*sys.argv[1:]]\n"
                  " os.execv(program,args)\n")
        proxy.write_text(source, encoding="utf-8")
        proxy.chmod(0o755)
        replacement = tools / "dispatch-B"
        replacement.write_text(source.replace("'dispatch':'A'", "'dispatch':'B'"), encoding="utf-8")
        replacement.chmod(0o755)
        for name in ("rustup", "cargo", "rustc", "rustfmt", "cargo-clippy", "clippy-driver"):
            (tools / name).symlink_to(proxy)
        self.slot_steps = True
        self.steps = [["cargo", "+fixture", "test", "--locked", "-p", "fixture", "--lib", "--", "--test-threads=2"]] * 2
        wrapper = tools / "compiler-wrapper"
        wrapper.write_text(f"#!{sys.executable}\nimport os,sys\n"
                           f"open({str(wrapper_log)!r},'a').write('wrapper\\n')\n"
                           "os.execv(sys.argv[1], sys.argv[1:])\n", encoding="utf-8")
        wrapper.chmod(0o755)
        home = self.repo.parent / "empty-cargo-home"
        home.mkdir()
        with patch.dict(os.environ, {"PATH": str(tools) + os.pathsep + os.environ.get("PATH", ""), "CARGO_HOME": str(home)}):
            for batch in (False, True):
                self.output = self.output.with_name(f"slot-{batch}.json")
                fields = {"batch_slot": batch, "jobs": 2, "graphhelm": os.environ["GRAPHHELM_SLOT_OBSERVER"],
                          "root": os.environ.get("GRAPHHELM_SLOT_OBSERVER_ROOT", str(self.repo.parent / "slots"))}
                self.assertEqual(self.run_once(**fields)[0], 0)
                self.assertEqual(self.run_once(**fields)[1]["measure"]["reusedSteps"], 2)
                rustc = installed / "rustc"
                rustc.write_text(rustc.read_text() + "# selected tool bytes changed\n")
                self.assertEqual(self.run_once(**fields)[1]["measure"]["reusedSteps"], 0)
                cargo = tools / "cargo"
                cargo.unlink()
                cargo.symlink_to(replacement)
                self.assertEqual(self.run_once(**fields)[1]["measure"]["reusedSteps"], 0)
                cargo.unlink()
                cargo.symlink_to(proxy)
                with patch.dict(os.environ, {"RUSTC_WRAPPER": str(wrapper)}):
                    for _ in range(2):
                        _, report = self.run_once(**fields)
                        self.assertEqual(report["status"], "incomplete")
                        self.assertEqual(report["measure"]["reusedSteps"], 0)
                        self.assertFalse(any(e.get("reusable") for e in report["completed"]))
        discoveries = [json.loads(line) for line in discovery_log.read_text().splitlines()]
        self.assertEqual(len(discoveries), 16)
        self.assertTrue(all(d["cwd"] == str(self.repo) and d["args"][:3] == ["which", "--toolchain", "fixture"] for d in discoveries))
        self.assertEqual(len(wrapper_log.read_text().splitlines()), 8)
        proxies = [json.loads(line) for line in proxy_log.read_text().splitlines()]
        self.assertEqual(len(proxies), 20)
        self.assertEqual({Path(p["invocation"]).name for p in proxies}, {"cargo"})
        self.assertIn("B", {p["dispatch"] for p in proxies})
        self.assertTrue(all(p["args"] == self.steps[0][1:] for p in proxies))
        children = [json.loads(line) for line in self.counter.read_text().splitlines()]
        self.assertTrue(all(p["cwd"] == str(self.repo) and p["args"] == self.steps[0][1:] for p in children))

    @unittest.skipUnless(__import__("shutil").which("node"), "real Node executable required")
    def test_repeated_selection_n_and_ten_n_bound_discovery_and_streamed_reads(self):
        import builtins
        real_open = builtins.open
        real_discover = rr._discovery_output
        measurements = []
        traces = []
        role_traces = []

        class Reader:
            def __init__(self, stream, counts):
                self.stream, self.counts = stream, counts
            def __enter__(self):
                return self
            def __exit__(self, *args):
                return self.stream.__exit__(*args)
            def __getattr__(self, name):
                return getattr(self.stream, name)
            def read(self, *args):
                data = self.stream.read(*args)
                self.counts[0] += len(data)
                return data

        for n in (2, 20):
            counts = [0, 0]
            calls = []
            self.steps = [["node", "-e", f"require('fs').appendFileSync({json.dumps(str(self.counter))}, 'child\\n')"]] * n
            def opened(path, mode="r", *args, **kwargs):
                stream = real_open(path, mode, *args, **kwargs)
                return Reader(stream, counts) if mode == "rb" else stream
            def discovered(argv, cwd, env, timeout):
                counts[1] += 1
                calls.append((tuple(argv), str(cwd), rr._env_fingerprint(env)))
                return real_discover(argv, cwd, env, timeout)
            with patch("builtins.open", side_effect=opened), patch.object(rr, "_discovery_output", side_effect=discovered):
                result, report = self.run_once(resume=False)
                self.assertEqual(result, 0)
            tools = report["fingerprint"]["tools"]
            # Assert the observed selections, not a guessed allowance of two discoveries.
            expected = {tuple([tools["stepPrograms"][0], "--version"]): "node-version"}
            if sys.platform == "win32" and getattr(os.lstat(sys.executable), "st_reparse_tag", None) == 0x8000001B:
                expected[tuple([tools["runnerPython"]["invocationPath"], "-I", "-S", "-X", "utf8", "-c", rr._PYTHON_IMAGE_DISCOVERY])] = "runner-python-image"
            self.assertEqual({call[0] for call in calls}, set(expected))
            self.assertEqual(len(calls), len(expected), "each selected role discovers once per capture")
            self.assertEqual(len(set(calls)), len(calls), "no duplicate invocation/cwd/env discovery")
            self.assertTrue(all(cwd == str(self.repo) and env == report["fingerprint"]["envSha256"] for _, cwd, env in calls))
            traces.append(calls)
            role_traces.append([expected[argv] for argv, _, _ in calls])
            measurements.append(counts)
        print("identity-scale " + json.dumps({"N": 2, "10N": 20, "streamedBytesAndDiscoveryCalls": measurements,
            "selectedDiscoveryRoles": role_traces, "sameInvocationCwdEnvAcrossN": traces[0] == traces[1]}))
        self.assertEqual(measurements[0], measurements[1])
        self.assertGreater(measurements[0][0], 0)
        self.assertEqual(traces[0], traces[1])
        self.assertEqual(len(self.runs()), 22)

    def test_discovery_output_and_deadline_are_bounded(self):
        real_popen = rr.subprocess.Popen
        children = []

        def observed_popen(*args, **kwargs):
            child = real_popen(*args, **kwargs)
            children.append(child)
            return child

        with patch.object(rr.subprocess, "Popen", side_effect=observed_popen), \
             warnings.catch_warnings():
            warnings.simplefilter("error", ResourceWarning)
            with self.assertRaisesRegex(RuntimeError, "output"):
                rr._discovery_output([sys.executable, "-c", "print('x'*1000000)"], self.repo, dict(os.environ), 2)
            with self.assertRaisesRegex(RuntimeError, "deadline"):
                rr._discovery_output([sys.executable, "-c", "import time; time.sleep(5)"], self.repo, dict(os.environ), 0.1)
            with self.assertRaisesRegex(RuntimeError, "refused"):
                rr._discovery_output([sys.executable, "-c", "raise SystemExit(3)"], self.repo, dict(os.environ), 2)
        self.assertEqual(len(children), 3)
        self.assertTrue(all(child.returncode is not None for child in children))
        self.assertTrue(all(child.poll() is not None for child in children))
        self.assertTrue(all(child.stdout.closed for child in children))

    @unittest.skipIf(os.name == "nt", "POSIX symlink-sensitive traversal")
    def test_invocation_parent_components_are_not_lexically_collapsed(self):
        deep = self.repo.parent / "deep"
        (deep / "child").mkdir(parents=True)
        self.executable_fixture(deep / "bin/proof-tool", "correct")
        self.executable_fixture(self.repo.parent / "bin/proof-tool", "wrong")
        (self.repo.parent / "alias").symlink_to(deep / "child", target_is_directory=True)
        self.steps = [["../alias/../bin/proof-tool"]]
        self.assertEqual(self.run_once()[0], 0)
        self.assertEqual(self.runs(), ["correct"])

    @unittest.skipUnless(__import__("shutil").which("node"), "real Node executable required")
    def test_prepared_node_capture_needs_no_unused_npx_npm_or_path_python(self):
        import shutil
        studio = self.repo / "apps/studio"
        (studio / "node_modules/typescript/bin").mkdir(parents=True)
        (studio / "node_modules/.bin").mkdir()
        for lock in (studio / "package-lock.json", studio / "node_modules/.package-lock.json"):
            lock.write_text('{"packages":{}}', encoding="utf-8")
        (studio / "node_modules/typescript/bin/tsc").write_text(
            f"require('fs').appendFileSync({json.dumps(str(self.counter))}, 'node\\n');", encoding="utf-8")
        self.git("add", "apps")
        self.git("commit", "-qm", "fixed prepared Node fixture")
        tools = self.repo.parent / "only-needed-tools"
        tools.mkdir()
        if os.name == "nt":
            self._native_node_fixture(tools / "node.exe")
            git_dir = Path(shutil.which("git")).parent
            path = str(tools) + os.pathsep + str(git_dir)
            missing = {name: shutil.which(name, path=path) for name in ("npx", "npm", "python")}
            self.assertEqual(missing, {"npx": None, "npm": None, "python": None})
        else:
            for name in ("node", "git"):
                (tools / name).symlink_to(shutil.which(name))
            path = str(tools)
        self.steps = [self.ok, ["npx", "tsc"]]
        with patch.dict(os.environ, {"PATH": path}):
            with patch.object(rr, "_install_absent_studio", side_effect=AssertionError("capture must not prepare")):
                fingerprint = rr._tool_fingerprint(
                    [{"argv": ["npx", "tsc"], "cwd": "apps/studio", "slot": False}], None, self.repo, dict(os.environ))
                self.assertTrue(fingerprint["identityComplete"])
            self.assertEqual(self.run_once()[0], 0)
            self.assertEqual(self.run_once()[1]["measure"]["reusedSteps"], 2)
        self.assertEqual(self.runs(), ["ok", "node"])

    def test_matching_pass_is_reused_without_running_the_child(self):
        self.assertEqual(self.run_once()[0], 0)
        code, report = self.run_once()
        self.assertEqual(code, 0)
        self.assertEqual(self.runs(), ["ok"])
        self.assertTrue(report["completed"][0]["reused"])
        self.assertEqual(report["measure"]["reusedSteps"], 1)

    def test_changed_code_reruns(self):
        self.run_once()
        self.commit("two")
        self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_changed_environment_reruns_and_unrelated_variable_does_not(self):
        self.run_once()
        with patch.dict(os.environ, {"UNRELATED_VARIABLE_FOR_TEST": "1"}):
            self.assertTrue(self.run_once()[1]["completed"][0]["reused"])
        with patch.dict(os.environ, {"GRAPHHELM_TEST_ONLY_VAR": "1"}):
            self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_changed_tool_version_reruns(self):
        self.run_once()
        with patch.object(rr, "_tool_fingerprint", return_value={"python": "other"}):
            self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_failure_is_never_reused_and_resume_starts_at_it(self):
        self.steps = [self.ok, self.bad]
        self.assertEqual(self.run_once()[0], 1)
        code, report = self.run_once()
        self.assertEqual(code, 1)
        self.assertEqual(self.runs(), ["ok", "bad", "bad"])
        self.assertEqual([e.get("reused", False) for e in report["completed"]], [True, False])
        self.assertNotIn("reusable", report["completed"][1])

    def test_unreadable_previous_report_reuses_nothing(self):
        self.output.parent.mkdir(parents=True)
        self.output.write_text("{not json", encoding="utf-8")
        code, report = self.run_once()
        self.assertEqual(code, 0)
        self.assertIn("unreadable", report["resumeNote"])
        self.assertEqual(self.runs(), ["ok"])

    def test_forged_pass_without_reusable_mark_is_not_reused(self):
        self.run_once()
        report = json.loads(self.output.read_text(encoding="utf-8"))
        report["completed"][0].pop("reusable")
        self.output.write_text(json.dumps(report), encoding="utf-8")
        self.assertFalse(self.run_once()[1]["completed"][0].get("reused"))
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_pass_from_a_run_that_dirtied_the_tree_is_not_reusable(self):
        self.steps = [["python", "-c", "open('x', 'w').write('dirty')"]]
        code, report = self.run_once()
        self.assertEqual(code, 1)
        self.assertNotIn("reusable", report["completed"][0])

    def test_no_resume_runs_everything(self):
        self.run_once()
        self.run_once(resume=False)
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_preflight_blocks_before_any_step_and_can_be_overridden(self):
        code, report = self.run_once(min_free_gb=1e12)
        self.assertEqual((code, report["status"]), (1, "blocked"))
        self.assertIn("disk:", report["preflight"]["problems"][0])
        self.assertEqual(self.runs(), [])
        self.assertEqual(self.run_once(min_free_gb=1e12, skip_preflight=True)[0], 0)
        self.assertEqual(self.runs(), ["ok"])

    def test_preflight_flags_missing_cli_path_and_relative_target(self):
        with patch.dict(os.environ, {"GRAPHHELM_CLI": str(self.repo / "missing.exe"), "CARGO_TARGET_DIR": "rel"}):
            problems, warnings = rr._preflight(self.repo, self.output, [{"argv": ["cargo", "test", "-p", "x"]}], 0.0)
        # The variable is a default of the machine: the run passes it over, so it does not block.
        self.assertTrue(any("GRAPHHELM_CLI" in w for w in warnings))
        self.assertFalse(any("GRAPHHELM_CLI" in p for p in problems))
        self.assertTrue(any("relative" in p for p in problems))

    def test_the_build_floor_is_checked_on_the_slot_root_not_the_checkout(self):
        # #1459: a checkout drive with 8 GB free blocked plans whose builds all write to the slot root.
        root = Path(self.output.parent) / "slot-root"
        root.mkdir(parents=True)
        free = {}

        def usage(path):
            gb = free.get(Path(path).resolve(), 8.0)
            return __import__("collections").namedtuple("u", "total used free")(0, 0, gb * 1e9)

        cargo = [{"argv": ["cargo", "test", "-p", "x"]}]
        with patch.dict(os.environ, {}, clear=False), patch.object(rr.shutil, "disk_usage", side_effect=usage):
            os.environ.pop("CARGO_TARGET_DIR", None)
            free[root.resolve()] = 50.0
            problems, _ = rr._preflight(self.repo, self.output, cargo, None, str(root))
            self.assertEqual(problems, [])
            free[root.resolve()] = 4.0
            problems, _ = rr._preflight(self.repo, self.output, cargo, None, str(root))
        self.assertEqual(len(problems), 1)
        self.assertIn("slot root", problems[0])

    def test_the_default_budget_lets_a_plan_continue_after_a_step_that_waited_for_the_slot(self):
        # #1459: a first step that spends 200 s (slot queue included) no longer ends the plan.
        self.steps = [self.ok, self.ok]
        plan = {"steps": [{"argv": argv, "cwd": ".", "slot": getattr(self, "slot_steps", False)} for argv in self.steps]}
        real_run, real_clock, skew = rr.subprocess.run, rr.time.monotonic, [0.0]

        def child(command, **kwargs):
            if "stdout" in kwargs and command[0] == sys.executable:
                skew[0] += 200.0
            return real_run(command, **kwargs)

        with patch.object(rr, "_selector", return_value=plan),                 patch.object(rr.subprocess, "run", side_effect=child),                 patch.object(rr.time, "monotonic", side_effect=lambda: real_clock() + skew[0]),                 patch("sys.stdout", __import__("io").StringIO()):
            rr.main(["--repo", str(self.repo), "--output", str(self.output), "--base", "HEAD",
                     "--min-free-gb", "0"])
        report = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(report["status"], "passed")
        self.assertEqual(self.runs(), ["ok", "ok"])

    def test_a_step_that_could_not_observe_is_unobserved_incomplete_and_the_run_goes_on(self):
        unobserved = ["python", "-c", "print('UNOBSERVED: the claude CLI is not on PATH')"]
        self.steps = [unobserved, self.ok]
        buffer = __import__("io").StringIO()
        with patch("sys.stdout", buffer):
            self.run_once(keep_going=True)
        report = json.loads(self.output.read_text(encoding="utf-8"))
        self.assertEqual(report["status"], "incomplete")
        self.assertEqual(self.runs(), ["ok"])
        self.assertIn("unobserved 1", buffer.getvalue())
        self.assertIn("UNOBSERVED step 0: UNOBSERVED: the claude CLI", buffer.getvalue())

    def test_default_stdout_is_the_short_summary(self):
        self.steps = [self.ok, self.bad]
        buffer = __import__("io").StringIO()
        with patch("sys.stdout", buffer):
            self.run_once()
        text = buffer.getvalue()
        self.assertTrue(text.startswith("reached-tests: failed | passed 1 (reused 0) | failed 1 | unobserved 0 | pending 0"))
        self.assertIn("FAILED step 1", text)
        self.assertIn(str(self.output), text)
        self.assertNotIn('"schema"', text)



class TestThreadsScaleWithTheHost(unittest.TestCase):
    """#1892: libtest threads follow free memory and cores, with a floor of 2."""

    def test_threads_floor_when_memory_or_cores_are_short_or_unknown(self):
        self.assertEqual(rr._test_threads(None, 32), 2)
        self.assertEqual(rr._test_threads(13.0, None), 2)
        self.assertEqual(rr._test_threads(2.0, 32), 2)
        self.assertEqual(rr._test_threads(40.0, 2), 2)

    def test_threads_scale_and_stop_at_the_ceiling(self):
        self.assertEqual(rr._test_threads(13.1, 32), 8)
        self.assertEqual(rr._test_threads(13.1, 8), 4)
        self.assertEqual(rr._test_threads(200.0, 64), 8)

    def test_threads_rewrite_only_the_libtest_flag_of_a_cargo_test(self):
        argv = ["cargo", "+1.97.1", "test", "--locked", "-p", "x", "--", "--test-threads=2", "a::"]
        self.assertEqual(rr._with_test_threads(argv, 8)[-2:], ["--test-threads=8", "a::"])
        self.assertEqual(argv[-2], "--test-threads=2")
        clippy = ["cargo", "+1.97.1", "clippy", "--", "-D", "warnings"]
        self.assertEqual(rr._with_test_threads(clippy, 8), clippy)
        python = ["python", "-m", "pytest", "--", "--test-threads=2"]
        self.assertEqual(rr._with_test_threads(python, 8), python)

class HarnessFileAndOutputDefault(unittest.TestCase):
    """#1538: the harness's settings file must not make a lane worktree 'not clean'."""

    def test_output_has_a_default_outside_the_repository(self):
        repo = Path(__file__).resolve().parents[2]
        out = rr.default_output(repo, "lane/x")
        self.assertEqual(out.suffix, ".json")
        with self.assertRaises(ValueError):
            out.relative_to(repo)
        self.assertNotIn("/", out.name)

    def test_harness_settings_file_is_ignored_but_real_files_still_dirty_the_tree(self):
        repo = Path(__file__).resolve().parents[2]
        ignore = (repo / ".gitignore").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            (work / ".gitignore").write_text(ignore, encoding="utf-8")
            rr._git(work, "init", "-q")
            (work / ".claude").mkdir()
            (work / ".claude" / "settings.local.json").write_text("{}", encoding="utf-8")
            self.assertEqual(
                rr._git(work, "status", "--porcelain=v1", "-uall", "--", ".claude"), "")
            (work / ".claude" / "settings.json").write_text("{}", encoding="utf-8")
            self.assertIn(
                "settings.json", rr._git(work, "status", "--porcelain=v1", "-uall", "--", ".claude"))


class StudioInstallCheck(unittest.TestCase):
    def _repo(self, root, whole):
        studio = Path(root) / "apps/studio"
        (studio / "node_modules/vitest").mkdir(parents=True)
        (studio / "node_modules/vitest/vitest.mjs").write_text("", encoding="utf-8")
        lock = {"packages": {"": {}, "node_modules/a": {"version": "1.0.0"}}}
        (studio / "package-lock.json").write_text(json.dumps(lock), encoding="utf-8")
        if whole:
            (studio / "node_modules/.bin").mkdir()
            (studio / "node_modules/.package-lock.json").write_text(json.dumps(lock), encoding="utf-8")
        return studio

    def test_half_reinstalled_studio_fails_at_once_with_the_repair_command(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._repo(root, whole=False)
            with self.assertRaises(RuntimeError) as caught:
                rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])
            self.assertIn("npm ci", str(caught.exception))
            self.assertIn("running Studio", str(caught.exception))
            self.assertFalse((studio / "node_modules/.bin").exists())

    def test_whole_studio_resolves_and_lock_drift_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._repo(root, whole=True)
            self.assertEqual(rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])[0], "node")
            hidden = studio / "node_modules/.package-lock.json"
            hidden.write_text(json.dumps({"packages": {}}), encoding="utf-8")
            self.assertIn("node_modules/a", rr.studio_install_problem(studio))

    def _absent(self, root, linked):
        studio = Path(root) / "apps/studio"
        studio.mkdir(parents=True)
        (studio / "package-lock.json").write_text("{}", encoding="utf-8")
        if linked:
            (Path(root) / ".git").write_text("gitdir: elsewhere", encoding="utf-8")
        else:
            (Path(root) / ".git").mkdir()
        return studio

    def test_absent_install_in_a_lane_worktree_runs_one_hidden_npm_ci(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._absent(root, linked=True)
            with patch.object(rr.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, "", "")) as run:
                with self.assertRaises(RuntimeError):  # npm is mocked, so the tree stays unwhole
                    rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0][1:], ["ci"])
            self.assertEqual(run.call_args.kwargs["cwd"], studio)
            self.assertEqual(run.call_args.kwargs["creationflags"], rr.NO_WINDOW)
            self.assertGreater(run.call_args.kwargs["timeout"], 0)

    def test_failed_install_is_reported_not_swallowed(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._absent(root, linked=True)
            with patch.object(rr.subprocess, "run", return_value=subprocess.CompletedProcess([], 1, "", "boom")):
                with self.assertRaisesRegex(RuntimeError, "npm ci in apps/studio failed"):
                    rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])

    def test_only_the_studio_folder_runs_studio_tools(self):
        # #1829 let apps/studio-next prepare and run beside apps/studio; the cutover (#1808) renamed it,
        # so apps/studio is the one Studio folder again and any other, studio-next included, is refused.
        self.assertEqual(rr.STUDIO_APPS, ("apps/studio",))
        with tempfile.TemporaryDirectory() as root:
            for name in ("apps/studio-next", "apps/other"):
                folder = Path(root) / name
                folder.mkdir(parents=True)
                with self.assertRaisesRegex(RuntimeError, "local Studio tool"):
                    rr._resolve_argv(Path(root), folder, ["npx", "vitest", "run"])
            self.assertFalse(rr._vitest_step({"cwd": "apps/studio-next", "argv": ["npx", "vitest", "run"]}))

    def test_main_checkout_never_installs(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._absent(root, linked=False)
            with patch.object(rr.subprocess, "run") as run:
                with self.assertRaises(RuntimeError) as caught:
                    rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])
            run.assert_not_called()
            self.assertIn("npm ci", str(caught.exception))

    def test_half_installed_lane_worktree_still_refuses_without_installing(self):
        with tempfile.TemporaryDirectory() as root:
            studio = self._repo(root, whole=False)
            (Path(root) / ".git").write_text("gitdir: elsewhere", encoding="utf-8")
            with patch.object(rr.subprocess, "run") as run:
                with self.assertRaises(RuntimeError):
                    rr._resolve_argv(Path(root), studio, ["npx", "vitest", "run"])
            run.assert_not_called()


class WindowsNpmPreparationIdentity(unittest.TestCase):
    """#1789: a Windows `npm` is the npm.cmd batch wrapper; its identity is the npm CLI script beside the wrapper."""

    @unittest.skipUnless(os.name == "nt" and __import__("shutil").which("node"), "OBSERVER_MISSING: native Windows PATH/PATHEXT executable launch")
    def test_npm_cmd_wrapper_is_attested_through_the_npm_cli_script(self):
        import shutil
        with tempfile.TemporaryDirectory() as raw:
            bin_dir = Path(raw) / "nodejs"
            (bin_dir / "node_modules/npm/bin").mkdir(parents=True)
            shutil.copyfile(shutil.which("node"), bin_dir / "node.exe")
            (bin_dir / "npm.cmd").write_text("@echo off", encoding="utf-8")
            (bin_dir / "node_modules/npm/bin/npm-cli.js").write_text("// npm", encoding="utf-8")
            env = {**os.environ, "PATH": str(bin_dir), "PATHEXT": ".EXE;.CMD"}
            capture = rr._ExecutableCapture(env)
            with self.assertRaisesRegex(RuntimeError, "batch invocation"):
                capture._program("npm", Path(raw))
            identity = capture._identity(capture._npm(Path(raw)), Path(raw))
            self.assertTrue(identity["invocationPath"].endswith("npm-cli.js"))
            self.assertEqual(len(identity["sha256"]), 64)
            (bin_dir / "node_modules/npm/bin/npm-cli.js").unlink()
            with self.assertRaisesRegex(RuntimeError, "batch invocation"):
                rr._ExecutableCapture(env)._npm(Path(raw))


class SlotProgramSpelling(unittest.TestCase):
    """#1842: a resolved `cargo.EXE` reaches the slot as `cargo.exe`, which every slot admits."""

    def test_a_resolved_windows_cargo_is_passed_in_lower_case(self):
        resolved = str(Path("C:/Users/lane/.cargo/bin") / "cargo.EXE")
        self.assertEqual(Path(rr._slot_program(resolved)).name, "cargo.exe")
        self.assertEqual(Path(rr._slot_program(resolved)).parent, Path(resolved).parent)

    def test_other_programs_are_left_as_resolved(self):
        for program in (str(Path("C:/tools") / "Node.EXE"), "cargo", str(Path("/usr/bin") / "cargo")):
            self.assertEqual(rr._slot_program(program), program)


class SideBySideTestSteps(unittest.TestCase):
    """#1932: the cargo test steps of one batch build once with --no-run, then run side by side."""

    def test_parallel_limit_follows_free_memory(self):
        self.assertEqual(rr._parallel_limit(None), 1)
        self.assertEqual(rr._parallel_limit(5.9), 1)
        self.assertEqual(rr._parallel_limit(6.0), 2)
        self.assertEqual(rr._parallel_limit(64.0), rr.PARALLEL_STEPS_CEILING)

    def test_memory_under_the_reserve_runs_one_at_a_time(self):
        """#1962: free RAM under the reserve is never spent on parallel tests or threads."""
        reserve = rr._reserve_gb(3.0)
        self.assertAlmostEqual(reserve, 3.221225472)
        self.assertEqual(rr._parallel_limit(5.0, reserve), 1)
        self.assertEqual(rr._parallel_limit(9.5, reserve), 2)
        self.assertEqual(rr._test_threads(3.0, 32, reserve), 1)
        self.assertEqual(rr._test_threads(13.1 + reserve, 32, reserve), 8)
        with patch.dict(os.environ, {"GRAPHHELM_MEMORY_RESERVE_GIB": "0"}):
            self.assertEqual(rr._reserve_gb(), 0.0)
        with tempfile.TemporaryDirectory() as temp:
            ready, release, outcome, lock = [Path(temp) / name for name in
                                             ("first-ready", "release-first", "second-outcome", "held")]
            setup = ("import pathlib,sys,time\n"
                     f"ready=pathlib.Path({str(ready)!r})\n"
                     f"release=pathlib.Path({str(release)!r})\n"
                     f"outcome=pathlib.Path({str(outcome)!r})\n"
                     f"lock=pathlib.Path({str(lock)!r})\n"
                     "def await_path(path):\n"
                     " deadline=time.monotonic()+20\n"
                     " while not path.exists():\n"
                     "  if time.monotonic()>=deadline: sys.exit(4)\n"
                     "  time.sleep(0.01)\n")
            first = (setup + "lock.mkdir()\ntry:\n ready.write_text('ready')\n"
                     " await_path(release)\nfinally:\n lock.rmdir()\n")
            second = (setup + "await_path(ready)\ntry:\n lock.mkdir()\n"
                      "except FileExistsError: code=3\nelse: lock.rmdir();code=0\n"
                      "outcome.write_text(str(code))\nsys.exit(code)\n")

            def run_case(available_gb, prefix):
                jobs = [{"index": i, "package": "a", "args": ["-c", code],
                         "log": Path(temp) / f"{prefix}{i}.log",
                         "executables": [{"executable": sys.executable, "cwd": temp}]}
                        for i, code in enumerate((first, second))]
                children, streams, failures, admissions, polls = [], [], [], [], []
                real_popen = rr.subprocess.Popen

                def start_child(*args, **kwargs):
                    live_before = sum(poll() is None for poll in polls)
                    child = real_popen(*args, **kwargs)
                    original_poll, original_wait = child.poll, child.wait
                    children.append(child)
                    streams.append(kwargs["stdout"])
                    polls.append(original_poll)
                    admissions.append(live_before + 1)

                    def release_at_completion():
                        # The held child can finish when the serial runner observes its
                        # completion, not when memory is queried before admission is decided.
                        if available_gb < reserve and len(children) == 1:
                            release.touch()

                    def observed_poll():
                        release_at_completion()
                        return original_poll()

                    def observed_wait(*wait_args, **wait_kwargs):
                        release_at_completion()
                        return original_wait(*wait_args, **wait_kwargs)

                    child.poll, child.wait = observed_poll, observed_wait
                    return child

                def await_path(path):
                    deadline = time.monotonic() + 15
                    while not path.exists():
                        if failures or not worker.is_alive() or time.monotonic() >= deadline:
                            raise AssertionError("real-child readiness/outcome was not observed")
                        time.sleep(0.01)

                def available_memory():
                    await_path(ready)
                    return available_gb

                def run_jobs():
                    try:
                        rr._run_parallel(jobs, 4, dict(os.environ), reserve, free_gb=available_memory)
                    except Exception as error:
                        failures.append(error)

                worker = threading.Thread(target=run_jobs, daemon=True)
                with patch.object(rr.subprocess, "Popen", side_effect=start_child):
                    worker.start()
                    try:
                        await_path(outcome)
                    finally:
                        release.touch()
                        worker.join(timeout=5)
                        for child in children:
                            if child.poll() is None:
                                child.kill()
                            child.wait(timeout=5)
                        worker.join(timeout=5)
                        if not worker.is_alive():
                            for stream in streams:
                                stream.close()
                self.assertFalse(worker.is_alive(), "owned worker did not finish after cleanup")
                self.assertEqual(failures, [])
                self.assertEqual(len(children), 2)
                self.assertTrue(all(child.returncode is not None for child in children))
                return [job["returncode"] for job in jobs], admissions

            self.assertEqual(run_case(available_gb=2.0, prefix="serial"), ([0, 0], [1, 1]))
            for path in (ready, release, outcome):
                path.unlink()
            self.assertEqual(run_case(available_gb=64.0, prefix="parallel"), ([0, 3], [1, 2]))

    def test_split_accepts_only_replayable_cargo_tests(self):
        argv = ["cargo", "+1.97.1", "test", "--locked", "-p", "graphhelm-cli", "--bin", "graphhelm",
                "--test", "cli", "--", "--test-threads=8", "api_http::"]
        self.assertEqual(rr._test_split(argv), ("graphhelm-cli", [("--bin", "graphhelm"), ("--test", "cli")],
                                                ["--test-threads=8", "api_http::"]))
        self.assertEqual(rr._test_split(["C:/x/cargo.exe", "test", "-p", "a", "--lib"]), ("a", [("--lib", "")], []))
        for refused in (["cargo", "test", "-p", "a", "--lib", "filter"],  # cargo-side filter
                        ["cargo", "test", "--lib"],  # no package
                        ["cargo", "test", "-p", "a", "-p", "b", "--lib"],
                        ["cargo", "test", "-p", "a"],  # no explicit target
                        ["cargo", "test", "-p", "a", "--doc"],
                        ["cargo", "test", "-p", "a", "--lib", "--no-run"],
                        ["cargo", "clippy", "-p", "a"]):
            self.assertIsNone(rr._test_split(refused), refused)
        self.assertEqual(rr._no_run(argv), argv[:10] + ["--no-run", "--message-format=json-render-diagnostics"])

    def test_executables_are_matched_by_package_target_and_test_profile(self):
        def artifact(pid, name, kinds, exe, test=True):
            return json.dumps({"reason": "compiler-artifact", "package_id": pid,
                               "manifest_path": "D:/r/apps/cli/Cargo.toml",
                               "target": {"name": name, "kind": kinds}, "profile": {"test": test},
                               "executable": exe})
        with tempfile.TemporaryDirectory() as temp:
            log = Path(temp) / "batch.log"
            log.write_text("\n".join([
                "   Compiling noise",
                artifact("path+file:///D:/r/apps/cli#graphhelm-cli@0.1.0", "graphhelm", ["bin"], "D:/t/graphhelm.exe", test=False),
                artifact("path+file:///D:/r/apps/cli#graphhelm-cli@0.1.0", "graphhelm", ["bin"], "D:/t/deps/graphhelm-1.exe"),
                artifact("path+file:///D:/r/other#other@0.1.0", "cli", ["test"], "D:/t/deps/cli-other.exe"),
                artifact("path+file:///D:/r/apps/cli#graphhelm-cli@0.1.0", "cli", ["test"], "D:/t/deps/cli-2.exe"),
                artifact("path+file:///D:/r/core/store#0.1.0", "store", ["lib"], "D:/t/deps/store-3.exe"),
            ]), encoding="utf-8")
            found = rr._test_executables(log, "graphhelm-cli", [("--bin", "graphhelm"), ("--test", "cli")])
            self.assertEqual([item["executable"] for item in found],
                             ["D:/t/deps/graphhelm-1.exe", "D:/t/deps/cli-2.exe"])
            self.assertEqual(found[0]["cwd"], str(Path("D:/r/apps/cli")))
            self.assertEqual(rr._test_executables(log, "store", [("--lib", "")])[0]["executable"],
                             "D:/t/deps/store-3.exe")
            self.assertIsNone(rr._test_executables(log, "graphhelm-cli", [("--test", "missing")]))

    def _run(self, temp, child_codes):
        repo = Path(temp)
        sp = __import__("subprocess")
        sp.run(["git", "init", "-q"], cwd=repo, check=True, creationflags=NO_WINDOW)
        (repo / "x").write_text("x", encoding="utf-8")
        sp.run(["git", "add", "x"], cwd=repo, check=True, creationflags=NO_WINDOW)
        sp.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x"], cwd=repo,
               check=True, creationflags=NO_WINDOW)
        output = Path(temp).parent / (Path(temp).name + "-side-report.json")
        # The "test executable" is this Python; the libtest args become `-c <code>`.
        plan = {"steps": [
            {"argv": ["cargo", "+1.97.1", "test", "-p", "a", "--test", "one", "--", "-c", child_codes[0]],
             "cwd": ".", "slot": True},
            {"argv": ["cargo", "+1.97.1", "test", "-p", "a", "--lib", "--", "-c", child_codes[1]],
             "cwd": ".", "slot": True},
            {"argv": ["cargo", "+1.97.1", "clippy", "-p", "a"], "cwd": ".", "slot": True},
        ]}
        calls = []

        def fake_git(_repo, *args):
            return "sha-" + args[1] if args[0] == "rev-parse" else ""

        def fake_run(command, **kwargs):
            if command[0] == "git":
                return sp.CompletedProcess(command, 0, "", "")
            calls.append(json.loads(kwargs["env"]["GRAPHHELM_SLOT_BATCH"])["commands"])
            out = kwargs["stdout"]
            for name, kinds in (("one", ["test"]), ("a", ["lib"])):
                out.write(json.dumps({"reason": "compiler-artifact", "package_id": "path+file:///r#a@0.1.0",
                                      "manifest_path": str(repo / "Cargo.toml"),
                                      "target": {"name": name, "kind": kinds},
                                      "profile": {"test": True}, "executable": sys.executable}) + "\n")
            batch = {"schema": "graphhelm.slot-batch-result/1",
                     "completed": [{"index": i, "exitCode": 0, "elapsedSeconds": 1} for i in range(3)],
                     "remaining": [], "stopReason": "exhausted"}
            out.write(json.dumps({"command": "workspace.slot", "ok": True, "data": {
                "waitedSeconds": 1, "heldSeconds": 2, "exitCode": 0, "batch": batch,
                "targetDir": str(repo / "t")}}) + "\n")
            return sp.CompletedProcess(command, 0, "", "")

        args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "BASE", "head": "HEAD",
                                  "root": "D:/gh", "lane": "test", "budget_seconds": 180,
                                  "allow_whole_package": None, "plan": False, "test_threads": 2,
                                  "graphhelm": sys.executable, "jobs": 1, "keep_going": False})()
        with patch.object(rr, "_selector", return_value=plan), patch.object(rr, "_git", side_effect=fake_git), \
                patch.object(rr, "_free_memory_gb", return_value=12.0),                 patch.object(rr, "_tool_fingerprint", return_value={"identityComplete": True}), \
                patch.object(rr.subprocess, "run", side_effect=fake_run):
            code = rr.run(args)
        return plan, calls, code, json.loads(output.read_text(encoding="utf-8"))

    def test_batch_builds_with_no_run_and_runs_executables_side_by_side(self):
        with tempfile.TemporaryDirectory() as temp:
            marker = Path(temp).parent / (Path(temp).name + "-env.txt")
            code_one = ("import os; open(%r, 'w').write(os.environ['CARGO_TARGET_DIR'] + ',' + "
                        "os.environ['RUSTUP_TOOLCHAIN'])" % str(marker))
            plan, calls, code, report = self._run(temp, [code_one, "print('ok')"])
            self.assertEqual(code, 0, report)
            self.assertEqual(len(calls), 1)
            no_run = ["--no-run", "--message-format=json-render-diagnostics"]
            self.assertEqual(calls[0][0][-2:], no_run)
            self.assertEqual(calls[0][1][-2:], no_run)
            self.assertEqual(calls[0][2], plan["steps"][2]["argv"])  # clippy unchanged
            self.assertEqual(report["status"], "passed")
            side = sorted((item["index"], item.get("sideBySide", False)) for item in report["completed"])
            self.assertEqual(side, [(0, True), (1, True), (2, False)])
            # Proof keys still come from the selector's argv, so reuse is unchanged.
            self.assertTrue(all(item["argv"] == plan["steps"][item["index"]]["argv"]
                                for item in report["completed"]))
            self.assertTrue(all(item.get("reusable") for item in report["completed"]))
            self.assertEqual(marker.read_text(encoding="utf-8"), str(Path(temp) / "t") + ",1.97.1")
            marker.unlink()

    def test_side_by_side_executables_get_the_cargo_config_env(self):
        # #2018: cargo gives a test the [env] of .cargo/config.toml; the side-by-side run must too,
        # or every test `serve` loses GRAPHHELM_RUNTIME_DIR and publishes into the home.
        with tempfile.TemporaryDirectory() as temp:
            (Path(temp) / ".cargo").mkdir()
            (Path(temp) / ".cargo" / "config.toml").write_text(
                '[env]\nGH_RELATIVE = { value = "target/rt", relative = true }\nGH_PLAIN = "plain"\n'
                'GH_KEPT = "config"\nGH_FORCED = { value = "config", force = true }\n', encoding="utf-8")
            marker = Path(temp).parent / (Path(temp).name + "-cargo-env.txt")
            code_one = ("import os; open(%r, 'w').write(','.join(os.environ.get(k, '-') for k in "
                        "('GH_RELATIVE', 'GH_PLAIN', 'GH_KEPT', 'GH_FORCED')))" % str(marker))
            with patch.dict(os.environ, {"GH_KEPT": "caller", "GH_FORCED": "caller"}):
                _plan, _calls, code, report = self._run(temp, [code_one, "print('ok')"])
            self.assertEqual(code, 0, report)
            self.assertEqual(marker.read_text(encoding="utf-8"),
                             ",".join([str(Path(temp).resolve() / "target/rt"), "plain", "caller", "config"]))
            marker.unlink()

    def test_a_red_executable_fails_the_run(self):
        with tempfile.TemporaryDirectory() as temp:
            _plan, _calls, code, report = self._run(temp, ["import sys; sys.exit(3)", "print('ok')"])
            self.assertEqual(code, 1)
            self.assertEqual(report["status"], "failed")
            red = [item for item in report["completed"] if item["index"] == 0][0]
            self.assertEqual(red["returncode"], 3)
            self.assertFalse(red.get("reusable", False))

class HeadCli(unittest.TestCase):
    """A step that runs the GraphHelm program judges the head with a CLI built from the head."""

    OBSERVE = ["python", rr.INSTALL_OBSERVER]
    VALIDATE = ["graphhelm", "--json", "extension", "validate", "extensions/x"]
    OTHER = ["python", "-c", "pass"]
    # Stands in for the walk's own check: it reads the candidate from GRAPHHELM_CLI, as the real one does.
    CHECK = ("import os\n"
             "def provenance_gap():\n"
             "    path = os.environ['GRAPHHELM_CLI']\n"
             "    if not os.path.isfile(path): raise FileNotFoundError(path)\n"
             "    return None if 'good' in os.path.basename(path) else path + ' built from an older commit'\n")

    def setUp(self):
        for name, value in (("_fingerprint", lambda *unused: dict(_FIXED_FINGERPRINT)),
                            ("_preflight", lambda *unused: ([], [])),
                            ("_reusable_results", lambda *unused: ({}, None)),
                            ("_git", lambda _repo, *args: "" if args[0] == "status" else "a" * 40)):
            patcher = patch.object(rr, name, side_effect=value)
            patcher.start()
            self.addCleanup(patcher.stop)

    def drive(self, steps, installed="installed-graphhelm", named=None, build="ok", batch=True, keep_going=False,
              variable=None, absent=False):
        """Run the runner with a stand-in for cargo, the slot and the steps; the check runs for real."""
        temp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        repo = temp / "repo"
        check = repo / rr.INSTALL_CHECK
        check.parent.mkdir(parents=True)
        check.write_text(self.CHECK, encoding="utf-8")
        for name in (installed, named, None if absent else variable):
            if name:
                (temp / name).write_text("fixture", encoding="utf-8")
        target = temp / "target"
        built = target / "debug" / ("graphhelm.exe" if os.name == "nt" else "graphhelm")
        real_run, calls = subprocess.run, []

        def fake_run(command, **kwargs):
            if "-c" in command and command[-1] == str(check):
                return real_run(command, **kwargs)
            env = dict(kwargs.get("env") or {})
            if Path(env.get("GRAPHHELM_CLI") or temp).is_file():  # what the step was handed, read while it still exists
                env["SEEN"] = Path(env["GRAPHHELM_CLI"]).read_text(encoding="utf-8")
            calls.append((command, env))
            code = 0
            if "reached-head-cli" in command:
                if build == "timeout":
                    raise subprocess.TimeoutExpired(command, 1)
                code = {"ok": 0, "broken": 101, "busy": 1}[build]
                if build == "ok":
                    built.parent.mkdir(parents=True)
                    built.write_text("head build", encoding="utf-8")
                envelope = {"command": "workspace.slot", "ok": build != "busy",
                            "data": {"exitCode": code, "waitedSeconds": 1, "heldSeconds": 2,
                                     "targetDir": str(target)},
                            "diagnostics": [{"message": "the lane is at its cap"}] if build == "busy" else []}
                kwargs["stdout"].write(json.dumps(envelope) + "\n")
            return subprocess.CompletedProcess(command, code)

        output = temp / "report.json"
        plan = {"steps": [{"argv": argv, "cwd": ".", "slot": False} for argv in steps]}
        args = type("Args", (), {"repo": str(repo), "output": str(output), "base": "HEAD", "head": "HEAD",
                                 "root": "R", "lane": "L", "budget_seconds": 180, "allow_whole_package": None,
                                 "plan": False, "batch_slot": batch, "keep_going": keep_going,
                                 "graphhelm": str(temp / named) if named else None})()
        clean = {key: value for key, value in os.environ.items() if key != "GRAPHHELM_CLI"}
        if variable:
            clean["GRAPHHELM_CLI"] = str(temp / variable)
        with patch.dict(os.environ, clean, clear=True), patch.object(rr, "_selector", return_value=plan), \
                patch.object(rr.shutil, "which", return_value=str(temp / installed)), \
                patch.object(rr.subprocess, "run", side_effect=fake_run):
            rr.run(args)
        report = json.loads(output.read_text(encoding="utf-8"))
        builds = [command for command, _ in calls if "reached-head-cli" in command]
        steps_run = [(command, env) for command, env in calls if "reached-head-cli" not in command]
        return report, builds, steps_run, temp

    def test_a_stale_cli_is_replaced_by_one_build_given_only_to_the_steps_that_need_it(self):
        report, builds, ran, _ = self.drive([self.OBSERVE, self.VALIDATE, self.OTHER])
        self.assertEqual(report["status"], "passed", report.get("error"))
        self.assertEqual(len(builds), 1)
        self.assertEqual(builds[0][1:8], ["--json", "workspace", "slot", "--root", "R", "--lane", "L"])
        self.assertEqual(builds[0][builds[0].index("--") + 1:], rr.HEAD_CLI_BUILD)
        head = report["completed"][0]["cli"]["path"]
        self.assertEqual(ran[0][1]["SEEN"], "head build")
        self.assertFalse(Path(head).exists(), "the copy does not pile up beside the report")
        self.assertEqual(ran[0][1]["GRAPHHELM_CLI"], head)
        self.assertEqual(ran[0][1]["PATH"].split(os.pathsep)[0], str(Path(head).parent))
        self.assertEqual(ran[1][0][0], head)
        self.assertNotIn("GRAPHHELM_CLI", ran[2][1])
        self.assertEqual([entry.get("cli", {}).get("source") for entry in report["completed"]],
                         ["head-build", "head-build", None])

    def test_a_good_cli_or_a_plan_without_such_a_step_builds_nothing(self):
        report, builds, ran, temp = self.drive([self.OBSERVE, self.VALIDATE], installed="good-graphhelm")
        self.assertEqual((report["status"], builds), ("passed", []), report.get("error"))
        self.assertEqual(ran[1][0][0], str(temp / "good-graphhelm"))
        self.assertNotIn("GRAPHHELM_CLI", ran[0][1])
        self.assertEqual({entry["cli"]["source"] for entry in report["completed"]}, {"path"})
        report, builds, _, _ = self.drive([self.OTHER])
        self.assertEqual((report["status"], builds), ("passed", []), report.get("error"))

    def test_a_named_cli_stays_the_callers_choice(self):
        report, builds, ran, temp = self.drive([self.OBSERVE, self.VALIDATE], named="named-graphhelm")
        self.assertEqual((report["status"], builds), ("passed", []), report.get("error"))
        named = str((temp / "named-graphhelm"))
        self.assertEqual(ran[1][0][0], named)
        self.assertEqual({(entry["cli"]["source"], entry["cli"]["path"]) for entry in report["completed"]},
                         {("named", named)})

    def test_the_variable_is_used_only_when_it_is_a_build_of_the_head(self):
        steps = [self.OBSERVE, self.VALIDATE, self.OTHER]
        for absent in (False, True):
            with self.subTest("passed over", absent=absent):
                report, builds, ran, temp = self.drive(steps, variable="machine-graphhelm", absent=absent)
                self.assertEqual((report["status"], len(builds)), ("passed", 1), report.get("error"))
                machine = str(temp / "machine-graphhelm")
                self.assertEqual(builds[0][0], str(temp / "installed-graphhelm") if absent else machine)
                head = report["completed"][0]["cli"]["path"]
                self.assertEqual((ran[0][1]["GRAPHHELM_CLI"], ran[0][1]["SEEN"], ran[1][0][0]),
                                 (head, "head build", head))
                self.assertEqual({(entry["cli"]["source"], entry["cli"]["passedOver"])
                                  for entry in report["completed"][:2]}, {("head-build", machine)})
                self.assertIn("GRAPHHELM_CLI", rr._summary(report, temp / "report.json"))
                self.assertEqual(ran[2][1].get("GRAPHHELM_CLI"), None if absent else machine)
                self.assertNotIn("stepGraphhelm", report)
        with self.subTest("built from the head"):
            report, builds, ran, temp = self.drive(steps, variable="good-machine-graphhelm")
            self.assertEqual((report["status"], builds), ("passed", []), report.get("error"))
            machine = str(temp / "good-machine-graphhelm")
            self.assertEqual((ran[0][1]["GRAPHHELM_CLI"], ran[1][0][0]), (machine, machine))
            self.assertEqual(report["completed"][0]["cli"], {"path": machine, "source": "GRAPHHELM_CLI"})
        with self.subTest("--graphhelm wins"):
            report, builds, _, temp = self.drive(steps, variable="machine-graphhelm", named="named-graphhelm")
            self.assertEqual((report["status"], builds), ("passed", []), report.get("error"))
            self.assertEqual(report["completed"][0]["cli"],
                             {"path": str(temp / "named-graphhelm"), "source": "named"})

    def test_a_variable_naming_no_file_is_not_handed_to_the_selector(self):
        with tempfile.TemporaryDirectory() as temp, \
                patch.dict(os.environ, {"GRAPHHELM_CLI": str(Path(temp) / "missing")}), \
                patch.object(rr.subprocess, "run",
                             return_value=subprocess.CompletedProcess([], 0, "{}", "")) as ran:
            rr._selector(Path(temp), "base", "head", Path(temp) / "log")
        self.assertNotIn("GRAPHHELM_CLI", ran.call_args.kwargs["env"])

    def test_a_head_cli_that_does_not_compile_is_red_and_names_the_build(self):
        for keep_going in (False, True):
            with self.subTest(keep_going=keep_going):
                report, builds, ran, _ = self.drive([self.OBSERVE, self.VALIDATE, self.OTHER], build="broken",
                                                    keep_going=keep_going)
                self.assertEqual(report["status"], "failed", report.get("error"))
                self.assertIn("graphhelm-cli build from the head failed (exit 101)", report["error"])
                red = [entry for entry in report["completed"] if entry["returncode"]]
                self.assertEqual([entry["argv"] for entry in red], [rr.HEAD_CLI_BUILD])
                self.assertEqual(len(builds), 1)
                self.assertEqual([command[1:] for command, _ in ran], [["-c", "pass"]] if keep_going else [])

    def test_a_busy_slot_or_a_timed_out_build_is_not_red(self):
        for build, status, words in (("busy", "incomplete", "the lane is at its cap"),
                                     ("timeout", "budgetExceeded", "exceeded the remaining runner budget")):
            with self.subTest(build=build):
                report, _, ran, _ = self.drive([self.VALIDATE], build=build)
                self.assertEqual((report["status"], ran), (status, []), report.get("error"))
                self.assertIn(words, report["error"])


if __name__ == "__main__":
    unittest.main()
