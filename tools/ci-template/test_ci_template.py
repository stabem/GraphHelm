#!/usr/bin/env python3
"""Keep the copyable CI file honest: safe defaults, and only commands and flags the CLI has."""

from __future__ import annotations

import re
import shlex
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
