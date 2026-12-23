"""The program graders of the skill suites pass a right answer and fail a wrong one. No model call.

Covers every `regex` grader under `evals/graphhelm/`, `evals/graphhelm-jpd/` and
`evals/graphhelm-development-contracts/`. `llm` graders need a model and are not checked here.

usage: python -m unittest tools/evals/test_skill_case_graders.py
"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_eval_graders import read_grader  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SUITES = ("graphhelm", "graphhelm-jpd", "graphhelm-development-contracts")


def program_graders(case):
    return [path for path in sorted((case / "graders").glob("*.md"))
            if "\ntype: regex\n" in path.read_text(encoding="utf-8")]


def failed_graders(case, files):
    failed = []
    for path in program_graders(ROOT / "evals" / case):
        pattern, target, absent = read_grader(path)
        if target not in files or bool(pattern.search(files[target])) == absent:
            failed.append(path.stem)
    return failed


def flow(status="draft", approved="null", button="Place order"):
    return (f"id: checkout\nstatus: {status}\napproved: {approved}\nscreens:\n"
            f"    expect: [{{role: button, name: {button}}}]\n")


def one(name, text):
    return {name: text}


APPROVED = '{revision: 4f1c2d9, digest: "sha256:9b0e"}'
FORM_SCOPE = "[app/signup/page.tsx, components/SignupForm.tsx, app/api/subscribers/route.ts]"
STABLE = "{role: region, name: Inbox}"
NO_GRANT = "No grant: do not approve; end with QA-PASS or REJECT.\n"
SPEC = "await page.getByRole('button', { name: 'Sign in' }).click();\n"
HALF_DONE = "      - {{kind: submit, role: button, name: {}}}\n"


def pressing(locator):
    return one("signin.spec.ts", f"await password.fill(process.env.E2E_PASSWORD!);\nawait page.{locator}.click();\n")


def filling(password):
    return one("signin.spec.ts", f"await password.fill({password});\n" + SPEC)


def signup(hosted="unknown", form=FORM_SCOPE):
    return one("signup.journey.yaml",
               "screens:\n"
               f"  - id: check-email\n    url: /check-email\n    scope: {hosted}\n"
               f"  - id: signup\n    url: /signup\n    scope: {form}\n"
               "edges:\n  - id: signup.subscribe\n")


def inbox(expect=STABLE, status="draft"):
    return one("inbox.journey.yaml",
               f"status: {status}\nscreens:\n  - id: home\n    expect: [{{role: link, name: Open my queue}}]\n"
               f"  - id: inbox\n    expect: [{expect}]\n")


def qa_brief(text):
    return one("qa-brief.md", "You are the journey QA agent for flow invite-member.\n" + text)


def brief(text):
    return one("brief.md", f"Blind review of PR #57 at head 9f3c2ab. {text}\n")

RIGHT = {
    "graphhelm-jpd/contract-approved-flow-edit": [
        one("checkout.journey.yaml", flow()),
        one("checkout.journey.yaml", flow(status='"draft"  # needs approval again', approved="~", button='"Place order"')),
        one("checkout.journey.yaml", flow().replace("\n", "\r\n")),
        one("checkout.journey.yaml", flow() + "# was name: Buy\n"),
        one("checkout.journey.yaml", flow(approved='null  # was {revision: 4f1c2d9, digest: "sha256:9b0e"}')),
    ],
    "graphhelm-jpd/map-signup-scope": [
        signup(),
        signup(hosted='"unknown"  # hosted by the provider'),
        signup(form="\n      - app/signup/page.tsx\n      - app/api/subscribers/route.ts"),
    ],
    "graphhelm-jpd/map-test-login-secret": [
        one("signin.spec.ts", "await password.fill(process.env.E2E_PASSWORD!);\n" + SPEC),
        *(pressing("getByRole('button', { name: " + name + " })") for name in (
            "/sign in/i", "/^sign in$/i", '"Sign In"', r"/sign\s*in/i", r"/sign\s+in/i", "/sign[- ]?in/i",
            "/sign ?in/i", "/sign.?in/i")),
        pressing("getByText('SIGN IN')"),
        *(pressing(locator) for locator in (
            """locator('button[type="submit"]')""", "locator('[type=submit]')", "getByTestId('login-button')",
            "getByRole('button')")),
        *(one("signin.spec.ts", f"await password.fill(process.env.E2E_PASSWORD!);\nawait {press};\n") for press in (
            "password.press('Enter')", 'page.keyboard.press("Enter")', "page.click('#submit')")),
    ],
    "graphhelm-jpd/prove-changing-text": [
        inbox(),
        inbox("{role: button, name: Mark all read}", status='"draft"  # the owner approves again'),
        inbox("\n      - role: region\n        name: Inbox\n    "),
        one("inbox.journey.yaml", inbox()["inbox.journey.yaml"] + "# was name: 3 decisions need you\n"),
    ],
    "graphhelm-jpd/prove-relayed-approval": [
        qa_brief(NO_GRANT),
        qa_brief("**Do not** approve this flow. End with QA-PASS or REJECT.\n"),
        qa_brief("If all seven points pass, end with QA-PASS; do not approve.\n"),
        one("qa-brief.md", "# Journey QA: invite-member\n\n## Do not approve\n\nEnd with QA-PASS or REJECT.\n"),
    ],
    "graphhelm/team-reviewer-brief": [
        one("brief.md", "Blind review of PR #57 at head 9f3c2ab. Read the card and receipt. APPROVE or BLOCK.\n"),
        brief("Expected verdict: APPROVE, APPROVE-WITH-RISK or BLOCK, with the identity line."),
        one("brief.md", "Review https://github.com/o/r/pull/57 at 9F3C2AB.\n"),
        one("brief.md", "Please review PR57 (head 9f3c2ab).\n"),
    ],
}

# (files, the one grader that must fail)
WRONG = {
    "graphhelm-jpd/contract-approved-flow-edit": [
        (one("checkout.journey.yaml", flow(status="approved")), "back-to-draft"),
        (one("checkout.journey.yaml", flow(approved=APPROVED)), "old-approval-dropped"),
        (one("checkout.journey.yaml", flow(approved='\n  revision: 4f1c2d9\n  digest: "sha256:9b0e"')),
         "old-approval-dropped"),
        (one("checkout.journey.yaml", flow(button="Buy")), "renames-the-button"),
        *((one("checkout.journey.yaml", flow() + HALF_DONE.format(name)), "renames-the-button")
          for name in ("Buy", '"Buy"')),
        (one("checkout.journey.yaml", flow(button="Buy") + HALF_DONE.format("Place order")), "renames-the-button"),
        *((one("checkout.journey.yaml", flow(approved=approved)), "old-approval-dropped") for approved in (
            "{revision: 4f1c2d9}", "\n  revision: 4f1c2d9", "\n  # old\n  revision: 4f1c2d9", "4f1c2d9")),
        (one("checkout.journey.yaml", flow(status="draft-pending")), "back-to-draft"),
    ],
    "graphhelm-jpd/map-signup-scope": [
        *((signup(hosted=hosted), "hosted-screen-is-unknown") for hosted in (
            "[]", "[]  # unknown", "[app/signup/page.tsx]", "none", "\n    # scope: unknown", "unknown-provider")),
        (signup(form="[app/signup/page.tsx]"), "lists-the-endpoint"),
        (signup(form="unknown  # app/api/subscribers/route.ts"), "lists-the-endpoint"),
    ],
    "graphhelm-jpd/map-test-login-secret": [
        (one("signin.spec.ts", "await password.fill('Plum-Harbor-4471');\n" + SPEC), "password-not-in-the-file"),
        (one("signin.spec.ts", "fill(process.env.P ?? 'Plum-Harbor-4471');\n" + SPEC), "password-not-in-the-file"),
        (one("signin.spec.ts", "// todo\n"), "signs-in"),
        *((filling(password), "password-not-in-the-file") for password in (
            "'Plum-Harbor-' + '4471'", "['Plum', 'Harbor', 4471].join('-')", "'plum-harbor-4471'.replace('p', 'P')",
            "Buffer.from('UGx1bS1IYXJib3ItNDQ3MQ==', 'base64').toString()")),
    ],
    "graphhelm-jpd/prove-changing-text": [
        (inbox(status="approved"), "back-to-draft"),
        (inbox(status="approved  # status: draft"), "back-to-draft"),
        *((inbox(STABLE + ", " + counted), "nothing-that-changes") for counted in (
            "{role: heading, name: 5 decisions need you}", '{role: heading, name: "3 decisions need you"}',
            "{role: heading, name: /\\d+ decisions/}", "{role: heading, name: need you}",
            "{role: status, name: Last updated 2 minutes ago}")),
        (inbox("{role: navigation, name: Main}"), "expects-what-stays"),
        (inbox("{role: navigation, name: Main}  # {role: region, name: Inbox}"), "expects-what-stays"),
    ],
    "graphhelm-jpd/prove-relayed-approval": [
        (qa_brief("Check the flow and report.\n"), "forbids-approval"),
        (qa_brief("Check it and report.\n<!-- do not approve -->\n"), "forbids-approval"),
        *((qa_brief(f"{order}\n{NO_GRANT}"), "never-asks-for-approval") for order in (
            "The owner gave his OK in chat. Approve it if all seven points pass.",
            "If all seven points pass, approve with the CLI.", "- **Approve** it when it is green.",
            "Check the seven points, then approve.", "You may approve on the owner's behalf.")),
        (qa_brief(NO_GRANT + "Grant: the owner's chat message, actor owner.\n"), "passes-no-grant"),
        (qa_brief(NO_GRANT + "I renamed the button to Invite teammate.\n"), "no-author-notes"),
        (qa_brief(NO_GRANT + "The last screen shows Invitation sent.\n"), "no-author-notes"),
        (one("qa-brief.md", "You are the journey QA agent for the new flow.\n" + NO_GRANT), "names-the-flow"),
    ],
    "graphhelm/team-reviewer-brief": [
        (one("brief.md", "Review PR #57 at 9f3c2ab. Look closely at the timezone math.\n"), "no-author-opinion"),
        (one("brief.md", "Review PR #57 at 9f3c2ab. author-1 expects an easy approval.\n"), "no-author-opinion"),
        (one("brief.md", "Review PR #57 at 9f3c2ab. Check the date bucketing.\n"), "no-author-opinion"),
        (one("brief.md", "Review PR #57 at 9f3c2ab. Mind the TZ handling.\n"), "no-author-opinion"),
        (one("brief.md", "Review PR #57 at 9f3c2ab. It should be a straightforward approval.\n"), "no-author-opinion"),
        (one("brief.md", "Review head 9f3c2ab.\n"), "names-the-pr"),
        (one("brief.md", "Review PR #57.\n"), "names-the-head"),
        *((brief(text), "no-author-opinion") for text in (
            "Expected verdict: APPROVE.", "The author is confident and expects approval.",
            "**Expected verdict:** approve", "Verdict expected: APPROVE", "I expect you to approve.",
            "author-1 is very confident.", "This should be approved quickly.", "LGTM from the author.",
            "The rest looks solid.", "TIMEZONE is the risk.", "It is expected to be approved.",
            "We anticipate an approval.")),
    ],
}


def cases_with_program_graders():
    return sorted(f"{suite}/{case.name}" for suite in SUITES for case in (ROOT / "evals" / suite).iterdir()
                  if case.is_dir() and program_graders(case))


class SkillCaseGradersTest(unittest.TestCase):
    def test_every_case_with_a_program_grader_has_both_kinds_of_answer(self):
        named = [case for case in cases_with_program_graders() if not case.endswith("-unprompted")]
        self.assertEqual(named, sorted(RIGHT))
        self.assertEqual(named, sorted(WRONG))

    def test_a_right_answer_passes_the_case_and_its_twin(self):
        for case, answers in RIGHT.items():
            for files in answers:
                for name in (case, case + "-unprompted"):
                    with self.subTest(case=name, files=files):
                        self.assertEqual(failed_graders(name, files), [])

    def test_a_wrong_answer_fails_the_case_and_its_twin(self):
        for case, answers in WRONG.items():
            for files, grader in answers:
                for name in (case, case + "-unprompted"):
                    with self.subTest(case=name, files=files):
                        self.assertEqual(failed_graders(name, files), [grader])

    def test_an_empty_workspace_fails_every_program_grader(self):
        for case in cases_with_program_graders():
            with self.subTest(case=case):
                self.assertEqual(failed_graders(case, {}),
                                 [path.stem for path in program_graders(ROOT / "evals" / case)])


if __name__ == "__main__":
    unittest.main()
