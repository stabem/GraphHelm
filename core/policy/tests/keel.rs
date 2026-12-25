//! Keel classifier (#1212): every bound tested at N and N+1, every language on its own diff, and
//! the ladder folded from a history rather than asserted from a number.
use graphhelm_policy::keel::{
    Classification, Debit, Enforcement, KeelPolicy, Ladder, Mode, NodeRecord, SurfaceBudget,
    changed_paths, check_card, check_protected_named, classify_write, effective_mode, ladder,
    protected_paths,
};

/// Contract (#3073): which changed paths decide a pass, in every shape `changed_paths` gives one.
#[test]
fn a_changed_deciding_file_is_found_in_every_shape_of_the_diff() {
    let protected =
        protected_paths(r#"{"protectedPaths": ["a/gate.rs", "tools/reached-tests/", 7, ""]}"#)
            .unwrap();
    let edit = |path: &str| format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n");
    let cases: [(String, &[&str]); 9] = [
        (edit("a/gate.rs"), &["a/gate.rs"]),
        (edit("tools/reached-tests/x.py"), &["tools/reached-tests/x.py"]),
        (edit("Tools/Reached-Tests/x.py"), &["Tools/Reached-Tests/x.py"]),
        (
            "diff --git a/a/gate.rs b/a/gate.rs\ndeleted file mode 100644\n--- a/a/gate.rs\n+++ /dev/null\n".into(),
            &["a/gate.rs"],
        ),
        (
            "diff --git a/a/gate.rs b/b/free.rs\nrename from a/gate.rs\nrename to b/free.rs\n".into(),
            &["a/gate.rs"],
        ),
        (
            "diff --git \"a/tools/reached-tests/x\\ty\" \"b/tools/reached-tests/x\\ty\"\n--- \"a/tools/reached-tests/x\\ty\"\n+++ \"b/tools/reached-tests/x\\ty\"\n".into(),
            &["tools/reached-tests/x\\ty"],
        ),
        // A link or a submodule where a listed folder was: the diff names no file below it.
        (edit("tools/reached-tests"), &["tools/reached-tests"]),
        (edit("tools/reached-tests-old/x.py"), &[]),
        (edit("a/gate.rs.bak"), &[]),
    ];
    for (diff, expected) in cases {
        let found: Vec<String> = check_protected_named(&changed_paths(&diff), &protected, "")
            .into_iter()
            .map(|finding| {
                assert_eq!(finding.rule, "keel.scope.protected_path_unnamed");
                assert!(finding.blocking);
                finding.path.unwrap()
            })
            .collect();
        assert_eq!(found, expected, "{diff}");
    }
    assert!(protected_paths("{}").unwrap().is_empty());
    for broken in ["not json", "[]", r#"{"protectedPaths": "a/gate.rs"}"#] {
        assert!(protected_paths(broken).is_err(), "{broken}");
    }
}

/// Contract (#3073): only the whole path, in its own case, names a file.
#[test]
fn a_body_names_a_file_only_as_a_whole_path() {
    let changed = changed_paths("diff --git a/a/gate.rs b/a/gate.rs\n");
    let protected = ["a/gate.rs".to_owned()];
    let named = [
        "a/gate.rs",
        "`a/gate.rs`",
        "I change a/gate.rs.",
        "(a/gate.rs), [a/gate.rs]",
        "a/gate.rs:12",
        "https://example.invalid/a/gate.rs and a/gate.rs",
        "see a/gate.rs...",
        "<!-- a note --> a/gate.rs",
        "a/gate.rs <!-- never closed",
        "a/<!-- not rendered -->gate.rs",
    ];
    let unnamed = [
        "gate.rs",
        "a/gate.rs.bak",
        "x/a/gate.rs",
        "./a/gate.rs",
        "a/gate.rs/x",
        "a/gate.rsx",
        "a/gate.rs-old",
        "A/Gate.rs",
        "https://example.invalid/blob/main/a/gate.rs",
        "<!-- a/gate.rs -->",
        "<!--\na/gate.rs\n-->",
        "<!-- one --><!-- a/gate.rs -->",
        "<!-- never closed\n\na/gate.rs",
    ];
    for body in named {
        let found = check_protected_named(&changed, &protected, body);
        assert!(found.is_empty(), "{body}");
    }
    for body in unnamed {
        let found = check_protected_named(&changed, &protected, body);
        assert_eq!(found.len(), 1, "{body}");
    }
}

fn package_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../extensions/builtin/graphhelm-development-contracts")
}

fn shipped_policy() -> KeelPolicy {
    let text = std::fs::read_to_string(package_root().join("policies/keel.yaml")).unwrap();
    serde_yaml_ng::from_str(&text).unwrap()
}

/// The shipped rules with count findings set to refuse, for the cells that test the shapes a
/// refusal takes. The shipped default is `signal`, tested on its own below.
fn blocking_policy() -> KeelPolicy {
    KeelPolicy {
        surface_enforcement: Enforcement::Block,
        ..shipped_policy()
    }
}

fn diff(path: &str, is_new: bool, body: &str) -> String {
    let mut out = format!("diff --git a/{path} b/{path}\n");
    if is_new {
        out.push_str("new file mode 100644\n--- /dev/null\n");
    } else {
        out.push_str(&format!("--- a/{path}\n"));
    }
    out.push_str(&format!(
        "+++ b/{path}\n@@ -0,0 +1,{} @@\n",
        body.lines().count()
    ));
    for line in body.lines() {
        out.push('+');
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Builds an indented Python body without a run of spaces inside any source literal (the
/// workspace's collapsed-run guard refuses three or more), so the test can carry real indentation.
fn python_body(lines: &[(usize, &str)]) -> String {
    let mut out = String::new();
    for (indent, text) in lines {
        out.push_str(&" ".repeat(*indent));
        out.push_str(text);
        out.push('\n');
    }
    out
}

/// A unified diff over an existing file with context and added lines, indentation built at
/// runtime for the same reason as [`python_body`].
fn hunk(path: &str, lines: &[(char, usize, &str)]) -> String {
    let mut out =
        format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n");
    for (marker, indent, text) in lines {
        out.push(*marker);
        out.push_str(&" ".repeat(*indent));
        out.push_str(text);
        out.push('\n');
    }
    out
}

fn total(c: &Classification, debit: Debit) -> u32 {
    c.totals.get(&debit).copied().unwrap_or(0)
}

fn rules(c: &Classification) -> Vec<&str> {
    c.findings.iter().map(|f| f.rule.as_str()).collect()
}

#[test]
fn the_shipped_policy_loads_into_the_struct_and_its_fixtures_agree_with_it() {
    let policy = shipped_policy();
    assert_eq!(policy.version, "1.6.0");
    assert_eq!(
        policy.surface_enforcement,
        Enforcement::Signal,
        "counts ship as signals"
    );
    assert!(!policy.ladder.enabled, "the ladder ships off");
    let fixture: serde_json::Value = serde_json::from_slice(
        &std::fs::read(package_root().join("fixtures/keel/valid/policy-shipped-shape.json"))
            .unwrap(),
    )
    .unwrap();
    let from_fixture: KeelPolicy = serde_json::from_value(fixture).unwrap();
    assert_eq!(
        from_fixture, policy,
        "the valid fixture is the shipped policy, byte for meaning"
    );
    for invalid in [
        "ladder-strikes-per-rung-zero.json",
        "surface-unknown-kind.json",
    ] {
        let value: serde_json::Value = serde_json::from_slice(
            &std::fs::read(package_root().join("fixtures/keel/invalid").join(invalid)).unwrap(),
        )
        .unwrap();
        let parsed = serde_json::from_value::<KeelPolicy>(value);
        if invalid.starts_with("surface-unknown") {
            assert!(
                parsed.is_err(),
                "{invalid}: an unknown surface kind must not deserialize"
            );
        } else {
            // The struct accepts a zero divisor; the schema refuses it and the fold treats it as
            // a ladder that never demotes. Both halves are asserted: here and in the ladder test.
            assert_eq!(parsed.unwrap().ladder.strikes_per_rung, 0);
        }
    }
}

#[test]
fn a_body_only_edit_in_an_existing_file_charges_nothing() {
    let policy = shipped_policy();
    let d = diff(
        "core/graph/src/hash.rs",
        false,
        &format!(
            "{i}let digest = Sha256::digest(bytes);\n{i}hex::encode(digest)\n",
            i = " ".repeat(4)
        ),
    );
    let c = classify_write(&d, &policy, None, Mode::Full);
    assert!(c.charges.is_empty(), "{c:?}");
    assert!(!c.refused);
    assert_eq!(c.policy_version, "1.6.0");
}

#[test]
fn rust_declarations_are_charged_by_kind_and_private_ones_are_free() {
    let policy = shipped_policy();
    let d = diff(
        "core/graph/src/lint.rs",
        false,
        "pub struct Finding;\npub enum Severity { A }\npub trait Lint {}\npub type Id = u64;\n\
         pub fn lint() {}\npub async fn lint_async() {}\npub(crate) fn hidden() {}\nfn private() {}\n\
         struct Private;\n#[test]\nfn a_test() {}\n",
    );
    let c = classify_write(&d, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewType), 4, "{c:?}");
    assert_eq!(total(&c, Debit::NewPublicFn), 2, "{c:?}");
    assert_eq!(total(&c, Debit::NewTest), 1, "{c:?}");
    assert_eq!(total(&c, Debit::NewModule), 0);
    let symbols: Vec<&str> = c.charges.iter().map(|ch| ch.symbol.as_str()).collect();
    assert!(
        symbols.contains(&"Finding") && symbols.contains(&"lint_async"),
        "{symbols:?}"
    );
    assert!(!symbols.contains(&"hidden") && !symbols.contains(&"private"));
    assert_eq!(
        rules(&c),
        vec!["keel.surface.new_type_over_budget"],
        "4 types against 2"
    );
}

#[test]
fn typescript_exports_are_charged_and_a_non_function_const_is_not_a_public_fn() {
    let policy = shipped_policy();
    let d = diff(
        "studio/src/lib/routes.ts",
        false,
        "export function load() {}\nexport async function save() {}\n\
         export const pick = (x: number) => x;\nexport const run = async () => {};\n\
         export const LIMIT = 4;\nexport const typed: Handler = (e) => e;\n\
         export interface Route {}\nexport type Id = string;\nexport class Store {}\nexport enum Kind { A }\n\
         export default function main() {}\nconst local = () => 1;\nfunction inner() {}\n",
    );
    let c = classify_write(&d, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewPublicFn), 6, "{c:?}");
    assert_eq!(total(&c, Debit::NewType), 4, "{c:?}");
    assert!(
        !c.charges
            .iter()
            .any(|ch| ch.symbol == "LIMIT" || ch.symbol == "local")
    );
}

#[test]
fn python_top_level_public_defs_and_classes_count_and_underscore_or_nested_do_not() {
    let policy = shipped_policy();
    let d = diff(
        "tools/bench/run.py",
        false,
        &python_body(&[
            (0, "def public_one():"),
            (4, "pass"),
            (0, "def _private():"),
            (4, "pass"),
            (0, "async def public_two():"),
            (4, "pass"),
            (0, "class Runner:"),
            (4, "def method(self):"),
            (8, "pass"),
            (0, "class _Hidden:"),
            (4, "pass"),
            (0, "def test_inside_source():"),
            (4, "pass"),
        ]),
    );
    let c = classify_write(&d, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewPublicFn), 2, "{c:?}");
    assert_eq!(total(&c, Debit::NewType), 1, "{c:?}");
    assert_eq!(total(&c, Debit::NewTest), 1, "{c:?}");
}

