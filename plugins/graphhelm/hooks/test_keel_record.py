import json
import os
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
import tempfile
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import keel_record

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0


class Handler(BaseHTTPRequestHandler):
    seen: list = []
    actors: list = []

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        Handler.seen.append((self.path, body))
        Handler.actors.append(self.headers.get("X-GraphHelm-Actor"))
        reply = json.dumps({"ok": True, "data": {}}).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)

    def log_message(self, *_):
        pass


class RecordBlockTest(unittest.TestCase):
    def test_check_recommendation_records_structured_block_and_pass(self):
        server = HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory() as tmp:
            token = Path(tmp) / "t"
            token.write_text("tok")
            env = {"GRAPHHELM_EXECUTION_ID": "demo", "GRAPHHELM_TOKEN_FILE": str(token),
                   "GRAPHHELM_RUNTIME_URL": f"http://127.0.0.1:{server.server_port}",
                   "GRAPHHELM_NODE_ID": "implementation"}
            with mock.patch.dict(os.environ, env):
                blocked = {"data": {"recommendation": {"step": "implement", "head": "abc123",
                    "findingIds": ["keel.scope.path_outside_card", "keel.card.scope_empty"],
                    "paths": ["src/b.py", "src/a.py"], "applied": False}}}
                self.assertTrue(keel_record.record_check(blocked, {"session_id": "s1"}))
                review = {"data": {"recommendation": {"step": "review", "head": "def456",
                    "findingIds": [], "paths": [], "applied": False}}}
                self.assertTrue(keel_record.record_check(review, {"session_id": "s1"}))
        server.shutdown()
        blocked_signal, passed_signal = [body["signal"] for _, body in Handler.seen[-2:]]
        self.assertEqual(blocked_signal["type"], "keel.blocked")
        self.assertEqual(blocked_signal["evidence"], ["head: abc123", "finding: keel.card.scope_empty",
            "finding: keel.scope.path_outside_card", "path: src/a.py", "path: src/b.py"])
        self.assertEqual(passed_signal["type"], "keel.passed")
        self.assertIn("head: def456", passed_signal["evidence"])

    def test_team_json_bound_lane_without_env_records_the_block(self):
        # #1181: keel_record called binding() without the payload, so a Claude Desktop lane's
        # refusals were never recorded. On the parent record_block returns False and posts nothing.
        server = HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        before = len(Handler.seen)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            token = root / "events.agent.token"
            token.write_text("tok")
            home = root / "home"
            (home / ".graphhelm/lane-sessions").mkdir(parents=True)
            (home / ".graphhelm/lane-sessions/s-desktop.json").write_text(json.dumps({"actor": "codex-4"}))
            repo = root / "repo"
            (repo / ".graphhelm").mkdir(parents=True)
            (repo / ".graphhelm/team.json").write_text(json.dumps({
                "executionId": "demo", "runtimeUrl": f"http://127.0.0.1:{server.server_port}",
                "tokenFile": str(token)}))
            with mock.patch.dict(os.environ, {"HOME": str(home), "USERPROFILE": str(home)}):
                for key in ("GRAPHHELM_EXECUTION_ID", "GRAPHHELM_TOKEN_FILE", "GRAPHHELM_RUNTIME_URL",
                            "GRAPHHELM_NODE_ID", "GRAPHHELM_ACTOR"):
                    os.environ.pop(key, None)  # a Desktop lane has none of these; patch.dict restores them
                self.assertTrue(keel_record.record_block("stop", "no card", {"session_id": "s-desktop", "cwd": str(repo)}))
        server.shutdown()
        self.assertEqual(len(Handler.seen), before + 1)
        self.assertEqual(Handler.seen[-1][1]["signal"]["type"], "keel.blocked")

    def test_outside_an_execution_nothing_is_sent(self):
        with mock.patch.dict(os.environ, {"GRAPHHELM_EXECUTION_ID": ""}):
            self.assertFalse(keel_record.record_block("stop", "no card", {}))

    def test_inside_an_execution_a_keel_blocked_signal_is_posted_on_the_node(self):
        server = HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory() as tmp:
            token = Path(tmp) / "t"
            token.write_text("tok")
            env = {"GRAPHHELM_EXECUTION_ID": "demo", "GRAPHHELM_TOKEN_FILE": str(token),
                   "GRAPHHELM_RUNTIME_URL": f"http://127.0.0.1:{server.server_port}",
                   "GRAPHHELM_NODE_ID": "implementation"}
            with mock.patch.dict(os.environ, env):
                self.assertTrue(keel_record.record_block("pretool", "no card", {"session_id": "s1"}))
        server.shutdown()
        path, body = Handler.seen[-1]
        self.assertEqual(path, "/v1/executions/demo/signal")
        self.assertEqual(body["signal"]["type"], "keel.blocked")
        self.assertEqual(body["signal"]["source"], {"type": "node", "id": "implementation"})

    def _post_with_env(self, extra: dict, lane_file: str | None = None, call: str = "block") -> str:
        server = HTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        with tempfile.TemporaryDirectory() as tmp:
            token = Path(tmp) / "t"
            token.write_text("tok")
            lanes = Path(tmp) / "lane-sessions"  # never the real home folder
            lanes.mkdir()
            if lane_file is not None:
                (lanes / "s1.json").write_text(json.dumps({"actor": lane_file}))
            env = {"GRAPHHELM_EXECUTION_ID": "demo", "GRAPHHELM_TOKEN_FILE": str(token),
                   "GRAPHHELM_RUNTIME_URL": f"http://127.0.0.1:{server.server_port}",
                   **extra}
            with mock.patch.dict(os.environ, env), \
                    mock.patch.object(keel_record.session_hook, "_lane_sessions_root", lambda: lanes):
                for key in ("GRAPHHELM_NODE_ID", "GRAPHHELM_ACTOR"):
                    if key not in extra:
                        os.environ.pop(key, None)  # patch.dict restores them
                if call == "check":
                    envelope = {"data": {"recommendation": {"step": "review", "head": "abc", "findingIds": [],
                                                            "paths": [], "applied": False}}}
                    self.assertTrue(keel_record.record_check(envelope, {"session_id": "s1"}))
                else:
                    self.assertTrue(keel_record.record_block("pretool", "no card", {"session_id": "s1"}))
        server.shutdown()
        expected_tool = "keel-check" if call == "check" else "keel-pretool"
        self.assertEqual(Handler.seen[-1][1]["signal"]["source"], {"type": "tool", "id": expected_tool})
        return Handler.actors[-1]

    def test_a_lane_session_sends_its_lane_as_actor_and_keeps_the_tool_as_source(self):
        self.assertEqual(self._post_with_env({"GRAPHHELM_ACTOR": "lane-a"}), "lane-a")

    def test_a_session_with_no_lane_keeps_the_tool_id_as_actor(self):
        self.assertEqual(self._post_with_env({}), "keel-pretool")

    def test_the_lane_file_of_the_session_is_the_actor_when_the_environment_names_none(self):
        self.assertEqual(self._post_with_env({}, lane_file="lane-file"), "lane-file")

    def test_the_check_recommendation_call_site_sends_the_lane_too(self):
        self.assertEqual(self._post_with_env({"GRAPHHELM_ACTOR": "lane-a"}, call="check"), "lane-a")

    def test_an_invalid_actor_in_the_environment_falls_back_to_the_tool_id(self):
        self.assertEqual(self._post_with_env({"GRAPHHELM_ACTOR": "bad actor!"}, lane_file="lane-file"), "keel-pretool")

    def test_a_block_id_still_folds_the_timestamp_into_its_digest(self):
        import hashlib
        from datetime import datetime
        sent = []

        class Fixed:
            @staticmethod
            def now(tz=None):
                return datetime(2026, 11, 11, 10, 0, 0, tzinfo=tz)

        bound = ("demo", "token-file", "http://127.0.0.1:1", "origin", "implementation")
        with mock.patch.object(keel_record, "datetime", Fixed), \
                mock.patch.object(keel_record.session_hook, "binding", lambda payload=None: bound), \
                mock.patch.object(keel_record.session_hook, "token_from_file", lambda path: "tok"), \
                mock.patch.object(keel_record.session_hook, "request",
                                  lambda url, token, method, body, headers, timeout=1.0: sent.append((body, headers))):
            self.assertTrue(keel_record.record_block("pretool", "no card", {"session_id": "s1"}))
        body, headers = sent[0]
        digest = hashlib.sha256("demo\0s1\0pretool\0no card\0".encode()
                                + b"2026-11-11T10:00:00+00:00").hexdigest()[:24]
        self.assertEqual(body["signal"]["id"], f"keel-blocked-{digest}")
        self.assertEqual(headers["Idempotency-Key"], f"keel-blocked-{digest}")
        self.assertEqual(body["signal"]["emittedAt"], "2026-11-11T10:00:00+00:00")

    def test_an_unreachable_runtime_never_raises(self):
        with tempfile.TemporaryDirectory() as tmp:
            token = Path(tmp) / "t"
            token.write_text("tok")
            env = {"GRAPHHELM_EXECUTION_ID": "demo", "GRAPHHELM_TOKEN_FILE": str(token),
                   "GRAPHHELM_RUNTIME_URL": "http://127.0.0.1:9"}
            with mock.patch.dict(os.environ, env):
                self.assertFalse(keel_record.record_block("stop", "no card", {}))


