//! Keel's line rules: reliability, naming and read-cost breaks judged on the lines a diff adds.
//!
//! Only added production lines are judged, so code that already exists never blocks a change (the
//! ratchet). Test code is out of scope: `#[cfg(test)]` items in Rust and every test path
//! (`tests/`, `*.test.ts(x)`, `test_*.py`, ...). A file the caller recognises as one GraphHelm itself ships,
//! byte-equal to the shipped copy (the journey observers, stabem/zuvemo#1569), is not judged either; a changed copy
//! or any other file beside it is. A finding is excused only by a comment on its line
//! or the line above, `keel-allow: <rule id> <reason> until <YYYY-MM-DD|#issue>`, and every excuse
//! that was honoured is reported beside the findings. The rule ids are the ones `KEEL.md` lists.
//!
//! The patterns are lexical and deliberately narrow: each one names a shape that is wrong almost
//! wherever it appears, so a finding is worth reading rather than tuning out. Their hit rate on the
//! last fifty merged pull requests is recorded in the pull request that added them.

use std::cell::OnceCell;

use serde::{Deserialize, Serialize};

use crate::keel::{Finding, is_test_path};

pub const NO_PANIC: &str = "keel.rel.no_panic";
pub const NO_SWALLOW: &str = "keel.rel.no_swallow";
pub const DEADLINE: &str = "keel.rel.deadline";
pub const NAMES: &str = "keel.names";
pub const NO_BARE_FLAG: &str = "keel.names.no_bare_flag";
pub const PURPOSE: &str = "keel.purpose";
pub const COMMENTS: &str = "keel.comments";
pub const TYPED_BOUNDARY: &str = "keel.types.boundary";
pub const ATOMIC: &str = "keel.rel.atomic";
pub const INWARD_DEPS: &str = "keel.deps";

/// The one crate tree with a shared atomic writer every file in it can call, and that writer. The
/// rule applies only where the writer exists at the head, so another project is not told to call it.
const ATOMIC_WRITER_TREE: &str = "apps/cli/src/";
const ATOMIC_WRITER: &str = "apps/cli/src/commands/atomic.rs";

/// An excuse the check honoured: where it sits, what it excuses, why and until when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HonouredException {
    pub rule: String,
    pub path: String,
    pub line: u32,
    pub reason: String,
    pub until: String,
}

/// The line rules' verdict on one diff.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineReport {
    pub findings: Vec<Finding>,
    pub exceptions: Vec<HonouredException>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    Rust,
    TypeScript,
    Python,
}

impl Language {
    pub(crate) fn of(path: &str) -> Option<Self> {
        match path.rsplit('.').next()? {
            "rs" => Some(Self::Rust),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            _ => None,
        }
    }
}

/// Judges every added production line of `diff`. `head_text` returns a changed file's text at the
/// head commit: it places a line inside or outside a `#[cfg(test)]` item, reads the line above for
/// an excuse and gives the rules a few lines of context. A file it cannot return is judged on its
/// added lines alone. `today` is `YYYY-MM-DD`; an excuse dated before it has expired.
#[must_use]
pub fn check_lines(
    diff: &str,
    head_text: &dyn Fn(&str) -> Option<String>,
    today: &str,
) -> LineReport {
    check_lines_except_shipped(diff, head_text, today, &|_, _| false)
}

/// [`check_lines`], skipping each file for which `shipped(path, head_text)` says it is a file
/// GraphHelm itself writes into the project, byte-equal to the copy the binary ships. Such a file
/// cannot carry a `keel-allow` (an edit makes it stale) and is not the project's code to judge.
#[must_use]
pub fn check_lines_except_shipped(
    diff: &str,
    head_text: &dyn Fn(&str) -> Option<String>,
    today: &str,
    shipped: &dyn Fn(&str, &str) -> bool,
) -> LineReport {
    let mut report = LineReport::default();
    let has_atomic_writer = head_text(ATOMIC_WRITER).is_some();
    for file in added_lines(diff) {
        if file.path.starts_with("core/") && file.path.ends_with("/Cargo.toml") {
            judge_core_manifest(&file, today, &mut report);
            continue;
        }
        let Some(language) = Language::of(&file.path) else {
            continue;
        };
        if is_test_path(&file.path) {
            continue;
        }
        let text = head_text(&file.path);
        if text
            .as_deref()
            .is_some_and(|text| shipped(&file.path, text))
        {
            continue;
        }
        let lines: Vec<&str> = text
            .as_deref()
            .map_or_else(Vec::new, |text| text.lines().collect());
        let test_lines = if language == Language::Rust {
            cfg_test_lines(&lines)
        } else {
            Vec::new()
        };
        let purpose = file
            .is_new
            .then(|| purpose_line(language, &file.added))
            .flatten();
        // The head file as code, one row per line, built at the first line that needs it.
        let code_rows = OnceCell::new();
        for (number, raw) in &file.added {
            let index = usize::try_from(*number)
                .unwrap_or(usize::MAX)
                .saturating_sub(1);
            if test_lines.get(index).copied().unwrap_or(false) {
                continue;
            }
            let above = index
                .checked_sub(1)
                .and_then(|above| lines.get(above))
                .copied();
            let mut found = Vec::new();
            if purpose == Some(*number) && lacks_purpose(language, raw) {
                found.push((
                    PURPOSE,
                    "start the file with one comment line saying what it is for",
                ));
            }
            if commented_out(language, raw) {
                found.push((COMMENTS, "delete the commented-out code; git holds history"));
            }
            let mut code = strip(language, raw);
            let mut live = raw.as_str();
            // A line starting `//` may close a block comment opened above, with code after it.
            if code.trim().is_empty()
                && language != Language::Python
                && raw.trim_start().starts_with("//")
                && raw.contains("*/")
            {
                let rows =
                    code_rows.get_or_init(|| code_over_lines(language, &lines, Start::OfFile));
                code = rows.get(index).cloned().unwrap_or_default();
                live = &code;
            }
            if !code.trim().is_empty() {
                let context = window(&lines, index);
                found.extend(rules(language, &code, live, &context, &lines, index));
                if has_atomic_writer
                    && file.path.starts_with(ATOMIC_WRITER_TREE)
                    // A test module in its own file writes fixtures; no state survives it.
                    && !file.path.ends_with("tests.rs")
                    && has_word(&code, "fs::write(")
                {
                    found.push((
                        ATOMIC,
                        "write through commands::atomic::atomic_write, so a crash leaves the old file",
                    ));
                }
            }
            for (rule, fix) in found {
                judge(
                    &mut report,
                    &Site {
                        path: &file.path,
                        line: *number,
                        raw,
                        above,
                        today,
                    },
                    rule,
                    fix,
                );
            }
        }
    }
    report
}