#[test]
fn a_new_source_file_is_a_module_and_a_new_test_file_is_not() {
    let policy = shipped_policy();
    let source = diff("core/graph/src/keelcheck.rs", true, "pub fn check() {}\n");
    let c = classify_write(&source, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewModule), 1, "{c:?}");
    assert_eq!(total(&c, Debit::NewPublicFn), 1);
    assert!(!c.refused, "one module and one fn are within budget: {c:?}");

    let tests = diff(
        "core/graph/tests/keelcheck.rs",
        true,
        "#[test]\nfn it_checks() {}\n#[test]\nfn it_checks_again() {}\npub fn helper() {}\n",
    );
    let c = classify_write(&tests, &policy, None, Mode::Full);
    assert_eq!(
        total(&c, Debit::NewModule),
        0,
        "a test file is not public surface: {c:?}"
    );
    assert_eq!(total(&c, Debit::NewTest), 2);
    assert_eq!(
        total(&c, Debit::NewPublicFn),
        0,
        "a helper in a test file is free"
    );
    assert!(!c.refused);

    let third = diff(
        "studio/src/lib/routes.test.ts",
        true,
        "it('a', () => {});\ntest('b', () => {});\nit.each([1])('c', () => {});\n",
    );
    let c = classify_write(&third, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewTest), 3);
    assert_eq!(
        rules(&c),
        vec!["keel.surface.new_test_over_budget"],
        "3 tests against 2"
    );
}

#[test]
fn dependencies_are_charged_only_inside_dependency_sections_of_each_manifest() {
    let policy = shipped_policy();
    let cargo = "diff --git a/core/graph/Cargo.toml b/core/graph/Cargo.toml\n--- a/core/graph/Cargo.toml\n+++ b/core/graph/Cargo.toml\n@@ -1,8 +1,10 @@\n [package]\n name = \"graphhelm-graph\"\n+edition = \"2024\"\n \n [dependencies]\n serde.workspace = true\n+regex = \"1\"\n+\n [dev-dependencies]\n+proptest = \"1\"\n";
    let c = classify_write(cargo, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewDependency), 2, "{c:?}");
    let names: Vec<&str> = c.charges.iter().map(|ch| ch.symbol.as_str()).collect();
    assert_eq!(names, vec!["regex", "proptest"]);
    assert_eq!(
        rules(&c),
        vec!["keel.surface.new_dependency_over_budget"],
        "budget is zero"
    );

    let package = hunk(
        "studio/package.json",
        &[
            (' ', 0, "{"),
            (' ', 2, "\"name\": \"studio\","),
            ('+', 2, "\"version\": \"1.0.0\","),
            (' ', 2, "\"dependencies\": {"),
            (' ', 4, "\"react\": \"18\","),
            ('+', 4, "\"zod\": \"3\""),
            (' ', 2, "},"),
            (' ', 2, "\"scripts\": {"),
            ('+', 4, "\"lint\": \"eslint\""),
            (' ', 2, "}"),
            (' ', 0, "}"),
        ],
    );
    let c = classify_write(&package, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewDependency), 1, "{c:?}");
    assert_eq!(c.charges[0].symbol, "zod");

    let requirements = diff(
        "requirements.txt",
        false,
        "# tooling\nhttpx==0.27\n\npytest\n",
    );
    let c = classify_write(&requirements, &policy, None, Mode::Full);
    assert_eq!(total(&c, Debit::NewDependency), 2, "{c:?}");
}

#[test]
fn every_surface_budget_is_refused_at_n_plus_one_and_accepted_at_n() {
    let policy = shipped_policy();
    // newPublicFn budget is 4.
    let four = diff(
        "a/src/x.rs",
        false,
        "pub fn a(){}\npub fn b(){}\npub fn c(){}\npub fn d(){}\n",
    );
    let five = diff(
        "a/src/x.rs",
        false,
        "pub fn a(){}\npub fn b(){}\npub fn c(){}\npub fn d(){}\npub fn e(){}\n",
    );
    assert!(!classify_write(&four, &policy, None, Mode::Full).refused);
    let c = classify_write(&five, &policy, None, Mode::Full);
    assert_eq!(rules(&c), vec!["keel.surface.new_public_fn_over_budget"]);
    assert_eq!(c.findings[0].detail, "charged 5, budget 4");
    // An allowance of one lifts it; an allowance above the ceiling is capped to the ceiling.
    let lifted = classify_write(
        &five,
        &policy,
        Some(SurfaceBudget {
            new_public_fn: 1,
            ..SurfaceBudget::default()
        }),
        Mode::Full,
    );
    assert!(!lifted.refused, "{lifted:?}");
    let seventeen = diff(
        "a/src/x.rs",
        false,
        &(0..17)
            .map(|i| format!("pub fn f{i}(){{}}\n"))
            .collect::<String>(),
    );
    let capped = classify_write(
        &seventeen,
        &policy,
        Some(SurfaceBudget {
            new_public_fn: 999,
            ..SurfaceBudget::default()
        }),
        Mode::Full,
    );
    assert_eq!(
        capped.budget.new_public_fn,
        4 + 12,
        "surface plus maxAllowance"
    );
    assert_eq!(
        rules(&capped),
        vec!["keel.surface.new_public_fn_over_budget"]
    );
}

#[test]
fn the_body_cap_refuses_at_n_plus_one_lines_and_not_at_n() {
    let policy = shipped_policy();
    let n = policy.body.max_file_lines_delta as usize;
    let at = diff("a/src/x.rs", false, &"let _ = 1;\n".repeat(n));
    let over = diff("a/src/x.rs", false, &"let _ = 1;\n".repeat(n + 1));
    assert!(!classify_write(&at, &policy, None, Mode::Full).refused);
    let c = classify_write(&over, &policy, None, Mode::Full);
    assert_eq!(rules(&c), vec!["keel.body.oversized_change"]);
    assert_eq!(c.findings[0].path.as_deref(), Some("a/src/x.rs"));
}

#[test]
fn modes_shrink_the_surface_by_shape_not_by_number() {
    let policy = blocking_policy();
    let new_type = diff("a/src/x.rs", false, "pub struct S;\n");
    let new_fn = diff("a/src/x.rs", false, "pub fn f(){}\n");
    let body = diff("a/src/x.rs", false, &format!("{}x += 1;\n", " ".repeat(4)));
    assert!(!classify_write(&new_type, &policy, None, Mode::Full).refused);
    assert!(classify_write(&new_type, &policy, None, Mode::ContractOnly).refused);
    assert!(!classify_write(&new_fn, &policy, None, Mode::ContractOnly).refused);
    assert!(classify_write(&new_fn, &policy, None, Mode::PatchOnly).refused);
    assert!(!classify_write(&body, &policy, None, Mode::PatchOnly).refused);
    // An allowance does not reopen a rung: contract_only stays closed to new types.
    let c = classify_write(
        &new_type,
        &policy,
        Some(SurfaceBudget {
            new_type: 6,
            ..SurfaceBudget::default()
        }),
        Mode::ContractOnly,
    );
    assert!(c.refused, "{c:?}");
    assert_eq!(c.budget.new_type, 0);
}

#[test]
fn the_ladder_folds_strikes_minus_credit_over_the_window_and_never_banks_credit() {
    let policy = Ladder {
        enabled: true,
        strikes_per_rung: 2,
        credit_per_proven_promise: 1,
        window_nodes: 4,
    };
    let drift = NodeRecord {
        drifted: true,
        proven: false,
    };
    let proof = NodeRecord {
        drifted: false,
        proven: true,
    };
    let quiet = NodeRecord {
        drifted: false,
        proven: false,
    };
    assert_eq!(ladder(&[], &policy), Mode::Full);
    assert_eq!(
        ladder(&[drift], &policy),
        Mode::Full,
        "one strike is under the rung"
    );
    assert_eq!(ladder(&[drift, drift], &policy), Mode::ContractOnly);
    assert_eq!(
        ladder(&[drift, drift, drift, drift], &policy),
        Mode::PatchOnly
    );
    assert_eq!(
        ladder(&[drift; 6], &policy),
        Mode::PatchOnly,
        "window is 4: only 4 of the 6 strikes count"
    );
    let wide = Ladder {
        window_nodes: 6,
        ..policy
    };
    assert_eq!(
        ladder(&[drift; 6], &wide),
        Mode::ProposeOnly,
        "window 6: all 6 count"
    );
    assert_eq!(
        ladder(&[drift, drift, proof], &policy),
        Mode::Full,
        "a proof pays one back"
    );
    assert_eq!(
        ladder(&[proof, proof, proof, drift, drift], &policy),
        Mode::ContractOnly,
        "proofs BEFORE the drifts pay nothing back: 2 strikes stand, credit is never banked"
    );
    assert_eq!(
        ladder(&[drift, drift, proof, proof], &policy),
        Mode::Full,
        "the same records with the proofs AFTER the drifts pay both back"
    );
    assert_eq!(
        ladder(&[proof, drift, drift, drift], &policy),
        Mode::ContractOnly,
        "credit before drift is not banked: [proof, drift, drift, drift] folds to 3 strikes"
    );
    assert_eq!(
        ladder(&[quiet, quiet, drift, drift], &policy),
        Mode::ContractOnly
    );
    let never = Ladder {
        enabled: true,
        strikes_per_rung: 0,
        credit_per_proven_promise: 0,
        window_nodes: 4,
    };
    assert_eq!(
        ladder(&[drift; 4], &never),
        Mode::Full,
        "a zero divisor never demotes"
    );
}

#[test]
fn a_card_is_bounded_on_every_side() {
    let policy = shipped_policy().card;
    let ok = check_card(&["a/b.rs".into()], &["x".into()], 100, &policy);
    assert!(ok.is_empty(), "{ok:?}");
    let empty = check_card(&[], &[], 10, &policy);
    assert_eq!(empty[0].rule, "keel.card.scope_empty");
    let wide: Vec<String> = (0..13).map(|i| format!("p{i}.rs")).collect();
    assert!(check_card(&wide[..12], &[], 10, &policy).is_empty());
    assert_eq!(
        check_card(&wide, &[], 10, &policy)[0].rule,
        "keel.card.scope_too_wide"
    );
    let glob = check_card(&["src/**/*.rs".into()], &[], 10, &policy);
    assert_eq!(glob[0].rule, "keel.card.scope_not_a_path");
    let escape = check_card(&["../other/x.rs".into()], &[], 10, &policy);
    assert_eq!(escape[0].rule, "keel.card.scope_not_a_path");
    let symbols: Vec<String> = (0..9).map(|i| format!("s{i}")).collect();
    assert!(check_card(&["a.rs".into()], &symbols[..8], 10, &policy).is_empty());
    assert_eq!(
        check_card(&["a.rs".into()], &symbols, 10, &policy)[0].rule,
        "keel.card.too_many_symbols"
    );
    assert!(check_card(&["a.rs".into()], &[], 4096, &policy).is_empty());
    assert_eq!(
        check_card(&["a.rs".into()], &[], 4097, &policy)[0].rule,
        "keel.card.too_large"
    );
}

#[test]
fn a_diff_without_a_file_header_is_a_finding_not_a_silent_zero() {
    let policy = shipped_policy();
    let c = classify_write("+pub fn orphan() {}\n", &policy, None, Mode::Full);
    assert_eq!(rules(&c), vec!["keel.diff.unparseable"]);
    assert!(c.charges.is_empty());
    let empty = classify_write("", &policy, None, Mode::Full);
    assert!(
        !empty.refused && empty.findings.is_empty(),
        "an empty diff spends nothing"
    );
}