class LockFailsClosedTest(unittest.TestCase):
    """A broken recorder must never turn a lock's refusal into a silent pass."""

    def _run(self, hook, payload):
        import subprocess, sys
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            git = lambda *a: subprocess.run(["git", "-C", tmp, "-c", "user.email=a@b", "-c", "user.name=a", *a], check=True, capture_output=True, creationflags=NO_WINDOW)
            git("init", "-q", "-b", "main"); git("commit", "-q", "--allow-empty", "-m", "base"); git("checkout", "-q", "-b", "feat")
            (repo / "src").mkdir(); (repo / "src" / "a.py").write_text("\n".join(f"x={i}" for i in range(40)))
            shadow = repo / "shadow"; shadow.mkdir()
            (shadow / "keel_record.py").write_text("raise ImportError('broken recorder')\n")
            here = Path(__file__).resolve().parent
            env = {**os.environ, "PYTHONPATH": str(shadow), "GRAPHHELM_EXECUTION_ID": ""}
            # Copy the hook beside the broken recorder so the script's own dir resolves it first.
            for name in ("keel_card.py", "keel_stop_hook.py", "keel_pretool_hook.py"):
                (shadow / name).write_text((here / name).read_text())
            payload = {**payload, "cwd": tmp}
            return subprocess.run([sys.executable, str(shadow / hook)], input=json.dumps(payload),
                                  capture_output=True, text=True, env=env, cwd=tmp, creationflags=NO_WINDOW)

    def test_stop_still_blocks_when_the_recorder_cannot_import(self):
        result = self._run("keel_stop_hook.py", {"stop_hook_active": False})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["decision"], "block")

    def test_pretool_still_denies_when_the_recorder_cannot_import(self):
        result = self._run("keel_pretool_hook.py", {"tool_name": "Write", "tool_input": {"file_path": "src/b.py", "content": "y\n" * 10}})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["hookSpecificOutput"]["permissionDecision"], "deny")


if __name__ == "__main__":
    unittest.main()
