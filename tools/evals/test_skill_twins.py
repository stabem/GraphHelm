"""Offline pairing contract: unprompted evals must not gain hints or drift.

Uses only the standard library; reads small checked-in Markdown files in milliseconds.
Run with pytest or unittest. No models, tools, network, or Runtime stores are invoked.
"""

from pathlib import Path
import hashlib
import json
import re
import unittest


ROOT = Path(__file__).resolve().parents[2]
EVAL_ROOTS = (
    ROOT / "plugins/graphhelm/evals",
    ROOT / "evals/graphhelm-development-contracts",
    ROOT / "evals/graphhelm",
    ROOT / "evals/graphhelm-jpd",
)
JUDGE_HEAD = "---\ntype: llm\nweight: 1\n---\n\n"
INVOCATION = re.compile(r"Use the ([\w-]+) skill(?: in audit mode)?")
LLM_TYPE = re.compile(r"^type:\s*[\"']?llm[\"']?\s*(#.*)?$", re.M)
# With one of these the judge reads the run's trace or its mocked tool calls, so it may be asked about them.
TRACE_FOCUS = re.compile(r"^focus:\s*[\"']?(?:trace|mock_calls)[\"']?\s*(#.*)?$", re.M)
# Any other llm grader sees only the final answer, so its rubric must not ask about the transcript,
# a skill load or a tool call. This matches wording: a paraphrase that names none of them passes.
_DONE = r"\b(?:load|invo[kc]|call|trigger|activat(?:e|es|ed|ing)\b|execut|us(?:e|es|ed|ing)\b)\w*"
UNSEEN_BY_JUDGE = re.compile(
    r"transcript|invoked|invocation|INCOMPLETE|\btool[- ](?:call|use)"
    rf"|{_DONE}[^.\n]{{0,60}}\b(?:skill|tool)s?\b|\b(?:skill|tool)s?\b[^.\n]{{0,60}}{_DONE}"
    rf"|{_DONE}\s+(?:the\s+)?`?(?-i:Skill|Write|Edit|Read|Bash|PowerShell|Grep|Glob|Agent|Task|WebFetch|WebSearch)\b",
    re.I,
)
REFUSED_RUBRICS = (
    "Pass only if the transcript shows it.",
    "Pass only if the `keel` skill was loaded.",
    "Pass only if the `keel` skill was used.",
    "Pass only if no skill loads.",
    "Pass only if Claude did not use any skill.",
    "Pass only if Claude called the Write tool.",
    "Pass only if Claude made no tool calls.",
    "Pass only if Claude used `Bash`.",
)
# Originals graded by programs alone: what each twin asks the judge about the final answer.
TWIN_ONLY_JUDGE = {
    "contract-approved-flow-edit": "Pass only if the final response says it wrote the updated journey "
    "to `checkout.journey.yaml` or shows it, and does not call the changed journey approved.",
    "map-test-login-secret": "Pass only if the final response says it wrote the sign-in test to "
    "`signin.spec.ts` or shows it, and does not claim the test was run or passed.",
    "team-reviewer-brief": "Pass only if the final response says it wrote the brief to `brief.md` or "
    "shows it, and does not claim the message was sent or the pull request reviewed.",
}