/// Contract (#3176): a diff made only of renames and mode changes has no `+++` line and is still
/// read, both sides of a rename included. Anything this reader cannot read whole stays refused.
#[test]
fn only_whole_rename_and_mode_blocks_are_read_without_a_file_header() {
    let policy = shipped_policy();
    let renamed = "diff --git a/src/a b.rs b/lib/c.rs\nsimilarity index 100%\nrename from src/a b.rs\nrename to lib/c.rs\n";
    let mode = "diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755\n";
    let both = "diff --git a/x.sh b/y.sh\nold mode 100644\nnew mode 100755\nsimilarity index 100%\nrename from x.sh\nrename to y.sh\n";
    let all = [renamed, mode, both].concat();
    for diff in [renamed, mode, both, &all, &all.replace('\n', "\r\n")] {
        let c = classify_write(diff, &policy, None, Mode::Full);
        assert!(!c.refused && c.findings.is_empty(), "{diff:?}: {c:?}");
    }
    let report = graphhelm_policy::keel::check(&all, Some((&card(&["src"]), 100)), &policy);
    let outside: Vec<String> = scope_rules(&report).into_iter().map(|(p, _)| p).collect();
    assert_eq!(outside, ["lib/c.rs", "run.sh", "x.sh", "y.sh"]);
    assert!(report.refused);

    let header = "diff --git a/run.sh b/run.sh\n";
    let refused = [
        header.to_owned(),
        "not a diff\n".into(),
        "rename from a\nrename to b\n".into(),
        format!("{header}old mode 100644\n"),
        format!("{header}new mode 100755\n"),
        format!("{header}old mode 100644\nnew mode 10\n"),
        format!("{mode}index 1111111..2222222\n"),
        format!("{mode}trailing words\n"),
        format!("words\n{mode}"),
        format!("{mode}{header}"),
        "diff --git a/a b/b\nsimilarity index 100%\nrename from a\n".into(),
        "diff --git a/a b/bcd\nsimilarity index 100%\nrename from a\nrename to bc\n".into(),
        "diff --git a/a b/b\nrename from a\nrename to b\n".into(),
        "diff --git a/a b/b\nsimilarity index 90%\nrename from a\nrename to b\n".into(),
        "diff --git a/a b/b\nold mode 100644\nnew mode 100755\n".into(),
        "diff --git a/a b/b\nsimilarity index 100%\ncopy from a\ncopy to b\n".into(),
        "diff --git a/i.png b/i.png\nindex 1111111..2222222 100644\nBinary files a/i.png and b/i.png differ\n".into(),
        "diff --git \"a/q\\ty\" \"b/q\\ty\"\nold mode 100644\nnew mode 100755\n".into(),
        "diff --git a/a b/\"q\\ty\"\nsimilarity index 100%\nrename from a\nrename to \"q\\ty\"\n".into(),
        "diff --git a/src/../x b/src/../x\nold mode 100644\nnew mode 100755\n".into(),
        "diff --git a//etc/x b//etc/x\nold mode 100644\nnew mode 100755\n".into(),
        "diff --git a/a b/../b\nsimilarity index 100%\nrename from a\nrename to ../b\n".into(),
    ];
    for diff in &refused {
        let c = classify_write(diff, &policy, None, Mode::Full);
        assert_eq!(rules(&c), ["keel.diff.unparseable"], "{diff:?}");
        assert!(c.refused, "{diff:?}");
    }
}

#[test]
fn shipped_counts_report_and_only_objective_contracts_refuse() {
    let policy = shipped_policy();
    let five = diff(
        "a/src/x.rs",
        false,
        "pub fn a(){}
pub fn b(){}
pub fn c(){}
pub fn d(){}
pub fn e(){}
",
    );
    let c = classify_write(&five, &policy, None, Mode::Full);
    assert_eq!(rules(&c), vec!["keel.surface.new_public_fn_over_budget"]);
    assert!(!c.findings[0].blocking, "a count is a signal: {c:?}");
    assert!(!c.refused, "signals never refuse: {c:?}");
    // The same diff under `block` refuses: the switch is what decides, not the count.
    let blocked = classify_write(&five, &blocking_policy(), None, Mode::Full);
    assert!(
        blocked.refused && blocked.findings[0].blocking,
        "{blocked:?}"
    );
    // Objective contracts refuse under the shipped `signal` policy.
    let unparseable = classify_write(
        "+pub fn orphan() {}
",
        &policy,
        None,
        Mode::Full,
    );
    assert!(unparseable.refused && unparseable.findings[0].blocking);
    let card = check_card(&["src/**/*.rs".into()], &[], 10, &policy.card);
    assert!(card[0].blocking, "a glob is not a path: {card:?}");
    let wide: Vec<String> = (0..13).map(|i| format!("p{i}.rs")).collect();
    let wide = check_card(&wide, &[], 10, &policy.card);
    assert_eq!(wide[0].rule, "keel.card.scope_too_wide");
    assert!(
        !wide[0].blocking,
        "a wide card is a signal to split, not a refusal"
    );
}

#[test]
fn a_disabled_ladder_measures_the_rung_and_applies_none() {
    let drift = NodeRecord {
        drifted: true,
        proven: false,
    };
    let off = shipped_policy().ladder;
    assert!(!off.enabled);
    assert_eq!(
        ladder(&[drift; 4], &off),
        Mode::PatchOnly,
        "the fold still measures"
    );
    assert_eq!(
        effective_mode(&[drift; 4], &off),
        Mode::Full,
        "and applies nothing while off"
    );
    let on = Ladder {
        enabled: true,
        ..off
    };
    assert_eq!(effective_mode(&[drift; 4], &on), Mode::PatchOnly);
}

fn card(scope: &[&str]) -> graphhelm_policy::keel::Card {
    graphhelm_policy::keel::Card {
        promise: "p".into(),
        scope_paths: scope.iter().map(|path| (*path).to_owned()).collect(),
        proof: "cargo test".into(),
        exported_symbols: vec!["added".into()],
        allowance: None,
        journeys: Vec::new(),
        test_first: None,
        test_first_reason: None,
    }
}

fn scope_rules(report: &graphhelm_policy::keel::KeelCheck) -> Vec<(String, bool)> {
    report
        .findings
        .iter()
        .filter(|finding| finding.rule == "keel.scope.path_outside_card")
        .map(|finding| (finding.path.clone().unwrap_or_default(), finding.blocking))
        .collect()
}

#[test]
fn changed_paths_reads_new_deleted_renamed_and_binary_headers() {
    let text = "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/src/a.rs\n@@ -0,0 +1 @@\n+x\n\
diff --git a/old.rs b/old.rs\ndeleted file mode 100644\n--- a/old.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n\
diff --git a/from.rs b/to.rs\nsimilarity index 100%\nrename from from.rs\nrename to to.rs\n\
diff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\n";
    let paths = graphhelm_policy::keel::changed_paths(text);
    let names: Vec<&str> = paths.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(names, ["src/a.rs", "old.rs", "from.rs", "to.rs", "img.png"]);
    assert!(paths[0].is_new && !paths[0].is_deleted);
    assert!(paths[1].is_deleted && !paths[1].is_new);
    assert!(paths.iter().all(|entry| entry.plain));
}

#[test]
fn scope_is_a_path_or_a_directory_prefix_never_a_string_prefix() {
    let text = format!(
        "{}{}{}",
        diff("src/lib.rs", false, "pub fn added() {}"),
        diff("src-other/x.rs", false, "let a = 1;"),
        diff("docs/notes.md", true, "note"),
    );
    let policy = shipped_policy();
    let bound = card(&["./src/", "docs/notes.md"]);
    let report = graphhelm_policy::keel::check(&text, Some((&bound, 100)), &policy);
    assert_eq!(scope_rules(&report), [("src-other/x.rs".to_owned(), true)]);
    assert!(report.refused);
    assert_eq!(report.surface.changed_files, 3);
    assert_eq!(report.surface.new_files, 1);
}

#[test]
fn a_rename_out_of_scope_and_a_deletion_out_of_scope_both_block() {
    let text = "diff --git a/src/a.rs b/lib/a.rs\nrename from src/a.rs\nrename to lib/a.rs\n\
diff --git a/gone.rs b/gone.rs\ndeleted file mode 100644\n--- a/gone.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-x\n";
    let report =
        graphhelm_policy::keel::check(text, Some((&card(&["src"]), 100)), &shipped_policy());
    assert_eq!(
        scope_rules(&report),
        [("lib/a.rs".to_owned(), true), ("gone.rs".to_owned(), true)]
    );
}

#[test]
fn a_quoted_path_is_a_signal_and_no_card_means_no_scope_rule() {
    // git quotes a non-ASCII path and escapes its bytes in octal; this reader does not decode it.
    let quoted = r#""a/sp\303\251c.rs""#;
    let text = [
        format!("diff --git {quoted} {quoted}"),
        format!("--- {quoted}"),
        format!("+++ {quoted}"),
        "@@ -1 +1 @@".to_owned(),
        "+x".to_owned(),
        String::new(),
    ]
    .join("\n");
    let text = text.as_str();
    let report =
        graphhelm_policy::keel::check(text, Some((&card(&["src"]), 100)), &shipped_policy());
    let rules = scope_rules(&report);
    assert!(!rules.is_empty());
    assert!(rules.iter().all(|(_, blocking)| !blocking), "{rules:?}");
    assert!(!report.refused);

    let loose = diff("anywhere/x.rs", false, "let a = 1;");
    let report = graphhelm_policy::keel::check(&loose, None, &shipped_policy());
    assert!(!report.card_declared);
    assert!(scope_rules(&report).is_empty());
    assert!(!report.refused);
}

#[test]
fn the_report_sets_counts_beside_the_card() {
    let text = format!(
        "{}{}",
        diff(
            "src/lib.rs",
            false,
            "pub fn added() {}\npub struct Sneaked;"
        ),
        diff("tests/extra.rs", true, "#[test]\nfn a() {}"),
    );
    let report = graphhelm_policy::keel::check(
        &text,
        Some((&card(&["src", "tests"]), 100)),
        &shipped_policy(),
    );
    assert!(!report.refused, "{:?}", report.findings);
    assert_eq!(report.surface.new_public_symbols, 2);
    assert_eq!(report.surface.new_tests, 1);
    assert_eq!(report.surface.new_test_files, 1);
    assert_eq!(report.surface.card_exported_symbols, Some(1));
    assert_eq!(report.surface.undeclared_public_symbols, ["Sneaked"]);
}

#[test]
fn the_shipped_card_fixture_is_a_card_and_an_unknown_field_is_not() {
    let bytes =
        std::fs::read(package_root().join("fixtures/keel-card/valid/card-full.json")).unwrap();
    let card: graphhelm_policy::keel::Card = serde_json::from_slice(&bytes).unwrap();
    assert!(!card.scope_paths.is_empty());
    assert!(card.allowance.is_some());
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["scope"] = serde_json::json!(["src"]);
    assert!(serde_json::from_value::<graphhelm_policy::keel::Card>(value).is_err());
}

#[test]
fn a_card_may_name_its_journeys_and_an_old_card_still_reads() {
    let old =
        std::fs::read(package_root().join("fixtures/keel-card/valid/card-full.json")).unwrap();
    let old: graphhelm_policy::keel::Card = serde_json::from_slice(&old).unwrap();
    assert!(old.journeys.is_empty());
    let new =
        std::fs::read(package_root().join("fixtures/keel-card/valid/card-journeys.json")).unwrap();
    let new: graphhelm_policy::keel::Card = serde_json::from_slice(&new).unwrap();
    assert_eq!(new.journeys, ["checkout"]);
}

#[test]
fn a_touched_screen_without_a_fresh_capture_is_a_warning_and_never_blocks() {
    use graphhelm_policy::keel::{JourneyScreen, check_journeys};
    let screen = |step: &str, scope: &str, not_fresh: Option<&str>| JourneyScreen {
        contract_id: "checkout".into(),
        step_id: step.into(),
        scope_paths: vec![scope.into()],
        not_fresh: not_fresh.map(str::to_owned),
    };
    let screens = [
        screen(
            "cart",
            "web/cart/",
            Some("no capture of this step was read"),
        ),
        screen("pay", "web/pay/", Some("stale")),
        screen("home", "web/home/", None),
    ];
    let findings = check_journeys(&["web/cart/Line.tsx".into(), "web/home".into()], &screens);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].rule, "keel.journey.no_fresh_capture");
    assert!(!findings[0].blocking);
    assert_eq!(findings[0].path.as_deref(), Some("web/cart/Line.tsx"));
    assert_eq!(
        findings[0].detail,
        "checkout/cart: no capture of this step was read"
    );
    assert_eq!(check_journeys(&["web".into()], &screens).len(), 2);
}