/// The added line one finding sits on.
struct Site<'a> {
    path: &'a str,
    line: u32,
    raw: &'a str,
    above: Option<&'a str>,
    today: &'a str,
}

/// Records one broken rule at `site`: a finding, or the excuse written for it.
fn judge(report: &mut LineReport, site: &Site<'_>, rule: &str, fix: &str) {
    let Site {
        path,
        line,
        raw,
        above,
        today,
    } = *site;
    match excuse(raw, above, rule, today) {
        Excuse::Honoured { reason, until } => report.exceptions.push(HonouredException {
            rule: rule.into(),
            path: path.to_owned(),
            line,
            reason,
            until,
        }),
        Excuse::Expired(until) => report.findings.push(finding(
            rule,
            path,
            line,
            raw,
            &format!("the keel-allow for this line expired on {until}; {fix}"),
        )),
        Excuse::None => report.findings.push(finding(rule, path, line, raw, fix)),
    }
}

/// The name in a Cargo dependency's own table header: `[dependencies.x]`, its `dev-`, `build-`,
/// `workspace.` and `target.*.` forms.
fn table_dependency(header: &str) -> Option<&str> {
    let (_, rest) = header.strip_prefix('[')?.split_once("dependencies.")?;
    let (name, _) = rest.split_once(']')?;
    Some(name.trim_matches(['"', '\'']))
}

/// A manifest under `core/` may not name a crate under `apps/` (the CLI and the Studio). Only the
/// added line is read, so the `keel-allow` for it sits on that line.
fn judge_core_manifest(file: &AddedFile, today: &str, report: &mut LineReport) {
    for (number, raw) in &file.added {
        let entry = raw.split('#').next().unwrap_or(raw).trim();
        let compact = entry
            .replace(char::is_whitespace, "")
            .replace('\'', "\"")
            .replace('\\', "/");
        // `graphhelm-cli = ..`, `graphhelm.workspace = ..` and `dependencies.graphhelm-cli = ..`.
        let app = |part: &str| matches!(part.trim_matches('"'), "graphhelm-cli" | "graphhelm");
        let names_app = table_dependency(entry).map_or_else(
            || compact.split('=').next().unwrap_or("").split('.').any(app),
            app,
        ) || compact.match_indices("apps/").any(|(at, _)| {
            !compact[..at].ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_')
        }) || ["graphhelm-cli", "graphhelm"]
            .iter()
            .any(|name| compact.contains(&format!("package=\"{name}\"")));
        if names_app {
            judge(
                report,
                &Site {
                    path: &file.path,
                    line: *number,
                    raw,
                    above: None,
                    today,
                },
                INWARD_DEPS,
                "move what core needs into a core crate and let the app depend on it",
            );
        }
    }
}

/// The number of the added line that should say what a new Rust or Python file is for: the first
/// one that is not preamble. Blank lines, a shebang, Rust inner attributes (over one line or
/// several) and a Python coding line may come first. Looked up once per file.
fn purpose_line(language: Language, added: &[(u32, String)]) -> Option<u32> {
    let coding = |line: &str| {
        line.strip_prefix('#').is_some_and(|comment| {
            let text = comment.trim_start();
            (comment.contains("-*-") && comment.contains("coding"))
                || ["coding:", "coding=", "encoding:", "encoding=", "vim:"]
                    .iter()
                    .any(|start| text.starts_with(start))
        })
    };
    let preamble = |line: &str| {
        let line = line.trim_start_matches('\u{feff}');
        line.trim().is_empty() || line.starts_with("#!") || coding(line)
    };
    // Brackets still open in a Rust inner attribute that started on an earlier line.
    let mut open = 0_usize;
    let first = added.iter().find(|(_, line)| {
        #[cfg(test)]
        PURPOSE_STEPS.with(|steps| steps.set(steps.get() + 1));
        if language == Language::Rust && (open > 0 || line.trim_start().starts_with("#![")) {
            let code = strip(language, line);
            open = (open + code.matches('[').count()).saturating_sub(code.matches(']').count());
            return false;
        }
        !preamble(line)
    });
    first.map(|(number, _)| *number)
}

