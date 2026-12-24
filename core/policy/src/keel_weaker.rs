//! `keel.test.weakened`: a test that already existed gains a skip or loses assertions, and the pull
//! request body does not say why.

use crate::keel::{
    DiffFile, Finding, is_test_path, parse, shown, spellings, unclosed_comment_note,
};
use crate::keel_lines::{Language, strip, without_block_comments};

const RULE: &str = "keel.test.weakened";

const RUST_ASSERTS: [&str; 8] = [
    "assert!",
    "assert_eq!",
    "assert_ne!",
    "assert_matches!",
    "prop_assert!",
    "prop_assert_eq!",
    "prop_assert_ne!",
    "#[should_panic",
];

/// Decorator names, read after an optional `unittest.`.
const PYTHON_SKIP_DECORATORS: [&str; 7] = [
    "skip",
    "skipIf",
    "skipUnless",
    "expectedFailure",
    "pytest.mark.skip",
    "pytest.mark.skipif",
    "pytest.mark.xfail",
];

const PYTHON_SKIP_CALLS: [&str; 5] = [
    "self.skipTest(",
    "pytest.skip(",
    "pytest.xfail(",
    "raise SkipTest",
    "raise unittest.SkipTest",
];

const SCRIPT_RUNNERS: [&str; 3] = ["it", "test", "describe"];
const SCRIPT_MODIFIERS: [&str; 6] = [".skip", ".todo", ".only", ".fails", ".skipIf", ".runIf"];
const SCRIPT_SKIP_ALIASES: [&str; 5] = ["xit(", "xtest(", "xdescribe(", "fit(", "fdescribe("];

#[derive(Clone, Copy, Default)]
struct Counts {
    skips: usize,
    asserts: usize,
}

/// One finding for each file of `diff` that existed at the base, is a test by its path or is a Rust
/// file, and whose diff adds more skips than it removes or removes more assertions than it adds.
/// A line `Weaker test: <path>: <why>` of `body` clears the file; a `| Test | <path> ...` row of a
/// deletion record clears its removed assertions only.
#[must_use]
pub fn check_weaker_tests(diff: &str, body: &str) -> Vec<Finding> {
    let (text, note) = (shown(body), unclosed_comment_note(body));
    parse(diff)
        .iter()
        .filter_map(|file| judge(file, &text, note))
        .collect()
}

fn judge(file: &DiffFile, body: &str, note: &str) -> Option<Finding> {
    if file.is_new || file.removed.is_empty() && file.added.is_empty() {
        return None;
    }
    // A quoted header keeps its escapes; the last spelling is the one without the `a/` or `b/` side.
    let plain = |path: &str| {
        let spelled = spellings(path).pop().unwrap_or(path);
        spelled.to_owned()
    };
    let old = file.old_path.as_deref().map(plain);
    let new = (file.path != "/dev/null").then(|| plain(&file.path));
    let judged = |path: &String| path.ends_with(".rs") || is_test_path(path);
    if !old.iter().chain(&new).any(judged) {
        return None;
    }
    let path = new.or(old)?;
    let language = Language::of(&path)?;
    let tally = |lines: &[String]| {
        lines.iter().fold(Counts::default(), |mut counts, line| {
            let code = strip(language, line);
            let code = match language {
                Language::Python => code,
                Language::Rust | Language::TypeScript => without_block_comments(&code),
            };
            counts.skips += skips(language, &code);
            counts.asserts += asserts(language, &code);
            counts
        })
    };
    let (added, removed) = (tally(&file.added), tally(&file.removed));
    if said_why(body, &path) {
        return None;
    }
    let mut lost = Vec::new();
    if added.skips > removed.skips {
        lost.push(format!(
            "skips: {} added, {} removed",
            added.skips, removed.skips
        ));
    }
    if removed.asserts > added.asserts && !in_deletion_record(body, &path) {
        lost.push(format!(
            "assertions: {} removed, {} added",
            removed.asserts, added.asserts
        ));
    }
    (!lost.is_empty()).then(|| Finding {
        rule: RULE.into(),
        detail: format!(
            "{path} checks less than before ({}): write the line `Weaker test: {path}: <why>` in \
             the pull request body{note}",
            lost.join("; ")
        ),
        path: Some(path),
        blocking: true,
    })
}

/// A character of an identifier, so a form found beside one is part of a longer name.
fn in_name(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || character == '$'
}