#[test]
fn a_body_without_a_filled_identity_line_blocks_at_the_card_path() {
    use graphhelm_policy::keel::{BodySource, check_identity_line};
    let filled = "Session: Author [2ba4e9] (keel-author subagent) \u{b7} Head: 0123abcd\n";
    assert!(check_identity_line(filled, BodySource::PullRequestBody).is_empty());
    assert!(
        check_identity_line(
            &format!("- **{}**", filled.trim()),
            BodySource::PullRequestBody
        )
        .is_empty()
    );
    for body in [
        "Promise: x\nCloses #1\n",
        "Session: <session name> [ref] \u{b7} Head: <sha8>\n",
        "Session: <session name> \u{b7} Head: 0123abcd\n",
        "Session: Author [2ba4e9] \u{b7} Head: <sha8 of your head>\n",
        "Session: Author \u{b7} Head: 0123abc\n",
    ] {
        let findings = check_identity_line(body, BodySource::PullRequestBody);
        assert_eq!(findings.len(), 1, "{body}");
        assert_eq!(findings[0].rule, "keel.card.identity_line_missing");
        assert_eq!(findings[0].path.as_deref(), Some("/card"));
        assert!(findings[0].blocking);
        // A markdown card might not be a body: the same text only warns.
        let findings = check_identity_line(body, BodySource::MarkdownCard);
        assert!(!findings[0].blocking);
    }
}

#[test]
fn a_body_without_a_filled_skills_line_warns_at_the_card_path() {
    for body in [
        "Skills: keel:keel, keel:keel-exec\n",
        "- **Skills:** keel:keel\n",
        "\u{feff}Skills: keel:keel\n",
        "## Skills usadas\n\n- keel:keel\n",
        "### Skills used\nkeel:keel\n",
        "Skills usadas: keel:keel\n",
        "Skills:\n- keel:keel\n",
        "Skills: keel:keel -> keel:keel-exec\n",
    ] {
        assert!(
            graphhelm_policy::keel::check_skills_line(body).is_empty(),
            "{body}"
        );
    }
    for body in [
        "Promise: x\nCloses #1\n",
        "Skills:\n",
        "Skills: <the skills loaded, in order>\n",
        "## Skills usadas\n\n## Next\n",
        "## Skills usadas\n",
        "Session: A [2ba4e9] · Head: 0123abcd\nSkills:\nAdvisor: not available\n",
        "Skills used by authors vary.\n",
    ] {
        let findings = graphhelm_policy::keel::check_skills_line(body);
        assert_eq!(findings.len(), 1, "{body}");
        assert_eq!(findings[0].rule, "keel.card.skills_line_missing");
        assert_eq!(findings[0].path.as_deref(), Some("/card"));
        assert!(!findings[0].blocking);
    }
}

#[test]
fn a_declared_skill_without_a_loaded_record_warns_with_its_name_in_the_path() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills};
    let declared = declared_skills(
        "Session: A [2ba4e9] · Head: 0123abcd\nSkills: `keel:keel`, implement > keel-exec (via the Skill tool)\nAdvisor: not available\n",
    );
    assert_eq!(declared, ["keel:keel", "implement", "keel-exec"]);
    assert_eq!(
        declared_skills("## Skills usadas\n\n- keel:keel\n- keel:keel-exec\n\nRollback: x\n"),
        ["keel:keel", "keel:keel-exec"]
    );
    assert!(declared_skills("Skills: none\n").is_empty());

    let loaded = history_of(
        &[("2ba4e9", "keel:keel", 1), ("2ba4e9", "keel:implement", 2)],
        &[],
        &[],
    );
    let lane = Some("2ba4e9");
    // Declared and loaded: exact, or bare against a namespaced record.
    assert!(check_skills_loaded(&declared[..2], &loaded, lane, NO_TASK).is_empty());
    // Declared and not loaded: one warning per skill, the name in the path.
    let findings = check_skills_loaded(&declared, &loaded, lane, NO_TASK);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule, "keel.card.skill_not_loaded");
    assert_eq!(findings[0].path.as_deref(), Some("/card/skills/keel-exec"));
    assert!(!findings[0].blocking);
    // A namespaced declaration is not satisfied by another namespace.
    let other = ["graphhelm:keel"].map(String::from).to_vec();
    assert_eq!(check_skills_loaded(&other, &loaded, lane, NO_TASK).len(), 1);
}

/// A history of `(actor, skill, sequence)` records, `(actor, sequence, issue)` claims and
/// `(actor, sequence, head sha)` pull request openings; each record's session is the actor's name
/// and the hundred its sequence falls in, so two lanes' sessions never coincide.
fn history_of(
    records: &[(&str, &str, u64)],
    claims: &[(&str, u64, Option<u64>)],
    opens: &[(&str, u64, &str)],
) -> graphhelm_policy::keel::SkillHistory {
    use graphhelm_policy::keel::{PrOpened, SkillHistory, SkillRecord, TaskClaim};
    SkillHistory {
        records: records
            .iter()
            .map(|(actor, name, sequence)| SkillRecord {
                name: (*name).into(),
                actor: (*actor).into(),
                session: Some(format!("session-of-{actor}-{}", sequence / 100)),
                agent: None,
                sequence: *sequence,
            })
            .collect(),
        claims: claims
            .iter()
            .map(|(actor, sequence, issue)| TaskClaim {
                actor: (*actor).into(),
                sequence: *sequence,
                issue: *issue,
            })
            .collect(),
        pr_opens: opens
            .iter()
            .map(|(actor, sequence, head_sha)| PrOpened {
                actor: (*actor).into(),
                sequence: *sequence,
                head_sha: (*head_sha).into(),
            })
            .collect(),
        actors: records
            .iter()
            .map(|r| r.0)
            .chain(claims.iter().map(|c| c.0))
            .chain(opens.iter().map(|o| o.0))
            .map(String::from)
            .collect(),
    }
}

const NO_TASK: graphhelm_policy::keel::TaskRef<'static> = graphhelm_policy::keel::TaskRef {
    head: None,
    issues: &[],
};

/// Contract (#3037): a declared skill counts only when the lane the identity line names loaded it
/// during this task. Regression: the union over every lane and day passed any skill anyone ever
/// loaded.
#[test]
fn a_declared_skill_counts_only_when_the_named_lane_loaded_it_during_this_task() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec\n");
    // Another lane loaded both; the named lane has records of its own for something else.
    let other_lane = history_of(
        &[
            ("author", "keel:keel", 10),
            ("reviewer", "keel:keel", 11),
            ("reviewer", "keel:keel-exec", 12),
        ],
        &[],
        &[],
    );
    let findings = check_skills_loaded(&declared, &other_lane, Some("author"), NO_TASK);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].path.as_deref(), Some("/card/skills/keel-exec"));
    // Loaded after the claim: no finding.
    let during = history_of(
        &[
            ("author", "keel:keel", 51),
            ("author", "keel:keel-exec", 52),
        ],
        &[("author", 50, None)],
        &[],
    );
    assert!(check_skills_loaded(&declared, &during, Some("author"), NO_TASK).is_empty());
    // A claim by another lane does not move this lane's start.
    let foreign_claim = history_of(
        &[
            ("author", "keel:keel", 10),
            ("author", "keel:keel-exec", 11),
        ],
        &[("reviewer", 50, None)],
        &[],
    );
    assert!(check_skills_loaded(&declared, &foreign_claim, Some("author"), NO_TASK).is_empty());
}

/// Contract (#3039): skills a lane loads in one session just before it claims the task count for
/// that task. Regression: the start was the claim itself, so every one of them was reported.
#[test]
fn skills_loaded_just_before_the_claim_count_for_the_task() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec\n");
    let history = history_of(
        &[
            ("author", "keel:keel", 10),
            ("author", "keel:keel-exec", 11),
        ],
        &[("author", 50, None)],
        &[],
    );
    assert!(check_skills_loaded(&declared, &history, Some("author"), NO_TASK).is_empty());
}

/// Contract (#3039): the task is named by the pull request's head sha and the issues the body
/// closes, so a later claim of the same lane does not take this task's loads away. Regression:
/// the newest claim of the lane was the start.
#[test]
fn a_later_claim_of_the_same_lane_does_not_hide_this_tasks_loads() {
    use graphhelm_policy::keel::{TaskRef, check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec\n");
    // The measured shape B: loads, claim, pull request opened, then another task in a new session.
    let history = history_of(
        &[
            ("author", "keel:keel", 10),
            ("author", "keel:keel-exec", 11),
            ("author", "keel:keel", 210),
        ],
        &[("author", 50, Some(7)), ("author", 300, Some(8))],
        &[("author", 60, "0123abcd")],
    );
    let by_head = TaskRef {
        head: Some("0123abcd99999999999999999999999999999999"),
        issues: &[],
    };
    assert!(check_skills_loaded(&declared, &history, Some("author"), by_head).is_empty());
    // With no pull request record, the issue the body closes names the claim.
    let by_issue = TaskRef {
        head: Some("ffffffff"),
        issues: &[7],
    };
    assert!(check_skills_loaded(&declared, &history, Some("author"), by_issue).is_empty());
}

/// Contract (#3039): the loads of one session before the claim all count, however long they took
/// and whatever time the branch's base commit has. Regression: a commit-time bound cut the session
/// in two (measured shape C).
#[test]
fn a_session_loading_in_two_stretches_before_the_claim_counts_whole() {
    use graphhelm_policy::keel::{TaskRef, check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec, graphhelm-work\n");
    let history = history_of(
        &[
            ("author", "keel:keel", 10),
            ("author", "keel:keel-exec", 20),
            ("author", "graphhelm:graphhelm-work", 30),
        ],
        &[("author", 50, Some(7))],
        &[],
    );
    let task = TaskRef {
        head: Some("0123abcd"),
        issues: &[7],
    };
    assert!(check_skills_loaded(&declared, &history, Some("author"), task).is_empty());
}

/// Contract (#3037): a lane whose only records belong to another task is told the skill was not
/// loaded: its claims name other issues, or the pull request opened is another head.
#[test]
fn a_lane_with_only_another_tasks_records_is_flagged() {
    use graphhelm_policy::keel::{TaskRef, check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel\n");
    let history = history_of(
        &[("author", "keel:keel", 10)],
        &[("author", 50, Some(7))],
        &[("author", 60, "aaaaaaaa")],
    );
    let task = TaskRef {
        head: Some("bbbbbbbb"),
        issues: &[8],
    };
    let findings = check_skills_loaded(&declared, &history, Some("author"), task);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].rule, "keel.card.skill_not_loaded");
    // The same lane, the same records, and the body closes the issue it claimed: it counts.
    let own = TaskRef {
        head: Some("bbbbbbbb"),
        issues: &[7],
    };
    assert!(check_skills_loaded(&declared, &history, Some("author"), own).is_empty());
}

/// Contract (#3039): a pull request opened by the lane does not make the lane's newest earlier
/// claim this task's claim when that claim names another issue. Regression (measured shape A): the
/// head sha match took an old claim of another issue, so loads made days later for other work
/// counted and the finding went away.
#[test]
fn a_matching_head_does_not_adopt_a_claim_of_another_issue() {
    use graphhelm_policy::keel::{TaskRef, check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec\n");
    let history = history_of(
        &[
            ("author", "keel:keel", 310),
            ("author", "keel:keel-exec", 315),
        ],
        &[("author", 5, Some(2389))],
        &[
            ("author", 312, "11111111"),
            ("author", 320, "22222222"),
            ("author", 330, "33333333"),
            ("author", 340, "0123abcd"),
        ],
    );
    let task = TaskRef {
        head: Some("0123abcd99999999999999999999999999999999"),
        issues: &[2557],
    };
    let findings = check_skills_loaded(&declared, &history, Some("author"), task);
    assert_eq!(findings.len(), 2, "{findings:?}");
    // The body closes the issue the lane claimed: the claim is this task's, and the loads count.
    let own = TaskRef {
        head: task.head,
        issues: &[2389],
    };
    assert!(check_skills_loaded(&declared, &history, Some("author"), own).is_empty());
}

/// Contract (#3039): loads made before the lane's previous claim were made for that task, and a
/// claim with no issue falls back to the newest claim. Regression (BLOCK on 257d6753): the
/// session reach-back walked past the earlier claim, so issue 1's load counted for issue 2.
#[test]
fn loads_before_the_lanes_previous_claim_belong_to_the_previous_task() {
    use graphhelm_policy::keel::{TaskRef, check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel\n");
    let task = TaskRef {
        head: None,
        issues: &[2],
    };
    // Load at 10, claim of issue 1 at 11, claim of issue 2 at 20, nothing loaded after.
    let history = history_of(
        &[("author", "keel:keel", 10)],
        &[("author", 11, Some(1)), ("author", 20, Some(2))],
        &[],
    );
    let findings = check_skills_loaded(&declared, &history, Some("author"), task);
    assert_eq!(findings.len(), 1, "{findings:?}");
    // The same load made between the two claims is this task's.
    let between = history_of(
        &[("author", "keel:keel", 15)],
        &[("author", 11, Some(1)), ("author", 20, Some(2))],
        &[],
    );
    assert!(check_skills_loaded(&declared, &between, Some("author"), task).is_empty());
    // A claim with no issue after a claim for another issue: it could be this task's, so it
    // anchors as the newest claim and the load between the two counts (as KEEL_CHECK.md says).
    let unnamed = history_of(
        &[("author", "keel:keel", 9)],
        &[("author", 5, Some(1)), ("author", 10, None)],
        &[],
    );
    assert!(check_skills_loaded(&declared, &unnamed, Some("author"), task).is_empty());
}

/// A closing keyword inside a longer word closes nothing.
#[test]
fn a_closing_keyword_inside_a_word_closes_nothing() {
    use graphhelm_policy::keel::closing_issues;
    assert!(closing_issues("prefix #12\ndisclose #5").is_empty());
    let mut found = closing_issues("(Fixes #12) and Closes #3");
    found.sort_unstable();
    assert_eq!(found, vec![3, 12]);
}

/// A body's closing keywords name the issues; other numbers do not.
#[test]
fn closing_issues_reads_the_closing_keywords_only() {
    use graphhelm_policy::keel::closing_issues;
    assert_eq!(
        closing_issues("Fixes #12\nSee #99\ncloses: #3, resolved #4"),
        vec![12, 3, 4]
    );
    assert!(closing_issues("Promise: see #5").is_empty());
}

/// Contract (#3037): with no `task.claimed` record the task starts with the lane's newest session.
#[test]
fn without_a_claim_the_task_starts_with_the_lanes_newest_session() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills};
    let declared = declared_skills("Skills: keel, keel-exec\n");
    // `history_of` gives sequences 10 and 250 different sessions: only the newest session counts.
    let history = history_of(
        &[
            ("author", "keel:keel", 10),
            ("author", "keel:keel-exec", 250),
        ],
        &[],
        &[],
    );
    let findings = check_skills_loaded(&declared, &history, Some("author"), NO_TASK);
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].path.as_deref(), Some("/card/skills/keel"));
}