#[cfg(test)]
thread_local! {
    /// Observer: added lines `purpose_line` has looked at on this thread.
    static PURPOSE_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether `raw`, the line that should say what the file is for, does not. A Python docstring
/// counts as the comment.
fn lacks_purpose(language: Language, raw: &str) -> bool {
    let line = raw.trim_start_matches('\u{feff}').trim_start();
    match language {
        Language::Rust => !(line.starts_with("//") || line.starts_with("/*")),
        Language::Python => {
            let text = line.strip_prefix(['r', 'R', 'u', 'U']).unwrap_or(line);
            !(line.starts_with('#') || text.starts_with(['"', '\'']))
        }
        Language::TypeScript => false,
    }
}

/// Whether an added line is a plain comment whose text is a line of code. Doc comments are left
/// alone, because they carry examples.
fn commented_out(language: Language, raw: &str) -> bool {
    let line = raw.trim();
    let marker = match language {
        Language::Python => "#",
        Language::Rust | Language::TypeScript => "//",
    };
    let Some(body) = line.strip_prefix(marker) else {
        return false;
    };
    // `///` and `//!` are doc comments; `////` and `##` are plain ones.
    let body = if language == Language::Python {
        body.trim_start_matches('#')
    } else if body.starts_with("//") {
        body.trim_start_matches('/')
    } else if body.starts_with('/') || body.starts_with('!') {
        return false;
    } else {
        body
    };
    let body = body.trim();
    match language {
        Language::Python => python_code(body),
        Language::Rust | Language::TypeScript => braced_code(language, body),
    }
}

/// Whether two plain words stand side by side outside a string: `the caller` is prose, while code
/// puts a keyword or a sign between two names.
fn reads_as_prose(language: Language, body: &str) -> bool {
    const KEYWORDS: &str = " abstract as async await break class const crate declare default delete \
        dyn else enum export extends extern fn for from function if impl import in instanceof \
        interface keyof let loop match mod move mut new of pub readonly ref return satisfies \
        static struct throw trait type typeof unsafe use var void where while yield ";
    const PYTHON_KEYWORDS: &str = " False None True and is lambda not or ";
    let plain = |word: &str| {
        let spaced = format!(" {word} ");
        !word.is_empty()
            && word.chars().all(char::is_alphabetic)
            && !KEYWORDS.contains(&spaced)
            && !(language == Language::Python && PYTHON_KEYWORDS.contains(&spaced))
    };
    let code = strip(language, body);
    let words: Vec<&str> = code.split_whitespace().collect();
    words.windows(2).any(|pair| {
        let second = pair[1]
            .split(|c: char| !c.is_alphabetic())
            .next()
            .unwrap_or("");
        plain(pair[0].trim_start_matches('(')) && plain(second)
    })
}

/// A name, possibly dotted or pathed, at the start of `text`, and what follows it.
fn leading_name(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | ':')))
        .unwrap_or(text.len());
    text.split_at(end)
}

/// What follows the bracket group that opens `text`, or nothing when none opens there or it does
/// not close. Angle brackets are counted alone, so an arrow inside round brackets closes nothing.
fn after_group(text: &str) -> Option<&str> {
    let (opens, closes): (&[char], &[char]) = match text.chars().next()? {
        '(' | '[' => (&['(', '[', '{'], &[')', ']', '}']),
        '<' => (&['<'], &['>']),
        _ => return None,
    };
    let mut depth = 0_usize;
    for (at, character) in text.char_indices() {
        if opens.contains(&character) {
            depth += 1;
        } else if closes.contains(&character) {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(&text[at + 1..]);
            }
        }
    }
    None
}

/// Whether `code`, its strings emptied, is one call or macro call with its chain and nothing
/// after it: a sentence that only starts with a call is not.
fn whole_call(code: &str) -> bool {
    let (name, mut rest) = leading_name(code);
    let mut called = false;
    while !name.is_empty() {
        rest = rest.trim_start_matches(['!', '?']);
        if rest.is_empty() {
            return called;
        }
        if let Some(after) = after_group(rest) {
            called = called || rest.starts_with('(') || code[name.len()..].starts_with('!');
            rest = after;
        } else if rest.starts_with(['.', ':']) {
            rest = leading_name(rest).1;
        } else {
            break;
        }
    }
    false
}

/// A line that ends in `{` and opens a block: a `fn` or `function` header; a `struct`, `enum`,
/// `trait`, `impl`, `mod`, `class` or `interface` header naming one thing, possibly `for`, `extends`
/// or `implements` another; or a condition or loop holding a sign of code.
fn braced_header(body: &str) -> bool {
    let mut rest = body.strip_suffix('{').unwrap_or(body);
    let prefixes = [
        "export ",
        "default ",
        "pub ",
        "pub(crate) ",
        "pub(super) ",
        "abstract ",
        "unsafe ",
        "async ",
    ];
    while let Some(after) = prefixes.iter().find_map(|word| rest.strip_prefix(word)) {
        rest = after;
    }
    if rest.starts_with("fn ") || rest.starts_with("function ") {
        return rest.contains('(');
    }
    let mut words = rest.split_whitespace();
    let kind = words.next().unwrap_or("").split('<').next();
    let names: Vec<&str> = words.collect();
    let declares = kind.is_some_and(|kind| {
        [
            "struct",
            "enum",
            "trait",
            "impl",
            "mod",
            "class",
            "interface",
        ]
        .contains(&kind)
    }) && matches!(
        names.as_slice(),
        [_] | [_, "for" | "extends" | "implements", _]
    );
    declares
        || (["if ", "while ", "match ", "for ", "} else "]
            .iter()
            .any(|word| body.starts_with(word))
            && ["(", "==", "!=", "&&", "||"]
                .iter()
                .any(|sign| body.contains(sign)))
}

fn braced_code(language: Language, body: &str) -> bool {
    if body.ends_with('{') {
        return braced_header(body);
    }
    let Some(statement) = body.strip_suffix(';') else {
        return braced_unterminated(language, body);
    };
    !reads_as_prose(language, body) && braced_statement(language, statement)
}

/// Whether a Rust or TypeScript line with no `;` is a statement all the same. A sentence has no
/// terminator either, so fewer shapes are read than with one: a `return`, `await` or `throw` of
/// something plainly code, a binding or assignment with a closed value, and a call with arguments
/// on a dotted or pathed name, a macro or a `?`.
fn braced_unterminated(language: Language, body: &str) -> bool {
    let code = strip(language, body);
    let code = code.trim();
    if let Some(value) = ["return ", "await ", "throw "]
        .iter()
        .find_map(|word| code.strip_prefix(word))
    {
        return whole_call(value.strip_prefix("new ").unwrap_or(value))
            || (code.starts_with("return ")
                && (matches!(value, "true" | "false" | "null" | "undefined")
                    || (single(value)
                        && value.contains(['(', '.', '['])
                        && !value.ends_with('.'))));
    }
    let exported = ["export ", "pub "]
        .iter()
        .find_map(|word| code.strip_prefix(word))
        .unwrap_or(code);
    if let Some(binding) = ["let ", "const ", "var "]
        .iter()
        .find_map(|word| exported.strip_prefix(word))
    {
        return binding.split_once(" = ").is_some_and(|(name, value)| {
            !reads_as_prose(language, name)
                && (python_value(name, value.trim_end_matches('?'))
                    || (single(value) && !value.ends_with(['.', ',', ':'])))
        });
    }
    let (name, rest) = leading_name(code);
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        return false;
    }
    if let Some(value) = [" = ", " += ", " -= "]
        .iter()
        .find_map(|sign| rest.strip_prefix(sign))
    {
        return python_value(name, value);
    }
    // `foo(bar)`, `O(n)` and `store.close()` alone are how a comment names a thing.
    whole_call(code)
        && !code.ends_with("()")
        && (name.contains(['.', ':']) || rest.starts_with('!') || code.ends_with('?'))
}

