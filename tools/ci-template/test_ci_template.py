#!/usr/bin/env python3
"""Keep the copyable CI file honest: safe defaults, and only commands and flags the CLI has."""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
TEMPLATE = Path(__file__).with_name("graphhelm-check.yml")
ARGS = (ROOT / "apps/cli/src/args.rs").read_text(encoding="utf-8")

# Each command the template may run, and where args.rs declares its flags: (start, end) markers.
# This reads the source text; it does not run the binary built at GRAPHHELM_REV.
FLAG_BLOCKS = {
    "keel check": ("pub enum KeelCommand {", "\n    Check {", "\n    },"),
    "journey flows": ("pub struct JourneyFlowsArgs {", "", "\n}"),
    "journey replay": ("pub struct JourneyReplayArgs {", "", "\n}"),
    "setup": ("pub struct AdoptionSetupArgs {", "", "\n}"),
}


# The graphhelm the step scripts meet: the classification, the card check's exit code and the flow list.
STAND_IN = r'''#!/bin/sh
case "$*" in
  *"journey flows"*) cat "$RUNNER_TEMP/flows-said.json" ;;
  *--card*) exit "$CARD_EXIT" ;;
  *) echo '{"data": {"cardGuidance": {"kind": "'"$KIND"'"}}}' ;;
esac
'''


def bash() -> str:
    if os.name != "nt":
        return shutil.which("bash")
    exec_path = subprocess.run(["git", "--exec-path"], capture_output=True, text=True, check=True, timeout=30,
                               creationflags=subprocess.CREATE_NO_WINDOW).stdout.strip()
    return str(Path(exec_path).parents[2] / "bin" / "bash.exe")  # Git's bash, never the WSL launcher


def run_step(script: str, root: Path, **env: str) -> subprocess.CompletedProcess:
    """One step's script as the runner runs it (`bash -eo pipefail`), with the stand-in graphhelm."""
    bin_folder = root / "bin"
    bin_folder.mkdir(exist_ok=True)
    for name, text in {"graphhelm": STAND_IN,
                       "python3": f'#!/bin/sh\nexec "{Path(sys.executable).as_posix()}" "$@"\n'}.items():
        (bin_folder / name).write_bytes(text.encode())
        (bin_folder / name).chmod(0o755)
    env = dict(os.environ, PATH=str(bin_folder) + os.pathsep + os.environ["PATH"], RUNNER_TEMP=root.as_posix(),
               GITHUB_OUTPUT=(root / "output").as_posix(), GITHUB_STEP_SUMMARY=(root / "summary").as_posix(), **env)
    return subprocess.run([bash(), "-eo", "pipefail", "-c", script], cwd=root, env=env, capture_output=True,
                          text=True, timeout=120,
                          creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0)


def declared_flags(command: str) -> set[str]:
    outer, inner, end = FLAG_BLOCKS[command]
    block = ARGS[ARGS.index(outer):]
    block = block[block.index(inner):]
    block = block[: block.index(end)]
    fields = re.findall(r"^\s+(?:pub )?([a-z_]+):", block, re.M)
    renamed = re.findall(r'long = "([a-z-]+)"', block)
    return {"--" + name.replace("_", "-") for name in fields} | {"--" + name for name in renamed} | {"--json"}