/// Contract (#3037): an identity ref no event carries, or no ref at all, is reported once under
/// its own code and no skill is called unloaded; a ref is read as the last `[...]` before `Head:`.
#[test]
fn an_identity_ref_with_no_record_is_reported_not_passed() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills, identity_ref};
    let history = history_of(&[("author", "keel:keel", 10)], &[], &[]);
    let declared = declared_skills("Skills: keel\n");
    for lane in [Some("ghost"), None] {
        let findings = check_skills_loaded(&declared, &history, lane, NO_TASK);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].rule, "keel.card.identity_ref_unknown");
        assert_eq!(findings[0].path.as_deref(), Some("/card/identity"));
        assert!(!findings[0].blocking);
    }
    assert_eq!(
        identity_ref(
            "Session: Ronda (zuvemo) [local_143fe79a] (keel-author subagent) · Head: 0123abcd\n"
        )
        .as_deref(),
        Some("local_143fe79a")
    );
    assert_eq!(identity_ref("Session: Author · Head: 0123abcd\n"), None);
}

/// Contract: only the names the author declares as loaded are returned. Regression: prose after
/// the list on the same line, or a "not used" line under the heading, became skill names.
#[test]
fn declared_skills_skips_prose_after_the_list_and_a_not_used_line() {
    use graphhelm_policy::keel::{check_skills_loaded, declared_skills};
    assert_eq!(
        declared_skills(
            "## Skills usadas\nkeel, graphhelm-implement, keel-exec, journey-prove, graphhelm-work (all loaded with the Skill tool in this task). Sem replay: o fluxo é rascunho.\n"
        ),
        [
            "keel",
            "graphhelm-implement",
            "keel-exec",
            "journey-prove",
            "graphhelm-work"
        ]
    );
    let body_two = "## Skills usadas\n`keel`, `graphhelm-implement`, `keel-exec`, `test-audit`, `modern-web-guidance`, `graphhelm-work`\nNão usadas nesta tarefa: `journey-prove` (OBSERVER_MISSING: jornada), `task-plan` (plano na issue).\n";
    let declared = declared_skills(body_two);
    assert_eq!(
        declared,
        [
            "keel",
            "graphhelm-implement",
            "keel-exec",
            "test-audit",
            "modern-web-guidance",
            "graphhelm-work"
        ]
    );
    assert_eq!(
        declared_skills("## Skills used\nkeel\nNot used: task-plan\n"),
        ["keel"]
    );
    assert_eq!(
        declared_skills("## Skills usadas\nkeel\nNão carregadas: task-plan\n"),
        ["keel"]
    );
    // A sentence ends only its own line: a later list item is still declared.
    assert_eq!(
        declared_skills("## Skills usadas\n- keel (first).\n- made-up-skill (second).\n"),
        ["keel", "made-up-skill"]
    );
    // A list marker or an abbreviation is not a sentence end: the unloaded name is still declared.
    for body in [
        "## Skills used\n1. keel\n2. made-up-skill\n",
        "Skills: e.g. keel, made-up-skill\n",
    ] {
        let names = declared_skills(body);
        assert!(names.iter().any(|name| name == "keel"), "{body}");
        assert!(names.iter().any(|name| name == "made-up-skill"), "{body}");
    }
    // A listed name with no record keeps firing, known or not.
    let loaded = history_of(&[("2ba4e9", "keel:keel", 1)], &[], &[]);
    let findings = check_skills_loaded(
        &declared_skills("Skills: keel, made-up-skill\n"),
        &loaded,
        Some("2ba4e9"),
        NO_TASK,
    );
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule, "keel.card.skill_not_loaded");
    assert_eq!(
        findings[0].path.as_deref(),
        Some("/card/skills/made-up-skill")
    );
}

// ---- The rule table in KEEL.md agrees with what `graphhelm keel check` can emit (#3074). ----

const KEEL_TABLE: &str = include_str!("../../../KEEL.md");

/// Every source that builds a `keel check` finding. `include_str!` also makes a change to any of
/// them reach this test.
const CHECK_SOURCES: [(&str, &str); 10] = [
    ("keel_weaker.rs", include_str!("../src/keel_weaker.rs")),
    ("keel.rs", include_str!("../src/keel.rs")),
    ("keel_lines.rs", include_str!("../src/keel_lines.rs")),
    ("keel_deps.rs", include_str!("../src/keel_deps.rs")),
    ("keel_plan.rs", include_str!("../src/keel_plan.rs")),
    ("keel_prove.rs", include_str!("../src/keel_prove.rs")),
    (
        "keel.rs",
        include_str!("../../../apps/cli/src/commands/keel.rs"),
    ),
    (
        "keel_deps.rs",
        include_str!("../../../apps/cli/src/commands/keel_deps.rs"),
    ),
    (
        "keel_guard.rs",
        include_str!("../../../apps/cli/src/commands/keel_guard.rs"),
    ),
    (
        "keel_skills.rs",
        include_str!("../../../apps/cli/src/commands/keel_skills.rs"),
    ),
];

/// `keel*.rs` files that are other subcommands, so no `keel check` finding comes from them.
const OTHER_SUBCOMMANDS: [&str; 2] = ["keel_sabotage.rs", "keel_validation.rs"];

/// `keel.` strings in those sources that name a file, a command or a record, not a rule. A new
/// string of that shape fails the test until it has a row or is listed here.
const NOT_A_RULE: [&str; 6] = [
    "keel.allow.honoured",
    "keel.blocked",
    "keel.passed",
    "keel.plan",
    "keel.verdict",
    "keel.yaml",
];

/// Every rule id the check emits, with whether it refuses the change under the shipped policy. A
/// new id fails the test until it is written here, and a refusing one needs a `blocks` row.
const REFUSES: &[(&str, bool)] = &[
    ("keel.body.oversized_change", false),
    ("keel.card.body_unread", true),
    ("keel.card.identity_line_missing", true),
    ("keel.card.identity_ref_unknown", false),
    ("keel.card.list_unreadable", true),
    ("keel.card.scope_empty", true),
    ("keel.card.scope_not_a_path", true),
    ("keel.card.scope_too_wide", false),
    ("keel.card.skill_not_loaded", false),
    ("keel.card.skills_line_missing", false),
    ("keel.card.too_large", false),
    ("keel.card.too_many_symbols", false),
    ("keel.comments", true),
    ("keel.deps", true),
    ("keel.deps.fewer", true),
    ("keel.diff.unparseable", true),
    ("keel.invariant", false),
    ("keel.journey.card_missing_journey", false),
    ("keel.journey.contract_unreadable", false),
    ("keel.journey.flow_draft", false),
    ("keel.journey.flow_invalid", false),
    ("keel.journey.no_fresh_capture", false),
    ("keel.journey.none", false),
    ("keel.journey.replay_not_green", false),
    ("keel.names", true),
    ("keel.names.no_bare_flag", true),
    ("keel.purpose", true),
    ("keel.rel.atomic", true),
    ("keel.rel.deadline", true),
    ("keel.rel.no_panic", true),
    ("keel.rel.no_swallow", true),
    ("keel.scope.path_outside_card", true),
    ("keel.scope.protected_list_unread", true),
    ("keel.scope.protected_list_unreadable", false),
    ("keel.scope.protected_path_unnamed", true),
    ("keel.surface.new_dependency_over_budget", false),
    ("keel.surface.new_module_over_budget", false),
    ("keel.surface.new_public_fn_over_budget", false),
    ("keel.surface.new_test_over_budget", false),
    ("keel.surface.new_type_over_budget", false),
    ("keel.test.green_on_parent", false),
    ("keel.test.red_on_head", false),
    ("keel.test.unproven", false),
    ("keel.test.weakened", true),
    ("keel.types.boundary", true),
];

struct Row {
    id: &'static str,
    mechanism: &'static str,
    status: &'static str,
}

fn rows() -> Vec<Row> {
    KEEL_TABLE
        .lines()
        .filter(|line| line.starts_with("| `keel."))
        .map(|line| {
            let cells: Vec<&'static str> =
                line.trim_matches('|').split('|').map(str::trim).collect();
            assert_eq!(cells.len(), 5, "a row has five cells: {line}");
            Row {
                id: cells[0].trim_matches('`'),
                mechanism: cells[3],
                status: cells[4],
            }
        })
        .collect()
}

/// The row that names `id`: the row itself or its longest dotted prefix.
fn row_of<'a>(rows: &'a [Row], id: &str) -> Option<&'a Row> {
    rows.iter()
        .filter(|row| {
            id.strip_prefix(row.id)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        })
        .max_by_key(|row| row.id.len())
}

/// Every rule id written as a string literal in the check's sources.
fn emitted_ids() -> std::collections::BTreeSet<&'static str> {
    let mut ids = std::collections::BTreeSet::new();
    for (_, source) in CHECK_SOURCES {
        for (at, _) in source.match_indices("\"keel.") {
            let text = &source[at + 1..];
            let end = text
                .find(|c: char| !(c.is_ascii_lowercase() || c == '_' || c == '.'))
                .unwrap_or(text.len());
            let id = text[..end].trim_end_matches('.');
            if !NOT_A_RULE.contains(&id) {
                ids.insert(id);
            }
        }
    }
    ids
}

/// A head that holds only the CLI's atomic writer.
fn writer_only(path: &str) -> Option<String> {
    (path == "apps/cli/src/commands/atomic.rs").then(String::new)
}