/// The places `form` stands in `code` as a whole word: no name character runs into either end of
/// it. An end that is punctuation is a boundary by itself.
fn words<'a>(code: &'a str, form: &'a str) -> impl Iterator<Item = usize> + 'a {
    code.match_indices(form).filter_map(move |(at, _)| {
        let before = code[..at].chars().next_back();
        let after = code[at + form.len()..].chars().next();
        let runs_into = |edge: Option<char>, beside: Option<char>| {
            edge.is_some_and(in_name) && beside.is_some_and(in_name)
        };
        (!runs_into(form.chars().next(), before) && !runs_into(form.chars().last(), after))
            .then_some(at)
    })
}

fn count(code: &str, forms: &[&str]) -> usize {
    forms.iter().map(|form| words(code, form).count()).sum()
}

/// `words` that are not a member of something else: `exit(` and `model.fit(` are not `xit(`, `fit(`.
fn bare(code: &str, form: &str) -> usize {
    words(code, form)
        .filter(|at| !code[..*at].ends_with('.'))
        .count()
}

fn skips(language: Language, code: &str) -> usize {
    match language {
        Language::Rust => {
            let conditional = code
                .match_indices("#[cfg_attr(")
                .filter(|(at, _)| words(&code[*at..], "ignore").next().is_some())
                .count();
            count(code, &["#[ignore"]) + conditional
        }
        Language::Python => {
            let decorator = code.trim_start().strip_prefix('@').is_some_and(|name| {
                let name = name.strip_prefix("unittest.").unwrap_or(name);
                let end = name
                    .find(|c: char| !(in_name(c) || c == '.'))
                    .unwrap_or(name.len());
                PYTHON_SKIP_DECORATORS.contains(&&name[..end])
            });
            usize::from(decorator) + count(code, &PYTHON_SKIP_CALLS)
        }
        Language::TypeScript => {
            let modified: usize = SCRIPT_RUNNERS
                .iter()
                .flat_map(|runner| {
                    SCRIPT_MODIFIERS
                        .iter()
                        .map(move |modifier| format!("{runner}{modifier}"))
                })
                .map(|form| words(code, &form).count())
                .sum();
            let aliased: usize = SCRIPT_SKIP_ALIASES
                .iter()
                .map(|form| bare(code, form))
                .sum();
            modified + aliased
        }
    }
}

fn asserts(language: Language, code: &str) -> usize {
    match language {
        Language::Rust => count(code, &RUST_ASSERTS),
        Language::Python => {
            let statements = words(code, "assert")
                .filter(|at| {
                    let after = code[at + "assert".len()..].chars().next();
                    !code[..*at].ends_with('.')
                        && after.is_none_or(|c| c.is_whitespace() || c == '(')
                })
                .count();
            let methods = code
                .match_indices("self.assert")
                .filter(|(at, form)| {
                    let rest = &code[at + form.len()..];
                    rest.trim_start_matches(in_name).starts_with('(')
                })
                .count();
            statements + methods + count(code, &["self.fail(", "pytest.raises("])
        }
        Language::TypeScript => count(code, &["expect(", "assert(", "assert."]),
    }
}

/// A `Weaker test: <path>: <why>` line, the path whole, with or without backticks, the why written.
fn said_why(body: &str, path: &str) -> bool {
    body.lines().any(|line| {
        let line = line.trim().trim_start_matches(['-', '*']).trim_start();
        let Some(rest) = line.strip_prefix("Weaker test:").map(str::trim_start) else {
            return false;
        };
        let rest = match rest.strip_prefix('`') {
            Some(quoted) => quoted
                .strip_prefix(path)
                .and_then(|rest| rest.strip_prefix('`')),
            None => rest.strip_prefix(path),
        };
        rest.and_then(|rest| rest.strip_prefix(':'))
            .map(str::trim)
            .is_some_and(|why| !why.is_empty() && !(why.starts_with('<') && why.ends_with('>')))
    })
}