class CiTemplate(unittest.TestCase):
    def setUp(self) -> None:
        self.text = TEMPLATE.read_text(encoding="utf-8")
        self.workflow = yaml.safe_load(self.text)
        self.job = self.workflow["jobs"]["graphhelm"]
        self.scripts = [step["run"] for step in self.job["steps"] if "run" in step]

    def test_it_can_only_read_and_holds_no_secret(self) -> None:
        self.assertEqual(self.workflow["permissions"], {"contents": "read"})
        for job in self.workflow["jobs"].values():
            self.assertNotIn("permissions", job)
            self.assertIsInstance(job["timeout-minutes"], int)
        self.assertNotIn("secrets.", self.text)
        # PyYAML reads the key `on` as the boolean True.
        self.assertEqual(list(self.workflow[True]), ["pull_request"])

    def test_every_action_and_graphhelm_itself_are_pinned_by_full_sha(self) -> None:
        actions = [step["uses"] for step in self.job["steps"] if "uses" in step]
        self.assertTrue(actions)
        for action in actions:
            self.assertRegex(action, r"^actions/[a-z-]+@[0-9a-f]{40}$")
        self.assertRegex(self.workflow["env"]["GRAPHHELM_REV"], r"^[0-9a-f]{40}$")

    def test_no_event_text_is_pasted_into_a_shell(self) -> None:
        for script in self.scripts:
            self.assertNotIn("${{", script)

    def step(self, name: str) -> dict:
        return next(step for step in self.job["steps"] if step.get("name") == name)

    def test_a_card_is_read_only_when_one_is_owed_or_written(self) -> None:
        script = self.step("Keel check")["run"]
        rows = {  # body, classification, exit of the check with the card -> exit of the step, what it says
            "docs, a line that only starts like a card": ("Scope of this is small", "summary_only", 3, 0,
                                                          "checked without one"),
            "docs, a card with a finding": ("Scope: `a.py`", "summary_only", 2, 2, ""),
            "docs, no card": ("words", "summary_only", 9, 0, "No card is owed"),
            "code, a card that cannot be read": ("words", "bounded_code", 3, 3, "::error::Keel could not read"),
            "code, a clean card": ("Scope: `a.py`", "bounded_code", 0, 0, "")}
        for name, (body, kind, card_exit, ends, says) in rows.items():
            with self.subTest(name), tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
                done = run_step(script, Path(folder), PR_BODY=body, BASE_SHA="a" * 40, HEAD_SHA="b" * 40,
                                KIND=kind, CARD_EXIT=str(card_exit))
                self.assertEqual(done.returncode, ends, done.stdout + done.stderr)
                self.assertIn(says, done.stdout)
                self.assertNotIn("Docs-only", done.stdout)

    def test_the_browser_is_installed_only_for_a_journey_that_opens_one(self) -> None:
        script = self.step("List approved journeys")["run"]
        self.assertEqual(self.step("Install the browser observer")["if"], "steps.journeys.outputs.browser == '1'")
        rows = {"commands only": ({"a": ["process"], "b": ["process", "process"]}, "0"),
                "one calls HTTP": ({"a": ["process"], "b": ["http", "process"]}, "1"),
                "one opens a page": ({"a": ["process"], "b": ["browser"]}, "1"),
                "a contract is missing": ({"a": None}, "1"),
                "no journey": ({}, "0")}
        for name, (journeys, browser) in rows.items():
            with self.subTest(name), tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
                root = Path(folder)
                (root / ".graphhelm" / "journeys").mkdir(parents=True)
                for flow, needs in journeys.items():
                    if needs is not None:
                        (root / ".graphhelm" / "journeys" / f"{flow}.json").write_text(json.dumps(
                            {"promises": [{"requiredObserverCapability": need} for need in needs]}), encoding="utf-8")
                flows = [{"id": flow, "status": "approved"} for flow in journeys]
                (root / "flows-said.json").write_text(json.dumps({"data": {"flows": flows}}), encoding="utf-8")
                done = run_step(script, root)
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
                self.assertIn(f"browser={browser}", (root / "output").read_text(encoding="utf-8").splitlines())

    def test_every_graphhelm_command_and_flag_exists_in_the_cli(self) -> None:
        seen = set()
        for script in self.scripts:
            for line in script.replace("\\\n", " ").splitlines():
                found = re.search(r"(?:^\s*|[{|;]\s*)graphhelm (.*)", line)
                if not found:
                    continue
                words = shlex.split(re.split(r"\s(?:\|\||[|<>]|2>)", found.group(1))[0], comments=True)
                plain = [word for word in words if word != "--json"]
                command = next((name for name in FLAG_BLOCKS if plain[: len(name.split())] == name.split()), None)
                self.assertIsNotNone(command, f"unknown command: graphhelm {found.group(1)}")
                flags = {word for word in words if word.startswith("--")}
                self.assertEqual(flags - declared_flags(command), set(), command)
                seen.add(command)
        self.assertEqual(seen, set(FLAG_BLOCKS))


if __name__ == "__main__":
    unittest.main()