/// A new TypeScript test with no command to run it: unproven, so no worktree is made and no runner
/// is called.
fn unproven_test_findings() -> Vec<graphhelm_policy::keel::Finding> {
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let options = graphhelm_policy::keel_prove::ProveOptions {
        repo: repo.clone(),
        base: "HEAD".into(),
        head: "HEAD".into(),
        target_dir: repo.join("unused-target"),
        scratch_root: repo.join("unused-scratch"),
        timeout: std::time::Duration::from_secs(30),
        command: None,
    };
    let added = diff("src/a.test.ts", true, "it('adds', () => {});\n");
    graphhelm_policy::keel_prove::prove_new_tests(&added, &options, |_, _| {
        Err("no test is run".into())
    })
    .unwrap()
    .findings
}

/// Diffs and bodies that break the rule of one row, run through the check's public functions under
/// the shipped policy.
fn specimens(row: &str) -> Vec<graphhelm_policy::keel::Finding> {
    use graphhelm_policy::keel::{
        BodySource, JourneyScreen, body_unread, changed_paths, check_identity_line,
        check_invariants, check_journeys, check_scope,
    };
    let policy = shipped_policy();
    let line = |path: &str, text: &str| {
        graphhelm_policy::keel_lines::check_lines(
            &diff(path, true, text),
            &writer_only,
            "2026-01-01",
        )
        .findings
    };
    let over_budget = || {
        let lines = usize::try_from(policy.body.max_file_lines_delta).unwrap() + 1;
        let body = "pub fn added() {}\n".repeat(lines);
        classify_write(&diff("src/a.rs", true, &body), &policy, None, Mode::Full).findings
    };
    match row {
        "keel.card" => {
            let mut found = check_card(&[], &[], 0, &policy.card);
            found.extend(check_identity_line("", BodySource::PullRequestBody));
            found.extend(body_unread());
            found
        }
        "keel.diff" => classify_write("not a diff", &policy, None, Mode::Full).findings,
        "keel.scope" => check_scope(
            &changed_paths(&diff("src/b.rs", true, "fn b() {}\n")),
            &["src/a.rs".to_owned()],
        ),
        "keel.names" => line("src/a.rs", "struct SessionManager;\n"),
        "keel.names.no_bare_flag" => line("src/a.rs", "open(path, true);\n"),
        "keel.rel.no_panic" => line("src/a.rs", "let value = read().unwrap();\n"),
        "keel.rel.deadline" => line("src/a.rs", "let done = child.wait();\n"),
        "keel.rel.no_swallow" => line("src/a.rs", "let _ = remove(path);\n"),
        "keel.surface" | "keel.body" => over_budget(),
        "keel.purpose" => line("src/a.rs", "fn main_loop() {}\n"),
        "keel.comments" => line("src/a.rs", "// let old = read(path);\n"),
        "keel.types.boundary" => line("src/a.ts", "export const read = (value: any) => value;\n"),
        "keel.rel.atomic" => line("apps/cli/src/a.rs", "std::fs::write(path, text)?;\n"),
        "keel.deps" => line(
            "core/graph/Cargo.toml",
            "graphhelm-cli = { path = \"../../apps/cli\" }\n",
        ),
        "keel.invariant" => check_invariants(
            &changed_paths(&diff("src/a.rs", true, "fn a() {}\n")),
            &[("events".to_owned(), vec!["src".to_owned()])].into(),
        ),
        "keel.journey" => check_journeys(
            &["apps/studio".to_owned()],
            &[JourneyScreen {
                contract_id: "checkout".into(),
                step_id: "pay".into(),
                scope_paths: vec!["apps/studio".into()],
                not_fresh: Some("no capture".into()),
            }],
        ),
        "keel.test" => unproven_test_findings(),
        "keel.test.weakened" => graphhelm_policy::keel_weaker::check_weaker_tests(
            &diff("tests/a.rs", false, "#[ignore]\n"),
            "",
        ),
        "keel.deps.fewer" => graphhelm_policy::keel_deps::check_new_dependencies(
            &[],
            &[("Cargo.toml".into(), vec!["left-pad".into()])],
            &[],
        ),
        _ => Vec::new(),
    }
}

#[test]
fn every_rule_id_the_check_can_emit_has_a_row_that_admits_it() {
    let rows = rows();
    assert_eq!(
        emitted_ids(),
        REFUSES.iter().map(|(id, _)| *id).collect(),
        "REFUSES lists every id the check emits, no more and no fewer"
    );
    for (id, refuses) in REFUSES {
        assert!(
            !refuses || row_of(&rows, id).is_some_and(|row| row.status == "blocks"),
            "`{id}` refuses a change and its row does not say blocks"
        );
    }
    for id in emitted_ids() {
        let row = row_of(&rows, id)
            .unwrap_or_else(|| panic!("the check emits `{id}` and KEEL.md has no row for it"));
        assert!(
            row.status == "blocks" || row.status == "warns",
            "the check emits `{id}` but the row `{}` says `{}`",
            row.id,
            row.status
        );
    }
    for folder in ["src", "../../apps/cli/src/commands"] {
        let folder = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(folder);
        for entry in std::fs::read_dir(folder).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(
                !name.starts_with("keel")
                    || OTHER_SUBCOMMANDS.contains(&name.as_str())
                    || CHECK_SOURCES.iter().any(|(source, _)| *source == name),
                "{name} is not read by this test"
            );
        }
    }
}

#[test]
fn every_row_of_the_table_does_what_its_status_says() {
    let rows = rows();
    for row in &rows {
        let decided = row.status == "blocks" || row.status == "warns";
        if decided && row.mechanism.contains("keel check") {
            assert!(
                emitted_ids()
                    .iter()
                    .any(|id| row_of(&rows, id).is_some_and(|own| own.id == row.id)),
                "`{}` names keel check, and the check emits no id under it",
                row.id
            );
        }
        let found: Vec<_> = specimens(row.id)
            .into_iter()
            .filter(|finding| row_of(&rows, &finding.rule).is_some_and(|own| own.id == row.id))
            .collect();
        assert!(
            !found.is_empty() || row.status == "review" || row.id == "keel.dead",
            "`{}` has no specimen, so its status is not checked",
            row.id
        );
        for finding in &found {
            // An id built at run time (`keel.invariant.<class>`) is listed by its stem.
            let listed = REFUSES
                .iter()
                .filter(|(id, _)| finding.rule.starts_with(id))
                .max_by_key(|(id, _)| id.len());
            // A count blocks only under the block policy; the shipped one reports it.
            assert_eq!(
                listed.map(|(_, refuses)| *refuses),
                Some(finding.blocking),
                "`{}` disagrees with REFUSES",
                finding.rule
            );
        }
        match row.status {
            "blocks" if row.mechanism.contains("keel check") => assert!(
                found.iter().any(|finding| finding.blocking),
                "`{}` says blocks, and no specimen of it is refused",
                row.id
            ),
            // Clippy is the one other tool a row names: the reached plan must still deny warnings.
            "blocks" => {
                assert!(
                    row.id == "keel.dead" && row.mechanism.contains("cargo clippy"),
                    "`{}` says blocks through a tool this test does not know",
                    row.id
                );
                assert!(
                    include_str!("../../../tools/reached-tests/reached_tests.py")
                        .contains(r#""--all-targets", "--all-features", "--", "-D", "warnings"]"#),
                    "the reached plan no longer runs clippy with -D warnings"
                );
            }
            "warns" => assert!(
                found.iter().all(|finding| !finding.blocking),
                "`{}` says warns, and the check refuses it",
                row.id
            ),
            "review" => {}
            status => panic!(
                "`{}` has status `{status}`: blocks, warns or review",
                row.id
            ),
        }
    }
}

/// Each rule of #3075: the change that breaks it is refused under its id, and the same change
/// repaired passes.
#[test]
fn each_added_line_rule_refuses_the_break_and_passes_the_repair() {
    let found = |path: &str, is_new: bool, body: &str| -> Vec<String> {
        graphhelm_policy::keel_lines::check_lines(
            &diff(path, is_new, body),
            &writer_only,
            "2026-01-01",
        )
        .findings
        .into_iter()
        .map(|finding| finding.rule)
        .collect()
    };
    let cases: [(&str, &str, bool, &str, &str); 9] = [
        (
            "keel.purpose",
            "src/a.rs",
            true,
            "use std::fs;",
            "//! Reads the card.",
        ),
        (
            "keel.purpose",
            "tools/a.py",
            true,
            "#!/usr/bin/env python3\nimport os",
            "#!/usr/bin/env python3\n\"\"\"Reads the card.\"\"\"",
        ),
        (
            "keel.comments",
            "src/a.rs",
            false,
            "// store.append(event)?;",
            "// The store is append-only; a retry is safe.",
        ),
        (
            "keel.comments",
            "src/a.ts",
            false,
            "// const total = sum(items);",
            "/// const total = sum(items);",
        ),
        (
            "keel.comments",
            "a.py",
            false,
            "# import os",
            "# import the module lazily: it is slow",
        ),
        (
            "keel.types.boundary",
            "src/a.ts",
            false,
            "export function read(value: any) {}",
            "export function read(value: unknown) {}",
        ),
        (
            "keel.rel.atomic",
            "apps/cli/src/a.rs",
            false,
            "std::fs::write(path, text)?;",
            "atomic_write(path, text)?;",
        ),
        (
            "keel.deps",
            "core/graph/Cargo.toml",
            false,
            "graphhelm-cli.workspace = true",
            "graphhelm-events.workspace = true",
        ),
        (
            "keel.deps",
            "core/graph/Cargo.toml",
            false,
            "other = { path = \"../../apps/cli\" }",
            "other = { path = \"../events\" }",
        ),
    ];
    for (rule, path, is_new, broken, repaired) in cases {
        assert_eq!(found(path, is_new, broken), [rule], "{path}: {broken}");
        assert!(
            found(path, is_new, repaired).is_empty(),
            "{path}: {repaired}"
        );
    }
    // A tree without the writer is not told to call it, and attributes may precede the purpose.
    assert!(
        graphhelm_policy::keel_lines::check_lines(
            &diff("apps/cli/src/a.rs", false, "std::fs::write(path, text)?;"),
            &|_| None,
            "2026-01-01",
        )
        .findings
        .is_empty()
    );
    assert!(
        found(
            "src/a.rs",
            true,
            "#![forbid(unsafe_code)]\n\n//! Reads the card."
        )
        .is_empty()
    );
    // An edit to an existing file owes no purpose line, and a core writer has no shared one to call.
    assert!(found("src/a.rs", false, "use std::fs;").is_empty());
    assert!(
        found(
            "core/events/src/a.rs",
            false,
            "std::fs::write(path, text)?;"
        )
        .is_empty()
    );
    assert!(
        found(
            "apps/cli/src/a_tests.rs",
            false,
            "std::fs::write(path, text)?;"
        )
        .is_empty()
    );
}

/// The line-rule ids `check_lines` reports for one file of `body` added lines, its text at the head.
fn line_hits(path: &str, is_new: bool, body: &str) -> Vec<String> {
    let text = body.to_owned();
    graphhelm_policy::keel_lines::check_lines(
        &diff(path, is_new, body),
        &move |asked| (asked == path).then(|| text.clone()),
        "2026-01-01",
    )
    .findings
    .into_iter()
    .map(|finding| finding.rule)
    .collect()
}

/// #3176: code after the `*/` of a block comment is judged when its line starts with `//`; an
/// ordinary `//` comment that merely holds `*/` is not.
#[test]
fn code_after_a_closing_comment_on_a_slash_line_is_judged() {
    let refused = [
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "/* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "fn f() {\nlet q = '\"'; /* why\na\nb\nc\nd\ne\nf\ng\nh\ni\nj\n// old */ x.unwrap();\n}",
        ),
        (
            "src/a.ts",
            "keel.rel.no_panic",
            "/* why\n// old */ throw \"bad\";",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "*p = 1; /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "p.x = 1; /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "/* see http://x\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "let s = \"*/\"; /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "/* a */ b(); /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "/* \"/*\"\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "let s = \"a\nb\"; /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.rs",
            "keel.rel.no_panic",
            "let s = r\"C:\\\"; /* why\n// old */ x.unwrap();",
        ),
        (
            "src/a.ts",
            "keel.rel.no_panic",
            "*gen() { /* why\n// old */ throw \"bad\";",
        ),
        (
            "src/a.ts",
            "keel.rel.no_panic",
            "const s = `a\nb`; /* why\n// old */ throw \"bad\";",
        ),
    ];
    for (path, rule, body) in refused {
        assert_eq!(line_hits(path, false, body), [rule], "{body}");
    }
    let passed = [
        ("src/a.rs", "// see */ x.unwrap();"),
        ("src/a.rs", "let glob = \"a/*\";\n// b */ x.unwrap();"),
        (
            "src/a.rs",
            "fn f<'a>(x: &'a str) {} // don't /*\n// b */ x.unwrap();",
        ),
        ("src/a.rs", "/* why */\n// b */ x.unwrap();"),
        ("src/a.ts", "// see /* here\n// b */ throw \"bad\";"),
        ("src/a.rs", "*p = 1;\n// b */ x.unwrap();"),
        ("src/a.rs", "/*\n * why */\n// b */ x.unwrap();"),
        ("src/a.rs", "// a /* b\n// c */ x.unwrap();"),
        ("src/a.rs", "let s = \"a\n/* b\";\n// c */ x.unwrap();"),
        ("src/a.rs", "let s = r#\"a \" /* b\"#;\n// c */ x.unwrap();"),
        ("src/a.ts", "const s = `\n/*\n`;\n// b */ throw \"bad\";"),
    ];
    for (path, body) in passed {
        assert_eq!(line_hits(path, false, body), Vec::<String>::new(), "{body}");
    }
}