/// The `| Test | <path> ...` row of a deletion record (the `test-audit` skill).
fn in_deletion_record(body: &str, path: &str) -> bool {
    body.lines().any(|line| {
        let mut cells = line.trim().split('|').map(str::trim);
        cells.next() == Some("")
            && cells.next() == Some("Test")
            && cells.next().is_some_and(|cell| {
                cell.trim_start_matches('`')
                    .strip_prefix(path)
                    .is_some_and(|rest| {
                        !rest.starts_with(|c: char| c.is_alphanumeric() || "_-./\\".contains(c))
                    })
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A diff of one file that existed at the base.
    fn edit(path: &str, removed: &[&str], added: &[&str]) -> String {
        let side = |mark: char, lines: &[&str]| -> String {
            lines.iter().map(|line| format!("{mark}{line}\n")).collect()
        };
        format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n{}{}",
            side('-', removed),
            side('+', added)
        )
    }

    fn refused(diff: &str, body: &str) -> Vec<String> {
        check_weaker_tests(diff, body)
            .into_iter()
            .map(|finding| {
                assert_eq!(finding.rule, RULE);
                assert!(finding.blocking);
                finding.path.unwrap()
            })
            .collect()
    }

    const SKIPS: [(&str, &[&str]); 3] = [
        (
            "tests/a.rs",
            &[
                "#[ignore]",
                "#[ignore = \"slow\"]",
                "#[cfg_attr(windows, ignore)]",
            ],
        ),
        (
            "tests/test_a.py",
            &[
                "@skip(\"x\")",
                "\t@unittest.skipIf(a, \"x\")",
                "@skipUnless(a, \"x\")",
                "@unittest.expectedFailure",
                "@pytest.mark.skip",
                "@pytest.mark.skipif(a)",
                "@pytest.mark.xfail",
                "self.skipTest(\"x\")",
                "pytest.skip(\"x\")",
                "pytest.xfail(\"x\")",
                "raise SkipTest",
                "raise unittest.SkipTest(\"x\")",
            ],
        ),
        (
            "src/a.test.ts",
            &[
                "it.skip('x', f)",
                "test.todo('x')",
                "describe.only('x', f)",
                "it.fails('x', f)",
                "test.skipIf(a)('x', f)",
                "it.runIf(a)('x', f)",
                "test.describe.skip('x', f)",
                "xit('x', f)",
                "xtest('x', f)",
                "xdescribe('x', f)",
                "fit('x', f)",
                "fdescribe('x', f)",
            ],
        ),
    ];

    const ASSERTS: [(&str, &[&str]); 3] = [
        (
            "tests/a.rs",
            &[
                "assert!(a);",
                "std::assert_eq!(a, b);",
                "assert_ne!(a, b);",
                "assert_matches!(a, B);",
                "prop_assert!(a);",
                "prop_assert_eq!(a, b);",
                "prop_assert_ne!(a, b);",
                "#[should_panic(expected = \"x\")]",
            ],
        ),
        (
            "tests/test_a.py",
            &[
                "assert a == b",
                "assert(a)",
                "self.assertEqual(a, b)",
                "self.fail(\"x\")",
                "with pytest.raises(ValueError):",
            ],
        ),
        (
            "src/a.spec.js",
            &["expect(a).toBe(b);", "assert(a);", "assert.equal(a, b);"],
        ),
    ];

    #[test]
    fn every_skip_and_assertion_form_counts_when_it_is_code() {
        for (path, forms) in SKIPS {
            for form in forms {
                assert_eq!(refused(&edit(path, &[], &[form]), ""), [path], "{form}");
                assert!(refused(&edit(path, &[form], &[]), "").is_empty(), "{form}");
                assert!(
                    refused(&edit(path, &[form], &[form]), "").is_empty(),
                    "{form}"
                );
            }
        }
        for (path, forms) in ASSERTS {
            for form in forms {
                assert_eq!(refused(&edit(path, &[form], &[]), ""), [path], "{form}");
                assert!(refused(&edit(path, &[], &[form]), "").is_empty(), "{form}");
                assert!(
                    refused(&edit(path, &[form], &[form]), "").is_empty(),
                    "{form}"
                );
            }
        }
    }

    #[test]
    fn a_form_in_a_comment_or_a_string_is_not_one() {
        for (path, forms) in SKIPS.into_iter().chain(ASSERTS) {
            let comment = if path.ends_with(".py") { "#" } else { "//" };
            for form in forms {
                let commented = format!("{comment} {form}");
                let quoted = format!("name = \"{}\"", form.replace('"', "\\\""));
                for hidden in [&commented, &quoted] {
                    let diff = edit(path, &[], &[hidden]);
                    assert!(refused(&diff, "").is_empty(), "{hidden}");
                }
            }
        }
        for (path, forms) in ASSERTS {
            let comment = if path.ends_with(".py") { "#" } else { "//" };
            for form in forms {
                let commented = format!("{comment} {form}");
                let diff = edit(path, &[form], &[&commented]);
                assert_eq!(refused(&diff, ""), [path], "{commented}");
            }
        }
    }

    #[test]
    fn a_longer_name_is_not_the_form() {
        let cases: [(&str, &str, &str); 3] = [
            ("tests/a.rs", "debug_assert!(a);", "#[ignored]"),
            ("tests/test_a.py", "mock.assert_called_with(a)", "@skipper"),
            (
                "src/a.test.ts",
                "unexpect(a); assertion.ok",
                "exit(1); model.fit(a); it.skipper",
            ),
        ];
        for (path, assertion, skip) in cases {
            assert!(
                refused(&edit(path, &[assertion], &[]), "").is_empty(),
                "{assertion}"
            );
            assert!(refused(&edit(path, &[], &[skip]), "").is_empty(), "{skip}");
        }
    }

    #[test]
    fn which_files_are_judged() {
        let gone = |path: &str| {
            format!(
                "diff --git a/{path} b/{path}\ndeleted file mode 100644\n--- a/{path}\n\
                 +++ /dev/null\n@@ -1,2 +0,0 @@\n-assert!(a);\n-assert!(b);\n"
            )
        };
        let new = "diff --git a/tests/n.rs b/tests/n.rs\nnew file mode 100644\n--- /dev/null\n\
                   +++ b/tests/n.rs\n@@ -0,0 +1 @@\n+#[ignore]\n";
        assert!(refused(new, "").is_empty());
        // The deleted file's lines are its own, not the file before it in the diff.
        let diff = edit("tests/a.rs", &[], &["let a = 1;"]) + &gone("tests/b.rs");
        assert_eq!(refused(&diff, ""), ["tests/b.rs"]);
        let counted = &check_weaker_tests(&diff, "")[0].detail;
        assert!(
            counted.contains("assertions: 2 removed, 0 added"),
            "{counted}"
        );
        let renamed = "diff --git a/tests/old.rs b/tests/new.rs\nrename from tests/old.rs\n\
                       rename to tests/new.rs\n--- a/tests/old.rs\n+++ b/tests/new.rs\n\
                       @@ -1 +1 @@\n-assert!(a);\n+let a = 1;\n";
        assert_eq!(refused(renamed, ""), ["tests/new.rs"]);
        // Rust unit tests stand beside the code; other languages are judged by their path.
        assert_eq!(
            refused(&edit("src/a.rs", &["assert!(a);"], &[]), ""),
            ["src/a.rs"]
        );
        assert!(refused(&edit("src/a.ts", &["expect(a);"], &[]), "").is_empty());
        // A folder that is really called `a` is part of the path.
        let under_a = edit("a/tests/x.rs", &["assert!(a);"], &[]);
        assert_eq!(refused(&under_a, ""), ["a/tests/x.rs"]);
        // A removed line that starts with two dashes is a line, not a header.
        assert_eq!(
            refused(&edit("tests/a.rs", &["-- assert!(a)"], &[]), ""),
            ["tests/a.rs"]
        );
    }

    #[test]
    fn only_a_reason_or_the_deletion_row_clears_a_file() {
        let path = "tests/a.rs";
        let skip = edit(path, &[], &["#[ignore]"]);
        let less = edit(path, &["assert!(a);"], &[]);
        let both = edit(path, &["assert!(a);"], &["#[ignore]"]);
        for body in [
            "Weaker test: tests/a.rs: flaky",
            "- Weaker test: `tests/a.rs`: flaky",
        ] {
            for diff in [&skip, &less, &both] {
                assert!(refused(diff, body).is_empty(), "{body}");
            }
        }
        for body in [
            "Scope: tests/a.rs",
            "Weaker test: tests/a.rs.bak: flaky",
            "Weaker test: a.rs: flaky",
            "Weaker test: tests/a.rs:",
            "Weaker test: tests/a.rs: <why>",
            "<!-- Weaker test: tests/a.rs: flaky -->",
            "| Test | tests/a.rs.bak |",
            "| Production callers | tests/a.rs |",
        ] {
            for diff in [&skip, &less] {
                assert_eq!(refused(diff, body), [path], "{body}");
            }
        }
        for body in [
            "| Test | tests/a.rs::holds |",
            "| Test | `tests/a.rs` holds |",
        ] {
            assert!(refused(&less, body).is_empty(), "{body}");
            assert_eq!(refused(&skip, body), [path], "{body}");
            let detail = &check_weaker_tests(&both, body)[0].detail;
            assert!(
                detail.contains("skips:") && !detail.contains("assertions:"),
                "{detail}"
            );
        }
        let detail = &check_weaker_tests(&skip, "<!-- open")[0].detail;
        assert!(detail.contains("never closed"), "{detail}");
    }
}