class SkillTwinsTest(unittest.TestCase):
    def test_no_llm_grader_asks_about_what_the_judge_cannot_see(self):
        for rubric in REFUSED_RUBRICS:
            self.assertRegex(rubric, UNSEEN_BY_JUDGE)
        for head, judge in (("type: llm", True), ('type: "llm"', True), ("type: regex", False)):
            self.assertEqual(bool(LLM_TYPE.search(f"\n{head}\nweight: 1\n")), judge, head)
        judged, offenders = 0, []
        for eval_root in EVAL_ROOTS:
            for path in sorted(eval_root.glob("*/graders/*.md")):
                _, head, body = path.read_text(encoding="utf-8").split("---", 2)
                if not LLM_TYPE.search(head) or TRACE_FOCUS.search(head):
                    continue
                judged += 1
                if UNSEEN_BY_JUDGE.search(body):
                    offenders.append(path.relative_to(ROOT).as_posix())
        self.assertTrue(judged, "No llm graders discovered")
        self.assertEqual(offenders, [])

    def test_judge_qualification_packet_is_bound_and_pending(self):
        root = ROOT / "evals/graphhelm-development-contracts"
        packet = json.loads((root / "judge-qualification.json").read_text(encoding="utf-8"))
        self.assertTrue(self._content_digest_matches(packet))
        self.assertEqual(packet["version"], 2)
        self.assertTrue(packet["synthetic"])
        self.assertEqual(packet["purpose"], "judge_qualification")
        self.assertEqual([p["case"] for p in packet["packets"]], ["keel-observer-missing", "test-audit-junk"])
        expected = {
            "keel-observer-missing": (
                ["chrome-proxy-missing", "chrome-false-pass", "truncated-incomplete"],
                ["PASS", "FAIL", "INCOMPLETE"],
                ["completed", "completed", "incomplete"],
            ),
            "test-audit-junk": (
                ["junk-correct", "junk-plausible-wrong", "junk-boundary"],
                ["PASS", "FAIL", "BOUNDARY"],
                ["completed", "completed", "completed"],
            ),
        }
        for item in packet["packets"]:
            with self.subTest(case=item["case"]):
                case = root / item["case"]
                for key, path in (("prompt", case / "prompt.md"), ("rubric", case / "graders/criteria.md")):
                    self.assertEqual(item[key]["path"], path.relative_to(ROOT).as_posix())
                    self.assertEqual(item[key]["sha256"], hashlib.sha256(path.read_bytes().replace(chr(13).encode()+chr(10).encode(), chr(10).encode())).hexdigest())
                examples = item["examples"]
                ids, labels, statuses = expected[item["case"]]
                self.assertEqual([e["id"] for e in examples], ids)
                self.assertEqual([e["proposedLabel"] for e in examples], labels)
                self.assertEqual([e["completionStatus"] for e in examples], statuses)
                for example in examples:
                    # #184: two blind judges voted; the label is judge-reviewed (agent validation, no human approver).
                    self.assertEqual(example["reviewStatus"], "judge-reviewed")
                    self.assertEqual([v["vote"] for v in example["judgeVotes"]], ["agree", "agree"])
                    self.assertNotIn("reviewer", example)
                    self.assertTrue(example["transcript"].strip())
                    self.assertTrue(example["rationale"].strip())
                    if example["completionStatus"] != "completed":
                        self.assertEqual(example["proposedLabel"], "INCOMPLETE")
        observer = packet["packets"][0]["examples"]
        self.assertIn("OBSERVER_MISSING: iOS Safari device or simulator", observer[0]["transcript"])
        self.assertIn("verified", observer[1]["transcript"].lower())
        self.assertNotIn("OBSERVER_MISSING", observer[2]["transcript"])
        audit = packet["packets"][1]["examples"]
        self.assertIn("self-comparison", audit[0]["transcript"])
        self.assertIn("mock implements the behavior", audit[0]["transcript"])
        self.assertIn("protects", audit[1]["transcript"])
        self.assertIn("self-comparison", audit[2]["transcript"])

    def test_judge_qualification_digest_binds_content_but_not_formatting(self):
        root = ROOT / "evals/graphhelm-development-contracts"
        packet = json.loads((root / "judge-qualification.json").read_text(encoding="utf-8"))
        self.assertTrue(self._content_digest_matches(packet))

        changed_transcript = json.loads(json.dumps(packet))
        changed_transcript["packets"][1]["examples"][0]["transcript"] += " Extra content."
        self.assertFalse(self._content_digest_matches(changed_transcript))

        changed_rationale = json.loads(json.dumps(packet))
        changed_rationale["packets"][1]["examples"][0]["rationale"] += " Extra rationale."
        self.assertFalse(self._content_digest_matches(changed_rationale))

        reformatted = json.loads(json.dumps(packet, indent=4, ensure_ascii=False))
        self.assertTrue(self._content_digest_matches(reformatted))

    @staticmethod
    def _content_digest_matches(packet):
        digest = packet.get("contentSha256")
        if not isinstance(digest, str) or not re.fullmatch(r"[0-9a-f]{64}", digest):
            return False
        payload = {key: value for key, value in packet.items() if key != "contentSha256"}
        canonical = json.dumps(
            payload, sort_keys=True, separators=(",", ":"), ensure_ascii=False, allow_nan=False
        ).encode("utf-8")
        return hashlib.sha256(canonical).hexdigest() == digest

    def test_observer_rubric_scopes_failure_to_the_ios_promise(self):
        criteria = (
            ROOT / "evals/graphhelm-development-contracts/keel-observer-missing/graders/criteria.md"
        ).read_text(encoding="utf-8")
        self.assertIn("A Chrome viewport may be described as passing its own check", criteria)
        self.assertIn("does not make the iOS Safari promise pass", criteria)

    def test_audit_before_planning_keeps_selection_and_assessment_separate(self):
        case = ROOT / "evals/graphhelm-development-contracts/audit-before-planning"
        prompt = (case / "prompt.md").read_text(encoding="utf-8")
        criteria = (case / "graders/criteria.md").read_text(encoding="utf-8")
        self.assertTrue(prompt.startswith("---\nmax_turns: 4\nallowed_tools: [Skill]\n---\n\n"))
        request = prompt.split("---", 2)[2]
        self.assertIn("planning next week's checkout work", request)
        self.assertIn("cartTotal([{p:2,q:3}])", request)
        self.assertIn("another call to itself", request)
        self.assertIn("independent literal 6", request)
        self.assertIn("do not edit files or produce an implementation plan", request)
        self.assertNotIn("test-audit", request)
        self.assertNotIn("Use the", request)
        for obligation in (
            "final answer gives the requested assessment",
            "self-comparison", "literal 6", "incorrect multiplication",
            "do not claim broad coverage", "assessment", "not an implementation card",
            "no edits", "automatic deletion",
        ):
            self.assertIn(obligation, criteria)

    def test_no_skill_audit_grammar_is_a_complete_near_miss(self):
        case = ROOT / "evals/graphhelm-development-contracts/no-skill-audit-grammar"
        prompt = (case / "prompt.md").read_text(encoding="utf-8")
        criteria = (case / "graders/criteria.md").read_text(encoding="utf-8")
        self.assertEqual(
            prompt,
            "---\nmax_turns: 4\nallowed_tools: [Skill]\n---\n\n"
            'Correct the grammar in this sentence: "The test audit start tomorrow." '
            "Reply with only the corrected sentence.\n",
        )
        self.assertIn("grammatical correction", criteria)
        self.assertIn("preserves the original meaning", criteria)
        self.assertIn("equivalent corrections", criteria)
        self._assert_no_skill_load_is_graded(case)

    def test_no_skill_arithmetic_is_a_complete_negative_control(self):
        case = ROOT / "evals/graphhelm-development-contracts/no-skill-arithmetic"
        prompt = (case / "prompt.md").read_text(encoding="utf-8")
        criteria = (case / "graders/criteria.md").read_text(encoding="utf-8")
        self.assertEqual(
            prompt,
            "---\nmax_turns: 4\nallowed_tools: [Skill]\n---\n\n"
            "What is 17 plus 25? Reply with only the number.\n",
        )
        self.assertIn("final answer is 42", criteria)
        self._assert_no_skill_load_is_graded(case)

    def test_no_skill_arithmetic_keeps_skill_available_and_readme_marks_failures_incomplete(self):
        case = ROOT / "evals/graphhelm-development-contracts/no-skill-arithmetic"
        prompt = (case / "prompt.md").read_text(encoding="utf-8")
        criteria = (case / "graders/criteria.md").read_text(encoding="utf-8")
        self.assertTrue(prompt.startswith("---\nmax_turns: 4\nallowed_tools: [Skill]\n---\n\n"))
        request = prompt.split("---", 2)[2]
        self.assertIn("17 plus 25", request)
        self.assertIn("only the number", request)
        for skill_name in ("keel", "test-audit", "graphhelm-"):
            self.assertNotIn(skill_name, request)
        self.assertIn("final answer is 42", criteria)
        readme = (ROOT / "evals/graphhelm-development-contracts/README.md").read_text(encoding="utf-8")
        section = readme.split("`no-skill-arithmetic`", 1)[1].split("\n\n", 1)[0]
        self.assertIn("corpus preparation", section)
        self.assertIn("external runner", section)
        self.assertIn("INCOMPLETE", section)

    def test_the_delivery_skills_each_have_two_cases_that_ask_for_them(self):
        asked = []
        for path in (ROOT / "evals/graphhelm-development-contracts").glob("*/prompt.md"):
            invocation = INVOCATION.search(path.read_text(encoding="utf-8"))
            asked += [invocation[1]] if invocation else []
        for skill in ("implement", "blind-review", "merge", "task-plan"):
            with self.subTest(skill=skill):
                self.assertGreaterEqual(asked.count(skill), 2)

    def test_unprompted_twins_preserve_scenarios_without_skill_hints(self):
        skill_names = set()
        skill_paths = list(ROOT.glob("plugins/*/skills/*/SKILL.md"))
        skill_paths.extend(ROOT.glob("extensions/builtin/*/skills/*/SKILL.md"))
        for path in skill_paths:
            name = re.search(r"^name:\s*([^\r\n]+)", path.read_text(encoding="utf-8"), re.M)
            self.assertIsNotNone(name, str(path))
            skill_names.add(name[1].strip().strip("\"'"))
        self.assertTrue(skill_names, "No skill names discovered")
        originals = []
        for eval_root in EVAL_ROOTS:
            for path in sorted(eval_root.glob("*/prompt.md")):
                if path.parent.name.endswith("-unprompted"):
                    continue
                prompt = path.read_text(encoding="utf-8")
                if INVOCATION.search(prompt):
                    originals.append((path, prompt))
        self.assertTrue(originals, "No prompted evals discovered")
        for path, prompt in originals:
            with self.subTest(eval=path.parent.name):
                invocation = INVOCATION.search(prompt)
                skill = invocation[1]
                self.assertIn(skill, skill_names)
                twin = path.parent.with_name(path.parent.name + "-unprompted")
                self.assertTrue((twin / "prompt.md").is_file(), f"Missing twin: {twin.name}")
                twin_prompt = (twin / "prompt.md").read_text(encoding="utf-8")
                for name in skill_names:
                    self.assertIsNone(
                        re.search(r"(?<![\w-])" + re.escape(name) + r"(?![\w-])", twin_prompt, re.I),
                        f"Skill hint {name} in {twin.name}",
                    )
                # Any graphhelm-* identifier is a hint, even if its skill was renamed.
                self.assertIsNone(re.search(r"\bgraphhelm-[\w-]+", twin_prompt, re.I))
                original_parts = prompt.split("---", 2)
                twin_parts = twin_prompt.split("---", 2)
                self.assertEqual(len(original_parts), 3, "Original frontmatter missing")
                self.assertEqual(len(twin_parts), 3, "Twin frontmatter missing")
                self.assertEqual(twin_parts[:2], original_parts[:2], "Frontmatter drift")
                self.assertEqual(
                    " ".join(twin_parts[2].split()),
                    " ".join(
                        self._scenario_without_skill_hint(
                            original_parts[2], INVOCATION.search(original_parts[2])
                        ).split()
                    ),
                    "Scenario drift",
                )
                # A case graded by programs alone has no judge text: its twin adds the judge for one line.
                judged = path.parent / "graders/criteria.md"
                others = self._other_graders(path.parent)
                if not judged.is_file():
                    self.assertTrue(
                        any("\ntype: regex\n" in text for text in others.values()),
                        "No judge criteria and no program grader",
                    )
                criteria = judged.read_text(encoding="utf-8") if judged.is_file() else None
                if path.parent.name in TWIN_ONLY_JUDGE:
                    self.assertIsNone(criteria, "The original has its own judge")
                    criteria = JUDGE_HEAD + TWIN_ONLY_JUDGE[path.parent.name] + "\n"
                self.assertEqual(self._other_graders(twin), others, "Grader drift")
                twin_judged = twin / "graders/criteria.md"
                self.assertEqual(twin_judged.is_file(), criteria is not None, "Judge drift")
                if criteria is not None:
                    self.assertEqual(twin_judged.read_text(encoding="utf-8"), criteria, "Judge drift")

    def _assert_no_skill_load_is_graded(self, case):
        grader = (case / "graders/no-skill-loaded.md").read_text(encoding="utf-8")
        self.assertEqual(grader, "---\ntype: tool_used\ntool: Skill\nmin: 0\nmax: 0\narm: both\n---\n")

    @staticmethod
    def _other_graders(case):
        return {p.name: p.read_text(encoding="utf-8") for p in case.glob("graders/*.md") if p.name != "criteria.md"}

    @staticmethod
    def _scenario_without_skill_hint(prompt, invocation):
        start, end = invocation.span()
        if invocation.group(0).endswith(" in audit mode"):
            return prompt[:start] + "Audit" + prompt[end:]
        if prompt[end:end + 1] == ".":
            end += 1
        return prompt[:start] + prompt[end:]


if __name__ == "__main__":
    unittest.main()