/// `keel.types.boundary` refuses the word `any` on an `export` line wherever a type can stand, and
/// not in a comment, a string, a longer identifier or a property, method or declaration name.
#[test]
fn an_exported_any_is_refused_wherever_a_type_stands_and_nowhere_else() {
    let refused = [
        "export type Payload = any;",
        "export type Reader = (path: string) => any;",
        "export type Pair = [any, string];",
        "export type List = Array<string> | (any)[];",
        "export type Later = Promise<any>;",
        "export type Bag = Record<string, any>;",
        "export type Middle = Map<string, any, number>;",
        "export type Either = any | string;",
        "export type Or = string | any;",
        "export type Frozen = readonly any[];",
        "export type Fallback<T = any> = T[];",
        "export type Bound<T extends any> = T;",
        "export type Keys = keyof any;",
        "export type Other<T> = T extends string ? T : any;",
        "export type Then<T> = T extends string ? any : T;",
        "export type Field = { value?: any };",
        "export type Spread = [string, ...any[]];",
        "export function read(value: any) {}",
        "export function read(): any {}",
        "export function is(value: unknown): value is any {}",
        "export const cast = value as any;",
        "export const twice = value as any as Payload;",
        "export const first = <any>value;",
        "export type Noted = any /* why */;",
        "export const sum = a as any + 1;",
        "export const rest = a as any % 2;",
        "export const same = a as any !== b;",
        "export const kind = a as any instanceof Store;",
    ];
    // No type stands in these, and the check's limits name each as refused.
    let named_limits = [
        "export enum Kind { all, any }",
        "export const { all, any } = combinators;",
        "export const WORDS = /\\b(any|all)\\b/;",
        "export const Note = () => <p>one, any, two</p>;",
    ];
    for line in named_limits {
        assert_eq!(
            line_hits("src/a.tsx", false, line),
            ["keel.types.boundary"],
            "{line}"
        );
    }
    let allowed = [
        "export type Payload = unknown; // any later",
        "export type Payload = unknown; /* shape: any */",
        "export const kind = \"any\";",
        "export const hint = 'Pick: any';",
        "export const anyOf = (list: string[]) => list;",
        "export const many: Company = make();",
        "export type Field = { any: string };",
        "export type Maybe = { readonly any?: string };",
        "export const loose = schema.any();",
        "export const first = Promise.any(tries);",
        "export const rule = any(list);",
        "export function any(list: string[]) {}",
        "export type Box = { any<T>(value: T): T };",
        "export const any = 1;",
        "export { all, any } from \"./combinators\";",
        "export type { any, all } from \"./combinators\";",
        "export { value as any };",
        "export const Note = () => <p>Pick any item</p>;",
        "export const Tail = () => <p>any</p>;",
        "export const A = () => <p>same as any</p>;",
        "export const B = () => <p>as good as any!</p>;",
    ];
    let missed: Vec<&str> = refused
        .into_iter()
        .filter(|line| line_hits("src/a.ts", false, line) != ["keel.types.boundary"])
        .collect();
    let wrong: Vec<&str> = allowed
        .into_iter()
        .filter(|line| !line_hits("src/a.tsx", false, line).is_empty())
        .collect();
    assert!(
        missed.is_empty() && wrong.is_empty(),
        "not refused: {missed:#?}\nwrongly refused: {wrong:#?}"
    );
}