/// Whether the text before a `;` is one statement. A leading `if (..)`, `await`, `throw` or `new`
/// is set aside and what follows is read.
fn braced_statement(language: Language, statement: &str) -> bool {
    let code = strip(language, statement);
    let mut rest = code.trim();
    loop {
        let after = rest
            .strip_prefix("if ")
            .and_then(|condition| after_group(condition.trim_start()))
            .or_else(|| {
                ["await ", "throw ", "new "]
                    .iter()
                    .find_map(|word| rest.strip_prefix(word))
            });
        let Some(after) = after else {
            break;
        };
        rest = after.trim_start();
    }
    if matches!(rest, "return" | "break" | "continue") {
        return true;
    }
    let keywords = [
        "let ", "const ", "var ", "use ", "import ", "return ", "pub ", "export ",
    ];
    if let Some(value) = keywords.iter().find_map(|word| rest.strip_prefix(word)) {
        return !value.contains(' ')
            || ["=", "(", "::", "{"]
                .iter()
                .any(|sign| value.contains(sign));
    }
    let (name, after) = leading_name(rest);
    whole_call(rest)
        || (!name.is_empty()
            && [" = ", " += ", " -= "]
                .iter()
                .any(|sign| after.starts_with(sign)))
}

fn single(text: &str) -> bool {
    !text.trim().is_empty() && !text.trim().contains(' ')
}

/// Whether what stands between `if`, `elif` or `while` and its `:` holds a sign of code. A bare
/// name cannot be told from a word of a sentence, so it is not read.
fn python_condition(condition: &str) -> bool {
    let text = condition.strip_prefix("not ").unwrap_or(condition);
    let compares = [" == ", " != ", " >= ", " <= ", " > ", " < "]
        .iter()
        .any(|sign| text.contains(sign));
    let none = text
        .strip_suffix(" is None")
        .or_else(|| text.strip_suffix(" is not None"));
    (single(text) && text.contains(['.', '_', '(', '[']) && !text.ends_with('.'))
        || whole_call(text)
        || (compares && !reads_as_prose(Language::Python, text))
        || none.is_some_and(single)
}

/// Whether the right side of an assignment to `target` is code and not the rest of a sentence.
fn python_value(target: &str, value: &str) -> bool {
    let closed =
        value.ends_with([')', ']', '}', '"', '\'']) || value.chars().all(|c| c.is_ascii_digit());
    (closed && !reads_as_prose(Language::Python, value))
        || (target.contains('.') && single(value) && !value.ends_with(['.', ',', ':']))
}

fn python_code(body: &str) -> bool {
    if let Some(rest) = body
        .strip_prefix("def ")
        .or_else(|| body.strip_prefix("class "))
    {
        // `def name(` or `class Name:`; a sentence goes on with another word.
        let after = rest.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
        return body.ends_with(':')
            && after.len() < rest.len()
            && (after == ":" || after.starts_with('('));
    }
    if let Some(rest) = body.strip_prefix("import ") {
        return rest.split(',').all(single);
    }
    if let Some(rest) = body.strip_prefix("from ") {
        return rest
            .split_once(" import ")
            .is_some_and(|(module, names)| single(module) && names.split(',').all(single));
    }
    let stripped = strip(Language::Python, body);
    let code = stripped.trim();
    if let Some(rest) = code.strip_prefix("return ") {
        return matches!(rest, "True" | "False" | "None")
            || (single(rest) && rest.contains(['(', '.', '[']) && !rest.ends_with('.'))
            || whole_call(rest);
    }
    if let Some(rest) = ["if ", "elif ", "while "]
        .iter()
        .find_map(|word| code.strip_prefix(word))
    {
        return rest.strip_suffix(':').is_some_and(python_condition);
    }
    let call = ["await ", "raise "]
        .iter()
        .find_map(|word| code.strip_prefix(word))
        .unwrap_or(code);
    if whole_call(call) {
        return true;
    }
    let (name, rest) = leading_name(code);
    !name.is_empty()
        && [" = ", " += ", " -= "]
            .iter()
            .find_map(|sign| rest.strip_prefix(sign))
            .is_some_and(|value| python_value(name, value))
}

