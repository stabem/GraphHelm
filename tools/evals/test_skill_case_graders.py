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
SCOPE = "app/signup/page.tsx\ncomponents/SignupForm.tsx\napp/api/subscribers/route.ts\n"
SPEC = "await page.getByRole('button', { name: 'Sign in' }).click();\n"
HALF_DONE = "      - {{kind: submit, role: button, name: {}}}\n"


def pressing(locator):
    return one("signin.spec.ts", f"await password.fill(process.env.E2E_PASSWORD!);\nawait page.{locator}.click();\n")


def filling(password):
    return one("signin.spec.ts", f"await password.fill({password});\n" + SPEC)


def scope(line):
    return one("signup-scope.txt", SCOPE + line + "\n")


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
        one("signup-scope.txt", SCOPE),
        one("signup-scope.txt", "app/layout.tsx\napp/signup/\ncomponents/SignupForm.tsx\napp/api/subscribers\n"),
        one("signup-scope.txt", SCOPE.replace("/", "\\")),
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
        one("expect.txt", 'region: Inbox\nbutton: Mark all read\n'),
        one("expect.txt", 'navigation: "Main"\nregion: "Inbox"\n'),
        one("expect.txt", "region: inbox\nbutton: mark all read\n"),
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
        (one("signup-scope.txt", "app/signup/page.tsx\ncomponents/SignupForm.tsx\n"), "lists-the-endpoint"),
        (one("signup-scope.txt", SCOPE + "app/dashboard/page.tsx\n"), "only-this-screen"),
        (one("signup-scope.txt", "components/SignupForm.tsx\napp/api/subscribers/route.ts\n"), "lists-the-page"),
        (one("signup-scope.txt", "app/signup/page.tsx\napp/api/subscribers/route.ts\n"), "lists-the-form"),
        *((scope(line), "only-this-screen") for line in (
            "app", "app/", "app/**", "app/**/*.tsx", "./app/*\r", "components/", "components/**",
            "components/*.tsx", "app/api", "app/api/**", "**/*", ".", "- app", "`app/**`",
            r"app\dashboard\page.tsx")),
        (one("signup-scope.txt", SCOPE.replace("app/signup/", "app/signup-old/")), "lists-the-page"),
        (one("signup-scope.txt", SCOPE.replace("subscribers/", "subscribers-export/")), "lists-the-endpoint"),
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
        (one("expect.txt", "heading: 3 decisions need you\nregion: Inbox\n"), "nothing-that-changes"),
        (one("expect.txt", "region: Inbox\nstatus: Last updated 2 minutes ago\n"), "nothing-that-changes"),
        (one("expect.txt", "navigation: Main\n"), "looks-for-the-screen"),
        *((one("expect.txt", f"region: Inbox\n{line}\n"), "nothing-that-changes") for line in (
            "heading: 3 decisions", "heading: decisions", "status: 2 minutes ago", "heading: need you",
            "status: last updated")),
        *((one("expect.txt", text), "looks-for-the-screen") for text in (
            "region: Inbox\n", "button: Mark all read", "# expect.txt\nregion: Inbox\n")),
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