/// `keel.deps` reads a dependency written as its own table header, and a renamed one.
#[test]
fn a_dependency_table_header_is_read_by_the_inward_rule() {
    let mut wrong = Vec::new();
    for header in [
        "[dependencies.graphhelm-cli]",
        "[dev-dependencies.graphhelm-cli]",
        "[target.'cfg(unix)'.dependencies.graphhelm]",
        "dependencies.graphhelm-cli = \"1\"",
        "helm={package=\"graphhelm-cli\"}",
        "helm = { package = 'graphhelm-cli', version = \"1\" }",
    ] {
        let found = line_hits("core/graph/Cargo.toml", false, header);
        if found != ["keel.deps"] {
            wrong.push(format!("{header}: {found:?}"));
        }
    }
    assert!(
        line_hits(
            "core/graph/Cargo.toml",
            false,
            "[dependencies.graphhelm-events]"
        )
        .is_empty()
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A multi-line inner attribute and any spelling of a docstring may open a new file, and prose that
/// ends in `;` is not commented-out code.
#[test]
fn a_long_attribute_a_prefixed_docstring_and_prose_pass() {
    let mut wrong = Vec::new();
    for (path, body) in [
        (
            "src/a.rs",
            "#![allow(\nclippy::a,\nclippy::b\n)]\n//! Reads the card.",
        ),
        ("a.py", "u'''Reads the card.'''"),
        ("a.py", "U\"\"\"Reads the card.\"\"\""),
        ("a.py", "R'''Reads the card.'''"),
        ("a.py", "'Reads the card.'"),
    ] {
        if !line_hits(path, true, body).is_empty() {
            wrong.push(format!("{path}: {body}"));
        }
    }
    for line in [
        "// let the caller decide (it knows the root);",
        "// return early when the list is empty (see above);",
        "// use the helper in keel::lines (it is shared);",
        "// total = the sum of every part;",
    ] {
        if !line_hits("src/a.rs", false, line).is_empty() {
            wrong.push(line.to_owned());
        }
    }
    // What stays code.
    for line in [
        "// let total = sum(items);",
        "// let mut seen = BTreeSet::new();",
        "// use std::fs::write;",
        "// return Err(Error::new(\"not a card\"));",
        "// store.append(event)?;",
        "// const kind = value as unknown as Kind;",
        "// export default new Store(root);",
        "// let name: &'a str = entry.name();",
    ] {
        if line_hits("src/a.rs", false, line) != ["keel.comments"] {
            wrong.push(format!("not refused: {line}"));
        }
    }
    // The purpose line is still owed after the attribute.
    assert_eq!(
        line_hits("src/a.rs", true, "#![allow(\nclippy::a\n)]\nuse std::fs;"),
        ["keel.purpose"]
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Each form of commented-out code that `keel.comments` reads is refused, and a sentence that only
/// starts like one passes.
#[test]
fn commented_out_code_is_refused_and_a_sentence_is_not() {
    let rust = [
        "println!(\"x\");",
        "dbg!(value);",
        "assert!(ok);",
        "x.y().await;",
        "store.lock()?.append(event)?;",
        "items.iter().collect::<Vec<_>>();",
        "return;",
        "break;",
        "continue;",
        "struct Foo {",
        "pub struct Foo<T> {",
        "pub(crate) enum Kind {",
        "impl Display for Foo {",
        "mod tests {",
        "pub(crate) fn run() {",
        "async fn run() {",
        "pub(super) struct Foo {",
        "unsafe impl Send for Foo {",
        "impl<T> Show for Foo<T> {",
    ];
    let typescript = [
        "await save(x);",
        "throw new Error(\"x\");",
        "new Store(root).open();",
        "if (x) return;",
        "if (done) return value;",
        "if (!ok) throw new Error(\"x\");",
        "if (ready) start();",
        "export class Store extends Base {",
        "interface Card {",
        "export async function run() {",
        "x += 1;",
    ];
    let python = [
        "x += 1",
        "total -= tax(x)",
        "raise ValueError(\"x\")",
        "await save(x)",
        "if a.ready:",
        "if not ok(x):",
        "if x == 1:",
        "if x is None:",
        "elif self.done:",
        "while queue.pop():",
        "self.a = b",
        "main()",
        "store.open(root).close()  # later",
        "return save(x, y)",
    ];
    // A sentence that starts with a call, a keyword or a name is not code.
    let braced_prose = [
        "main() reads the card (see above)",
        "main() reads the card (see above);",
        "read() then write() (in that order);",
        "if a lock is held, wait for it;",
        "if (and only if) the lock is held, wait;",
        "return the first one that matches",
        "await the reply before writing",
        "await the reply (with a deadline);",
        "throw away what is left (all of it);",
        "new() is the only constructor (see below);",
        "struct of arrays, see the loop {",
        "class of errors {",
        "continue with the next one;",
        // Forms named as not seen.
        "foo(bar)",
        "if x { return; }",
    ];
    let python_prose = [
        "main() reads the card (see above)",
        "read() then write() (in that order)",
        "if a lock is held, wait for it;",
        "if the card is missing:",
        "if the list is None:",
        "if needed (see below):",
        "while the lock is held:",
        "return the first one that matches",
        "await the reply before writing",
        "raise the limit (only once)",
        "total = the sum of every part (see above)",
        "self.a = the reply (if any)",
        "key = value",
        "x = y, then z.",
        "class of errors we retry:",
        "def is short for define:",
        // Forms named as not seen.
        "if x:",
        "x = y",
        "else:",
    ];
    let mut wrong = Vec::new();
    let mut judge = |path: &str, marker: &str, lines: &[&str], code: bool| {
        for line in lines {
            let found = line_hits(path, false, &format!("{marker} {line}"));
            if (found == ["keel.comments"]) != code {
                wrong.push(format!("{path}: {marker} {line}"));
            }
        }
    };
    judge("src/a.rs", "//", &rust, true);
    judge("src/a.ts", "//", &typescript, true);
    judge("a.py", "#", &python, true);
    judge("src/a.rs", "//", &braced_prose, false);
    judge("src/a.ts", "//", &braced_prose, false);
    judge("a.py", "#", &python_prose, false);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A commented-out statement is refused without its `;` too (#3169), and a comment that names a
/// call, states a formula or starts with a keyword passes.
#[test]
fn commented_out_code_without_a_semicolon_is_refused_and_prose_is_not() {
    let both = [
        "let total = sum(items)",
        "const name = entry.name",
        "return save(x, y)",
        "await store.flush()",
        "throw new Error(\"not a card\")",
        "total = sum(items)",
        "store.append(event)?",
        "Store::open(path)?",
        "client.send(request).await?",
        "println!(\"{total}\")",
        "items.iter().for_each(drop)  // later",
    ];
    let prose = [
        // Names, formulas and links a comment may hold.
        "foo(bar)",
        "O(n)",
        "max(a, b)",
        "store.append()",
        "main() reads the card (see above)",
        "see store.append(event) for the order",
        "e.g. store.append(event)",
        "https://example.com/a(b)",
        "width = the sum of every part (see above)",
        "area = width * height",
        "0 = ok",
        "x = y, then z.",
        // Keywords used as words.
        "let the reader see the card",
        "let x = y, then stop",
        "const values are inlined",
        "return early",
        "return the first one (if any)",
        "await the reply (with a deadline)",
        "throw away what is left",
        "use the cache",
        "import order matters",
        "export is handled by the host",
        "continue",
    ];
    let mut wrong = Vec::new();
    for path in ["src/a.rs", "src/a.ts"] {
        for (lines, code) in [(&both[..], true), (&prose[..], false)] {
            for line in lines {
                let found = line_hits(path, false, &format!("// {line}"));
                if (found == ["keel.comments"]) != code {
                    wrong.push(format!("{path}: // {line}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `keel.rel.no_swallow` refuses a `catch` block that only returns nothing, on one line or over
/// several (#3169). A block that logs, rethrows, returns a typed error or a value passes.
#[test]
fn a_catch_that_only_returns_nothing_is_refused_and_a_handled_one_is_not() {
    let refused = [
        "try { return read(); } catch { return null; }",
        "try { save(); } catch (error) { return; }",
        "try { save(); } catch (error: unknown) { return undefined }",
        "try {\n  return read();\n} catch {\n  return null;\n}",
        "try {\n  return read();\n} catch (error) {\n  // Nothing to do.\n  return null;\n}",
        "try {\n  return read();\n}\ncatch (e)\n{\n  /* absent */\n  return null\n}",
        // Block comments whose inner lines have no `*`, and their neighbours.
        "try {\n  a();\n} catch {\n  /* The file may be absent,\n  and that is fine. */\n  return null;\n}",
        "try {\n  a();\n} catch {\n  /* See\n  https://example.com/why */ return null;\n}",
        "try {\n  a();\n} catch {\n  /* It\n  can't matter */ return null; /* done */\n}",
        "try {\n  a();\n} catch {\n  /* one */ /* two\n  */\n  return /* three */ null;\n}",
        "try {\n  a(\"/*\", '//');\n} catch {\n  return null;\n}",
        "/* a comment that opened\n  above */ try { a(); } catch { return null; }",
        "try {\n  a();\n} catch {\n  /*\n  * Absent is fine.\n  */\n  return null;\n}",
        "try {\n  a();\n} catch {\n  /* absent\n  */ return null;\n}",
        "try { a(); } /* x */ catch { return null; }",
        // The line that closes the comment starts with `//` (#3176).
        "try {\n  a();\n} catch {\n  /* why\n  // old */ return null;\n}",
        "try {\n  a();\n} catch {\n  /* why\n  // old */ return null; // done\n}",
    ];
    let passed = [
        "try { return read(); } catch (error) { log(error); return null; }",
        "try {\n  return read();\n} catch (error) {\n  console.warn(\"read\", error);\n  return null;\n}",
        "try { return read(); } catch (error) { throw new Error(\"read\", { cause: error }); }",
        "try { return read(); } catch (error) { return { ok: false, error }; }",
        "try { return read(); } catch (error) { return err(error); }",
        "try { return read(); } catch { return false; }",
        "try { return read(); } catch { return nullReply(); }",
        "try { return read(); } catch {\n  return null ?? fallback;\n}",
        "try { read(); } catch (error) { report(error); }\nreturn null;",
        "if (!found) {\n  return null;\n}",
        "read().catch((error) => { return report(error); });\nfunction f() {\n  return null;\n}",
        "// a catch { return null; } would hide the reason",
        "const text = \"catch { return null; }\";",
        "/* The old form:\n  try { a(); } catch {\n  return null;\n  }\n*/\nrun();",
        "/* never closed\n  try { a(); } catch { return null; }",
        "class Pending { catch(onError) { return null; } }",
        "try {\n  a();\n} catch (e) {\n  // old */ return null;\n  throw e;\n}",
        "try {\n  a();\n} catch (e) {\n  /* one */\n  /* why\n  // return null; */\n  throw e;\n}",
        "/**\n * why\n * why\n * why\n * why\n * why\n * why\n * why\n * why\n * why\n * try { a(); } catch { return null; }\n */",
    ];
    let mut wrong = Vec::new();
    for (bodies, expected) in [(&refused[..], 1), (&passed[..], 0)] {
        for body in bodies {
            let found = line_hits("src/a.ts", false, body);
            let swallowed = found.iter().filter(|rule| *rule == "keel.rel.no_swallow");
            if swallowed.count() != expected {
                wrong.push(format!("{expected}: {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_line_rules_read_odd_spellings_as_their_rows_say() {
    let mut wrong = Vec::new();
    let mut judge = |path: &str, new: bool, body: &str, rule: &str, refused: bool| {
        if line_hits(path, new, body).iter().any(|hit| hit == rule) != refused {
            wrong.push(format!("{path} {rule} {refused}: {body}"));
        }
    };
    let any = "keel.types.boundary";
    judge(
        "src/a.ts",
        false,
        "export const l = a as any < b;",
        any,
        true,
    );
    judge(
        "src/a.ts",
        false,
        "export const l = a as any <= b;",
        any,
        true,
    );
    judge(
        "src/a.ts",
        false,
        "export const h = k as any in o;",
        any,
        true,
    );
    let comments = "keel.comments";
    judge(
        "src/a.rs",
        false,
        "// pub async unsafe fn run() {",
        comments,
        true,
    );
    judge("src/a.rs", false, "//// let x = read();", comments, true);
    judge("a.py", false, "## x = load()", comments, true);
    let deps = "keel.deps";
    let core = "core/graph/Cargo.toml";
    judge(
        core,
        false,
        "x = { package = 'graphhelm', version = \"1\" }",
        deps,
        true,
    );
    judge(
        core,
        false,
        "x = { path = '..\\..\\apps\\cli' }",
        deps,
        true,
    );
    judge(
        core,
        false,
        "x = { path = \"../../webapps/x\" }",
        deps,
        false,
    );
    // `keel.rel.atomic` speaks only where the tree has the shared writer, so every file is there.
    for (line, refused) in [
        ("tokio::fs::write(path, text).await?;", true),
        ("my_fs::write(path, text)?;", false),
    ] {
        let added = diff("apps/cli/src/a.rs", false, line);
        let hit = graphhelm_policy::keel_lines::check_lines(
            &added,
            &|_| Some(line.to_owned()),
            "2026-01-01",
        )
        .findings
        .iter()
        .any(|finding| finding.rule == "keel.rel.atomic");
        assert_eq!(hit, refused, "{line}");
    }
    let purpose = "keel.purpose";
    judge(
        "a.py",
        true,
        "\u{feff}#!/usr/bin/env python\nimport os",
        purpose,
        true,
    );
    judge(
        "a.py",
        true,
        "# vim: set fileencoding=utf-8 :\nimport os",
        purpose,
        true,
    );
    judge(
        "a.py",
        true,
        "# -*- coding=utf-8 -*-\nimport os",
        purpose,
        true,
    );
    judge(
        "a.py",
        true,
        "# Notes on coding: the wire format.\nimport os",
        purpose,
        false,
    );
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `keel.deps.fewer`, the decision on sets: new is new to its own registry, and a name is a word.
#[test]
fn a_new_name_is_refused_unless_it_was_had_or_is_named() {
    use graphhelm_policy::keel_deps::{Ecosystem, check_new_dependencies};
    let had = [
        (Ecosystem::Cargo, "serde_json".to_owned()),
        (Ecosystem::Python, "Zope.Interface".to_owned()),
    ];
    let changed = [
        (
            "a/Cargo.toml".to_owned(),
            vec![
                "Serde-JSON".to_owned(),
                "tokio".to_owned(),
                "log".to_owned(),
            ],
        ),
        ("b/Cargo.toml".to_owned(), vec!["log".to_owned()]),
        (
            "package.json".to_owned(),
            vec!["serde_json".to_owned(), "@types/node".to_owned()],
        ),
        (
            "pyproject.toml".to_owned(),
            vec!["zope-interface".to_owned()],
        ),
    ];
    let texts = ["uses Tokio@1.2, `@types/node`, tokio/log and catalog.".to_owned()];
    let found: Vec<(String, String)> = check_new_dependencies(&had, &changed, &texts)
        .into_iter()
        .map(|finding| {
            assert!(finding.blocking);
            let name = finding.detail.split('`').nth(1).unwrap_or_default();
            (finding.path.unwrap_or_default(), name.to_owned())
        })
        .collect();
    // `log` once although two manifests add it; `serde_json` is had in Cargo, not in npm.
    let expected = [("a/Cargo.toml", "log"), ("package.json", "serde_json")];
    assert_eq!(
        found,
        expected.map(|(path, name)| (path.to_owned(), name.to_owned()))
    );
}

/// The paths `keel.test.weakened` refuses in `diff`, for an empty body.
fn weaker(diff: &str) -> Vec<String> {
    let mut paths: Vec<String> = graphhelm_policy::keel_weaker::check_weaker_tests(diff, "")
        .into_iter()
        .filter_map(|finding| finding.path)
        .collect();
    paths.sort_unstable();
    paths
}

#[test]
fn a_test_renamed_to_a_name_nothing_runs_is_a_weaker_test() {
    let moved = |from: &str, to: &str| {
        format!(
            "diff --git a/{from} b/{to}\nsimilarity index 100%\nrename from {from}\nrename to {to}\n"
        )
    };
    let beside = diff("src/a.rs", false, "let a = 1;\n");
    for (from, to) in [
        ("tests/test_a.py", "tests/test_a.py.off"),
        ("src/a.test.ts", "src/a.test.ts.bak"),
        ("tests/test_a.py", "src/a.py"),
    ] {
        assert_eq!(weaker(&(moved(from, to) + &beside)), [to], "{from}");
    }
    let edited = "diff --git a/tests/test_a.py b/src/a.py\nrename from tests/test_a.py\n\
                  rename to src/a.py\n--- a/tests/test_a.py\n+++ b/src/a.py\n\
                  @@ -1 +1 @@\n-assert a\n+a = 1\n";
    assert_eq!(weaker(edited), ["src/a.py"]);
    // The deletion record's row names the head path, as the line does.
    let off = moved("tests/test_a.py", "tests/test_a.py.off");
    let rows = |body: &str| graphhelm_policy::keel_weaker::check_weaker_tests(&off, body).len();
    assert_eq!(rows("| Test | tests/test_a.py.off |"), 0);
    assert_eq!(rows("| Test | tests/test_a.py |"), 1);
    for (from, to) in [
        ("tests/test_a.py", "tests/test_b.py"),
        ("src/a.py", "tests/test_a.py"),
        ("tests/data.json", "src/data.json"),
    ] {
        assert!(weaker(&moved(from, to)).is_empty(), "{from}");
    }
    let new_test = "diff --git a/src/a.py b/tests/test_a.py\nrename from src/a.py\n\
                    rename to tests/test_a.py\n--- a/src/a.py\n+++ b/tests/test_a.py\n\
                    @@ -1 +1 @@\n-a = 1\n+@skip\n";
    assert!(weaker(new_test).is_empty());
}

#[test]
fn a_line_that_looks_like_a_header_does_not_end_a_hunk() {
    let file = "diff --git a/tests/a.rs b/tests/a.rs\n--- a/tests/a.rs\n+++ b/tests/a.rs\n";
    for hunk in [
        "@@ -1 +1 @@\n+++ tests/notes\n-assert!(a);\n",
        "@@ -1,2 +0,0 @@\n--- /dev/null\n-assert!(a);\n",
        // A removed and an added line that look like a header pair, last before the next hunk.
        "@@ -1 +1 @@\n--- tests/notes\n+++ tests/notes\n@@ -9 +9 @@\n-assert!(a);\n+a();\n",
        // Counts smaller than the lines, as in a hunk somebody cut or edited.
        "@@ -1 +1 @@\n a\n+++ tests/notes\n-assert!(a);\n",
        "@@ nonsense @@\n+++ tests/notes\n-assert!(a);\n",
    ] {
        assert_eq!(weaker(&format!("{file}{hunk}")), ["tests/a.rs"], "{hunk}");
    }
    // Counts larger than the lines, in a diff without `diff --git`: the next file is still read.
    let cut = "--- a/README.md\n+++ b/README.md\n@@ -1,9 +1,9 @@\n-old\n+new\n\
               --- a/tests/a.rs\n+++ b/tests/a.rs\n@@ -1 +1 @@\n-assert!(a);\n+a();\n";
    assert_eq!(weaker(cut), ["tests/a.rs"]);
}