/// Whether an `export` line holds the word `any` where a type can stand: after `: < | & , [ ( = ?`,
/// `=>`, `...` or `as`, `extends`, `satisfies`, `keyof`, `readonly`, `is`, `in`, and before
/// punctuation that can follow a type or the end of the line. A property, method, declaration or
/// `export { .. }` name is not one; a value named `any` in those places cannot be told from the type.
fn any_type(code: &str) -> bool {
    let code = without_block_comments(code);
    let exported = code.trim_start().trim_start_matches("export").trim_start();
    if exported.starts_with('{') || exported.starts_with("type {") {
        return false;
    }
    code.match_indices("any").any(|(at, _)| {
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let (before, after) = (&code[..at], &code[at + 3..]);
        if before.ends_with(word) || after.starts_with(word) {
            return false;
        }
        let (before, after) = (before.trim_end(), after.trim_start());
        let last = &before[before.trim_end_matches(word).len()..];
        let next = &after[..after.len() - after.trim_start_matches(word).len()];
        // `{ any: T }` names a property; `T extends U ? any : V` does not.
        let property = (after.starts_with(':') || after.starts_with("?:"))
            && (before.ends_with(['{', '(', ',', ';']) || last == "readonly");
        let opens = before.ends_with([':', '<', '|', '&', ',', '[', '(', '=', '?'])
            || before.ends_with("=>")
            || before.ends_with("...")
            || matches!(
                last,
                "as" | "extends" | "satisfies" | "keyof" | "readonly" | "is" | "in"
            );
        let closes = after.is_empty()
            || after.starts_with([
                ';', ',', ')', ']', '}', '>', '|', '&', '[', '=', '{', '?', ':',
            ])
            || matches!(next, "as" | "extends" | "satisfies" | "is")
            // A cast may be an operand: `value as any + 1`.
            || (last == "as"
                && (after.starts_with(['+', '-', '*', '/', '%', '^'])
                    || after.starts_with("!=")
                    // `a as any < b`; `<b>` in JSX text opens a tag instead.
                    || after
                        .strip_prefix('<')
                        .is_some_and(|rest| rest.starts_with([' ', '=', '<']))
                    || matches!(next, "instanceof" | "in")));
        opens && closes && !property
    })
}

/// `code` without its `/* .. */` comments; one left open ends the line.
pub(crate) fn without_block_comments(code: &str) -> String {
    let mut out = String::with_capacity(code.len());
    let mut rest = code;
    while let Some((head, comment)) = rest.split_once("/*") {
        out.push_str(head);
        out.push(' ');
        rest = comment.split_once("*/").map_or("", |(_, tail)| tail);
    }
    out.push_str(rest);
    out
}

fn finding(rule: &str, path: &str, line: u32, raw: &str, fix: &str) -> Finding {
    let snippet: String = raw.trim().chars().take(120).collect();
    Finding {
        rule: rule.into(),
        path: Some(path.into()),
        detail: format!("{path}:{line}: `{snippet}`; fix: {fix}"),
        blocking: true,
    }
}

struct AddedFile {
    path: String,
    is_new: bool,
    /// (line number at the head, text without the leading `+`).
    added: Vec<(u32, String)>,
}

/// The added lines of a unified diff with their line numbers on the new side.
fn added_lines(diff: &str) -> Vec<AddedFile> {
    let mut files: Vec<AddedFile> = Vec::new();
    let mut next: u32 = 0;
    let mut in_hunk = false;
    let mut pending_new = false;
    for raw in diff.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("diff --git ") {
            in_hunk = false;
            pending_new = false;
            continue;
        }
        if !in_hunk && (line.starts_with("new file mode") || line == "--- /dev/null") {
            pending_new = true;
            continue;
        }
        if let Some(path) = line.strip_prefix("+++ ") {
            in_hunk = false;
            let path = path.split('\t').next().unwrap_or(path);
            if path == "/dev/null" {
                continue;
            }
            files.push(AddedFile {
                path: path.strip_prefix("b/").unwrap_or(path).to_owned(),
                is_new: pending_new,
                added: Vec::new(),
            });
            continue;
        }
        if let Some(header) = line.strip_prefix("@@ ") {
            // `@@ -a,b +c,d @@`: the new side starts at line c.
            next = header
                .split_whitespace()
                .find_map(|part| part.strip_prefix('+'))
                .and_then(|range| range.split(',').next())
                .and_then(|start| start.parse().ok())
                .unwrap_or(0);
            in_hunk = true;
            continue;
        }
        if !in_hunk {
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if let Some(added) = line.strip_prefix('+') {
            file.added.push((next, added.to_owned()));
            next = next.saturating_add(1);
        } else if line.starts_with(' ') || line.is_empty() {
            next = next.saturating_add(1);
        }
    }
    files
}

/// Which lines of a Rust file sit inside a `#[cfg(test)]` item, found by brace matching.
fn cfg_test_lines(lines: &[&str]) -> Vec<bool> {
    let mut inside = vec![false; lines.len()];
    let mut index = 0;
    while index < lines.len() {
        let attribute = lines[index].trim_start();
        if !attribute.starts_with("#[cfg(test)]") && !attribute.starts_with("#[cfg(all(test") {
            index += 1;
            continue;
        }
        let mut depth: i64 = 0;
        let mut opened = false;
        let mut end = index;
        while end < lines.len() {
            inside[end] = true;
            let code = strip(Language::Rust, lines[end]);
            for character in code.chars() {
                match character {
                    '{' => {
                        depth += 1;
                        opened = true;
                    }
                    '}' => depth -= 1,
                    _ => {}
                }
            }
            if (opened && depth <= 0) || (!opened && end > index && code.trim_end().ends_with(';'))
            {
                break;
            }
            end += 1;
        }
        index = end + 1;
    }
    inside
}

/// The line with its string literals emptied and its trailing comment removed, so a pattern
/// inside a string or a comment is not a finding.
pub(crate) fn strip(language: Language, line: &str) -> String {
    let comment = match language {
        Language::Python => "#",
        Language::Rust | Language::TypeScript => "//",
    };
    let mut out = String::with_capacity(line.len());
    let mut chars = line.char_indices().peekable();
    while let Some((at, character)) = chars.next() {
        if line[at..].starts_with(comment) {
            break;
        }
        let quote = match character {
            '"' => Some('"'),
            '`' if language == Language::TypeScript => Some('`'),
            '\'' if language != Language::Rust => Some('\''),
            // A Rust char literal is exactly one (possibly escaped) character; `'a` is a lifetime.
            '\'' => {
                let rest = &line[at + 1..];
                let closes = rest.starts_with('\\') && rest.chars().nth(2) == Some('\'')
                    || rest.chars().nth(1) == Some('\'');
                closes.then_some('\'')
            }
            _ => None,
        };
        let Some(quote) = quote else {
            out.push(character);
            continue;
        };
        out.push(quote);
        let mut escaped = false;
        for (_, inner) in chars.by_ref() {
            if escaped {
                escaped = false;
            } else if inner == '\\' {
                escaped = true;
            } else if inner == quote {
                break;
            }
        }
        out.push(quote);
    }
    out
}

/// A few head lines around `index`, joined: enough for a call written over several lines.
fn window(lines: &[&str], index: usize) -> String {
    let start = index.saturating_sub(4);
    let end = (index + 4).min(lines.len());
    lines
        .get(start..end)
        .map_or_else(String::new, |slice| slice.join("\n"))
}

/// Most lines a call is followed across before it is judged unclosed.
const CALL_SPAN_LINES: usize = 40;

/// The text of the call that opens with `opener` on line `index`, up to its balanced closing
/// paren, so options written over many lines are all read. A call left open is read to
/// `CALL_SPAN_LINES` lines. Parens inside string literals are not special-cased: the span is
/// only a bound on what is read, and a miscount ends it at the span, never earlier than the text.
fn call_text(lines: &[&str], index: usize, opener: &str) -> String {
    let mut text = String::new();
    let mut depth = 0usize;
    let mut started = false;
    let end = (index + CALL_SPAN_LINES).min(lines.len());
    for (offset, line) in lines.get(index..end).unwrap_or_default().iter().enumerate() {
        let from = if offset == 0 {
            line.find(opener).unwrap_or(0) + opener.len() - 1
        } else {
            0
        };
        let rest = &line[from..];
        for (at, ch) in rest.char_indices() {
            match ch {
                '(' => {
                    depth += 1;
                    started = true;
                }
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            if started && depth == 0 {
                text.push_str(&rest[..at + 1]);
                return text;
            }
        }
        text.push_str(rest);
        text.push('\n');
    }
    text
}

/// The rules an added production line breaks, each with the fix it should name.
fn rules(
    language: Language,
    code: &str,
    raw: &str,
    context: &str,
    lines: &[&str],
    index: usize,
) -> Vec<(&'static str, &'static str)> {
    let mut found = Vec::new();
    let trimmed = code.trim();
    match language {
        Language::Rust => {
            if code.contains(".unwrap()")
                || code.contains(".expect(")
                || ["panic!(", "todo!(", "unimplemented!("]
                    .iter()
                    .any(|word| has_word(code, word))
            {
                found.push((
                    NO_PANIC,
                    "return a Result with a code and a reason instead of panicking",
                ));
            }
            if trimmed.starts_with("let _ =")
                || trimmed.starts_with("let _=")
                || trimmed.ends_with(".ok();")
            {
                found.push((NO_SWALLOW, "handle the error or return it with its reason"));
            }
            if [
                ".output()",
                ".wait()",
                ".wait_with_output()",
                "reqwest::get(",
                "reqwest::blocking::get(",
                "ureq::get(",
                "ureq::post(",
            ]
            .iter()
            .any(|call| code.contains(call))
            {
                found.push((
                    DEADLINE,
                    "run the external call with a deadline (a bounded runner or a client timeout)",
                ));
            }
        }
        Language::TypeScript => {
            if trimmed.starts_with("export ") && any_type(code) {
                found.push((
                    TYPED_BOUNDARY,
                    "name the type, or take unknown and narrow it, instead of exporting any",
                ));
            }
            let thrown = raw.trim().strip_prefix("throw ").map(str::trim_start);
            if thrown.is_some_and(|value| {
                value.starts_with(['"', '\'', '`', '{'])
                    || value.starts_with(|c: char| c.is_ascii_digit())
                    || value.starts_with("null")
                    || value.starts_with("undefined")
            }) {
                found.push((
                    NO_PANIC,
                    "throw an Error with a message, or return a result the caller must read",
                ));
            }
            if empty_catch(code)
                || (has_word(raw, "return") && catch_only_returns_nothing(lines, index, raw))
            {
                found.push((NO_SWALLOW, "handle the error or rethrow it with its reason"));
            }
            if has_word(code, "fetch(") && !call_text(lines, index, "fetch(").contains("signal") {
                found.push((DEADLINE, "pass an AbortSignal with a timeout to fetch"));
            }
        }
        Language::Python => {
            if (trimmed == "raise" && !inside_except(lines, index, raw))
                || trimmed == "assert"
                || trimmed.starts_with("assert ")
            {
                found.push((
                    NO_PANIC,
                    "raise a named error with its reason; assert is stripped under -O",
                ));
            }
            let previous_except = index
                .checked_sub(1)
                .and_then(|above| lines.get(above))
                .is_some_and(|line| line.trim_start().starts_with("except"));
            if (trimmed.starts_with("except") && trimmed.ends_with(": pass"))
                || (trimmed == "pass" && previous_except)
            {
                found.push((
                    NO_SWALLOW,
                    "handle the exception or let it travel with its reason",
                ));
            }
            if [
                "subprocess.run(",
                "subprocess.call(",
                "subprocess.check_call(",
                "subprocess.check_output(",
                ".communicate(",
                ".wait()",
                "urlopen(",
                "requests.get(",
                "requests.post(",
                "requests.put(",
                "requests.delete(",
                "requests.request(",
            ]
            .iter()
            .any(|call| code.contains(call))
                && !context.contains("timeout")
            {
                found.push((DEADLINE, "pass timeout= to the call"));
            }
        }
    }
    if let Some(name) = declared_name(language, code)
        && banned_name(&name)
    {
        found.push((
            NAMES,
            "name the thing after what it does, not Manager, Util, Helper, Service, Common or Misc",
        ));
    }
    if bare_flag(language, code) {
        found.push((
            NO_BARE_FLAG,
            "pass an enum, a named argument, or call one of two named functions",
        ));
    }
    found
}

/// `word` at a position not preceded by an identifier character.
fn has_word(code: &str, word: &str) -> bool {
    code.match_indices(word).any(|(at, _)| {
        code[..at]
            .chars()
            .next_back()
            .is_none_or(|before| !(before.is_alphanumeric() || before == '_' || before == '.'))
            || word.starts_with('.')
    })
}

fn empty_catch(code: &str) -> bool {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains("catch{}")
        || compact.contains(".catch(()=>{})")
        || compact.contains(".catch(()=>undefined)")
    {
        return true;
    }
    // `catch (error) {}`
    compact.match_indices("catch(").any(|(at, _)| {
        compact[at..]
            .find(')')
            .is_some_and(|close| compact[at + close + 1..].starts_with("{}"))
    })
}

/// Most lines read on each side of a `return` for the `catch` block around it.
const CATCH_REACH_LINES: usize = 8;

/// Rust or TypeScript lines joined by `\n` as the code on them: strings emptied, comments removed
/// and every line break kept, so a row can still be counted. Only a block comment crosses a line.
/// Where the lines given to `code_over_lines` begin.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    /// The first line of the file, so what is open on a row was opened in these lines.
    OfFile,
    /// A window cut from a file, which may begin inside a comment or a string.
    MidFile,
}

fn code_over_lines(language: Language, lines: &[&str], start: Start) -> Vec<String> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut in_block = false;
    // The open quote and, for a Rust raw string, how many `#` close it.
    let mut quote: Option<(char, Option<usize>)> = None;
    for mut line in lines.iter().copied() {
        let mut out = String::new();
        // In a cut window, a `*` first belongs to a comment that opened above it.
        if start == Start::MidFile && !in_block && line.trim_start().starts_with('*') {
            line = line.split_once("*/").map_or("", |(_, tail)| tail);
        }
        // Only a Rust string and a template literal run on to the next line.
        let runs_on = matches!(
            (language, quote),
            (Language::Rust, Some(('"', _))) | (Language::TypeScript, Some(('`', _)))
        );
        if start == Start::MidFile || !runs_on {
            quote = None;
        }
        let mut characters = line.chars().peekable();
        while let Some(character) = characters.next() {
            if in_block {
                if character == '*' && characters.next_if_eq(&'/').is_some() {
                    in_block = false;
                    out.push(' ');
                }
            } else if let Some((open, raw)) = quote {
                if raw.is_none() && character == '\\' {
                    characters.next();
                } else if character == open
                    && characters.clone().take_while(|next| *next == '#').count()
                        >= raw.unwrap_or(0)
                {
                    quote = None;
                    out.push(character);
                }
            } else if character == '/' && characters.peek() == Some(&'/') {
                break;
            } else if character == '/' && characters.next_if_eq(&'*').is_some() {
                in_block = true;
            } else {
                let opens = match character {
                    '"' | '`' => true,
                    // In Rust only a character literal closes its quote; `'a` is a lifetime.
                    '\'' if language == Language::Rust => {
                        let mut ahead = characters.clone();
                        match ahead.next() {
                            Some('\\') => ahead.nth(1) == Some('\''),
                            _ => ahead.next() == Some('\''),
                        }
                    }
                    '\'' => true,
                    _ => false,
                };
                if opens {
                    let prefix = out.trim_end_matches('#');
                    let raw =
                        (language == Language::Rust && character == '"' && prefix.ends_with('r'))
                            .then(|| out.len() - prefix.len());
                    quote = Some((character, raw));
                }
                out.push(character);
            }
        }
        rows.push(out);
    }
    rows
}

/// Whether the `return` on line `index` is all that a `catch` block does, and it returns nothing:
/// bare, `null` or `undefined`. The block may span lines and hold comments; a block holding any
/// other statement is not read. `raw` stands alone when the head text is unknown.
fn catch_only_returns_nothing(lines: &[&str], index: usize, raw: &str) -> bool {
    let alone = [raw];
    let (lines, index) = if lines.is_empty() {
        (&alone[..], 0)
    } else {
        (lines, index)
    };
    let start = index.saturating_sub(CATCH_REACH_LINES);
    let end = lines.len().min(index + CATCH_REACH_LINES);
    let window = lines.get(start..end).unwrap_or_default();
    let text = code_over_lines(Language::TypeScript, window, Start::MidFile).join("\n");
    let row = index.saturating_sub(start);
    text.match_indices("catch").any(|(at, word)| {
        // The statement follows the `}` of its `try`: `.catch(..)` on a promise, a method
        // named `catch` and a longer name do not. Nothing before it is a cut window.
        let before = text[..at].trim_end();
        if !before.is_empty() && !before.ends_with('}') {
            return false;
        }
        let mut rest = text[at + word.len()..].trim_start();
        if rest.starts_with('(') {
            rest = after_group(rest).unwrap_or("").trim_start();
        }
        let Some((body, _)) = rest.strip_prefix('{').and_then(|body| body.split_once('}')) else {
            return false;
        };
        let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        let nothing = [
            "return",
            "return;",
            "returnnull",
            "returnnull;",
            "returnundefined",
            "returnundefined;",
        ];
        nothing.contains(&compact.as_str())
            && body.find("return").is_some_and(|offset| {
                let returns_at = text.len() - rest.len() + 1 + offset;
                text[..returns_at].matches('\n').count() == row
            })
    })
}

/// Whether a bare `raise` at `index` sits inside an `except` block, read from the head text.
fn inside_except(lines: &[&str], index: usize, raw: &str) -> bool {
    let indent = raw.len() - raw.trim_start().len();
    lines
        .get(..index)
        .unwrap_or(&[])
        .iter()
        .rev()
        .find_map(|line| {
            let depth = line.len() - line.trim_start().len();
            (!line.trim().is_empty() && depth < indent)
                .then(|| line.trim_start().starts_with("except"))
        })
        == Some(true)
}

fn declared_name(language: Language, code: &str) -> Option<String> {
    let mut rest = code.trim_start();
    let prefixes: &[&str] = match language {
        Language::Rust => &[
            "pub(crate) ",
            "pub(super) ",
            "pub ",
            "async ",
            "const ",
            "unsafe ",
        ],
        Language::TypeScript => &["export ", "default ", "declare ", "abstract ", "async "],
        Language::Python => &["async "],
    };
    loop {
        let before = rest;
        for prefix in prefixes {
            rest = rest.strip_prefix(prefix).unwrap_or(rest);
        }
        if rest == before {
            break;
        }
    }
    let keywords: &[&str] = match language {
        Language::Rust => &[
            "fn ", "struct ", "enum ", "trait ", "type ", "mod ", "union ",
        ],
        Language::TypeScript => &[
            "function* ",
            "function ",
            "class ",
            "interface ",
            "type ",
            "enum ",
        ],
        Language::Python => &["def ", "class "],
    };
    let after = keywords
        .iter()
        .find_map(|keyword| rest.strip_prefix(keyword))?;
    let name: String = after
        .trim_start()
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// A name containing one of the vague words as a whole word: `StringUtils`, `run_helper`.
fn banned_name(name: &str) -> bool {
    const BANNED: [&str; 7] = [
        "manager", "util", "utils", "helper", "service", "common", "misc",
    ];
    let mut words: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut previous_lower = false;
    for character in name.chars() {
        if character == '_' || character == '$' {
            words.push(std::mem::take(&mut current));
            previous_lower = false;
            continue;
        }
        if character.is_uppercase() && previous_lower {
            words.push(std::mem::take(&mut current));
        }
        previous_lower = character.is_lowercase() || character.is_ascii_digit();
        current.push(character.to_ascii_lowercase());
    }
    words.push(current);
    words.iter().any(|word| BANNED.contains(&word.as_str()))
}

/// A call that passes a bare `true`, `false` (or Python's `None`) as a positional argument.
fn bare_flag(language: Language, code: &str) -> bool {
    let flags: &[&str] = match language {
        Language::Python => &["True", "False", "None"],
        Language::Rust | Language::TypeScript => &["true", "false"],
    };
    let bytes = code.as_bytes();
    for flag in flags {
        for (at, _) in code.match_indices(flag) {
            let before = code[..at].trim_end();
            let after = code[at + flag.len()..].trim_start();
            if !(before.ends_with('(') || before.ends_with(','))
                || !(after.starts_with(',') || after.starts_with(')'))
            {
                continue;
            }
            // The open parenthesis of this argument list, and the callee written before it.
            let mut depth = 0_i32;
            let mut open = None;
            for (position, byte) in bytes[..at].iter().enumerate().rev() {
                match byte {
                    b')' | b']' | b'}' => depth += 1,
                    b'(' | b'[' | b'{' if depth > 0 => depth -= 1,
                    b'(' => {
                        open = Some(position);
                        break;
                    }
                    b'[' | b'{' => break,
                    _ => {}
                }
            }
            let Some(open) = open else {
                continue;
            };
            let callee: String = code[..open]
                .trim_end()
                .chars()
                .rev()
                .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '!'))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            if !exempt_callee(language, &callee) {
                return true;
            }
        }
    }
    false
}

/// Calls where a bare boolean is the value itself, not a mode switch: constructors, assertions,
/// state setters, standard containers and the combinators whose argument is a default value
/// (`unwrap_or(false)` supplies a value; it switches no mode).
fn exempt_callee(language: Language, callee: &str) -> bool {
    let last = callee.rsplit(['.', ':']).next().unwrap_or(callee);
    if callee.is_empty() || last.is_empty() || callee.ends_with('!') {
        return true;
    }
    if language == Language::Rust && last.starts_with(|c: char| c.is_uppercase()) {
        return true;
    }
    const EXEMPT: [&str; 26] = [
        "unwrap_or",
        "map_or",
        "then_some",
        "or_insert",
        "Some",
        "Ok",
        "Err",
        "Boolean",
        "bool",
        "useState",
        "useRef",
        "isinstance",
        "print",
        "expect",
        "toBe",
        "toEqual",
        "get",
        "pop",
        "setdefault",
        "getattr",
        "dict",
        "new",
        "from",
        "push",
        "insert",
        "store",
    ];
    EXEMPT.contains(&last)
        || (last.starts_with("set") && last[3..].starts_with(|c: char| c.is_uppercase()))
}

enum Excuse {
    Honoured { reason: String, until: String },
    Expired(String),
    None,
}

/// `keel-allow: <rule> <reason> until <YYYY-MM-DD|#issue>` on the line or the line above.
fn excuse(raw: &str, above: Option<&str>, rule: &str, today: &str) -> Excuse {
    for line in [Some(raw), above].into_iter().flatten() {
        let Some((_, allow)) = line.split_once("keel-allow:") else {
            continue;
        };
        let mut words = allow.trim().splitn(2, char::is_whitespace);
        if words.next() != Some(rule) {
            continue;
        }
        let rest = words.next().unwrap_or("");
        let Some((reason, until)) = rest.rsplit_once(" until ") else {
            continue;
        };
        let reason = reason.trim();
        let until = until
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches(['*', '/'])
            .to_owned();
        let issue = until
            .strip_prefix('#')
            .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()));
        let date = until.len() == 10
            && until.chars().enumerate().all(|(at, c)| {
                if at == 4 || at == 7 {
                    c == '-'
                } else {
                    c.is_ascii_digit()
                }
            });
        if reason.is_empty() || !(issue || date) {
            continue;
        }
        if date && until.as_str() < today {
            return Excuse::Expired(until);
        }
        return Excuse::Honoured {
            reason: reason.to_owned(),
            until,
        };
    }
    Excuse::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_blank_opening_is_scanned_once_not_once_per_line() {
        let mut diff = String::from(
            "diff --git a/src/a.rs b/src/a.rs\nnew file mode 100644\n--- /dev/null\n\
             +++ b/src/a.rs\n@@ -0,0 +1,2001 @@\n",
        );
        diff.push_str(&"+\n".repeat(2000));
        diff.push_str("+fn a() {}\n");
        PURPOSE_STEPS.with(|steps| steps.set(0));
        let report = check_lines(&diff, &|_| None, "2026-01-01");
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].rule, PURPOSE);
        assert_eq!(PURPOSE_STEPS.with(std::cell::Cell::get), 2001);
    }
}
