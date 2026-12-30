//! Reads the dependency manifests at the merge base and at the head for `keel.deps.fewer`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use graphhelm_policy::keel::Finding;
use graphhelm_policy::keel_deps::{Ecosystem, check_new_dependencies, unread_manifest};
use serde_json::Value as Json;
use toml::{Table, Value as Toml};

/// The whole rule's time, well under the 60 s the Stop gate gives the whole check: a git call that
/// runs out of it still spends up to 20 s being cleaned up.
pub(super) const TIME_LIMIT: Duration = Duration::from_secs(20);

/// A longer manifest is not parsed: it counts as one that cannot be read.
const MAX_MANIFEST_BYTES: usize = 1 << 20;

/// What one manifest says: the packages it depends on and the packages it is.
#[derive(Debug, Default, PartialEq, Eq)]
struct Declared {
    dependencies: Vec<String>,
    own: Vec<String>,
}

/// Path to blob id.
type Manifests = BTreeMap<String, String>;

/// Blob id to its bytes. An id git has no blob for is absent.
type Blobs = BTreeMap<String, Vec<u8>>;

/// The rule's whole verdict on `base..head`. `texts` are the card and the body. No file is read
/// when no manifest changed. Git is started a fixed number of times, whatever the repository holds.
pub(super) fn findings(repo: &Path, base: &str, head: &str, texts: &[String]) -> Vec<Finding> {
    findings_by(repo, base, head, texts, Instant::now() + TIME_LIMIT)
}

/// The text a card is searched in: the strings of a JSON card, so that an escape such as `\n` does
/// not join the word after it. Any other card is searched as it is written.
pub(super) fn card_text(card: String) -> String {
    fn collect(value: &Json, strings: &mut Vec<String>) {
        match value {
            Json::String(text) => strings.push(text.clone()),
            Json::Array(items) => items.iter().for_each(|item| collect(item, strings)),
            Json::Object(fields) => {
                for (key, item) in fields {
                    strings.push(key.clone());
                    collect(item, strings);
                }
            }
            Json::Null | Json::Bool(_) | Json::Number(_) => {}
        }
    }
    let Ok(value) = serde_json::from_str::<Json>(card.trim_start_matches('\u{feff}')) else {
        return card;
    };
    let mut strings = Vec::new();
    collect(&value, &mut strings);
    strings.join("\n")
}

fn findings_by(
    repo: &Path,
    base: &str,
    head: &str,
    texts: &[String],
    deadline: Instant,
) -> Vec<Finding> {
    let whole = || -> Result<Vec<Finding>, String> {
        let before = manifests(repo, base, deadline)?;
        let after = manifests(repo, head, deadline)?;
        let changed: Manifests = after
            .into_iter()
            .filter(|(path, blob)| before.get(path) != Some(blob))
            .collect();
        if changed.is_empty() {
            return Ok(Vec::new());
        }
        let ids = before.values().chain(changed.values()).cloned().collect();
        let blobs = blobs(repo, &ids, deadline)?;
        judge(&before, &changed, &blobs, texts, deadline)
    };
    whole().unwrap_or_else(|reason| vec![unread_manifest(None, &reason)])
}

/// Parses every base manifest and every changed one, and asks the policy about the new names.
fn judge(
    before: &Manifests,
    changed: &Manifests,
    blobs: &Blobs,
    texts: &[String],
    deadline: Instant,
) -> Result<Vec<Finding>, String> {
    let mut had = Vec::new();
    let mut findings = Vec::new();
    for (path, blob) in before {
        time_left(deadline)?;
        let Some(ecosystem) = Ecosystem::of_manifest(path) else {
            continue;
        };
        match text(blobs, blob) {
            // A base manifest that does not parse declares nothing.
            Ok(text) => {
                let declared = read(ecosystem, text).unwrap_or_default();
                let names = declared.dependencies.into_iter().chain(declared.own);
                had.extend(names.map(|name| (ecosystem, name)));
            }
            Err(Unread::NotText) => {}
            Err(Unread::NotGiven) => {
                findings.push(unread_manifest(Some(path), &Unread::NotGiven.reason()));
            }
        }
    }
    let mut added = Vec::new();
    for (path, blob) in changed {
        time_left(deadline)?;
        let Some(ecosystem) = Ecosystem::of_manifest(path) else {
            continue;
        };
        match text(blobs, blob)
            .map_err(|unread| unread.reason())
            .and_then(|text| read(ecosystem, text))
        {
            Ok(declared) => {
                had.extend(declared.own.into_iter().map(|name| (ecosystem, name)));
                added.push((path.clone(), declared.dependencies));
            }
            Err(reason) => findings.push(unread_manifest(Some(path), &reason)),
        }
    }
    findings.extend(check_new_dependencies(&had, &added, texts));
    Ok(findings)
}

/// Why there is no manifest text to parse.
#[derive(Clone, Copy)]
enum Unread {
    NotGiven,
    NotText,
}

impl Unread {
    fn reason(self) -> String {
        match self {
            Self::NotGiven => "git did not give the file".to_owned(),
            Self::NotText => "it is not UTF-8".to_owned(),
        }
    }
}

fn text<'a>(blobs: &'a Blobs, id: &str) -> Result<&'a str, Unread> {
    let bytes = blobs.get(id).ok_or(Unread::NotGiven)?;
    std::str::from_utf8(bytes).map_err(|_| Unread::NotText)
}

/// What is left until `deadline`, or why the rule stops.
fn time_left(deadline: Instant) -> Result<Duration, String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(format!(
            "the rule ran out of its {} s",
            TIME_LIMIT.as_secs()
        ));
    }
    Ok(left)
}

/// Every manifest in the tree of `rev`.
fn manifests(repo: &Path, rev: &str, deadline: Instant) -> Result<Manifests, String> {
    let mut command = git(repo, &["ls-tree", "-r", "-z", "--full-tree", rev]);
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let listing = run(command, "ls-tree", deadline)?;
    Ok(listing
        .split('\0')
        .filter_map(|entry| {
            let (meta, path) = entry.split_once('\t')?;
            Ecosystem::of_manifest(path)?;
            let blob = meta.split(' ').nth(2)?;
            Some((path.to_owned(), blob.to_owned()))
        })
        .collect())
}

/// The bytes of each of `ids`, from one `git cat-file --batch`.
fn blobs(repo: &Path, ids: &BTreeSet<String>, deadline: Instant) -> Result<Blobs, String> {
    let asked: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let bytes = batch(repo, asked, deadline)?;
    split_batch(&bytes, ids).ok_or_else(|| "git cat-file answered something else".to_owned())
}

/// What one `git cat-file --batch` answers to `asked`, one object name a line. Its output comes
/// through a pipe of this function's own: `run_for_answer` gives text decoded lossily, which loses
/// the byte counts.
pub(super) fn batch(repo: &Path, asked: String, deadline: Instant) -> Result<Vec<u8>, String> {
    let pipe = || std::io::pipe().map_err(|error| format!("no pipe to git: {error}"));
    let (request_end, mut request) = pipe()?;
    let (mut answer, answer_end) = pipe()?;
    // A request git stops reading shows up as an answer that is too short.
    std::thread::spawn(move || request.write_all(asked.as_bytes()));
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        sender.send(answer.read_to_end(&mut bytes).map(|_| bytes))
    });
    let mut command = git(repo, &["cat-file", "--batch"]);
    command.stdin(request_end).stdout(answer_end);
    // `run_for_answer` drops the command, and with it this process's ends, before it returns.
    run(command, "cat-file", deadline)?;
    receiver
        .recv_timeout(time_left(deadline)?)
        .map_err(|_| "git cat-file timed out".to_owned())?
        .map_err(|error| format!("git cat-file not read: {error}"))
}

/// Takes apart `<id> <type> <size>\n<bytes>\n`, or `<id> missing\n`, for each of `ids` in turn.
/// The size says where the bytes end, so no line inside a file is read as a header.
fn split_batch(mut rest: &[u8], ids: &BTreeSet<String>) -> Option<Blobs> {
    let mut blobs = Blobs::new();
    for id in ids {
        let end = rest.iter().position(|byte| *byte == b'\n')?;
        let mut words = std::str::from_utf8(&rest[..end]).ok()?.split(' ');
        rest = &rest[end + 1..];
        if words.next() != Some(id.as_str()) {
            return None;
        }
        let kind = words.next();
        let Some(size) = words.next() else {
            continue;
        };
        let size: usize = size.parse().ok()?;
        let bytes = rest.get(..size)?;
        rest = rest.get(size..)?.strip_prefix(b"\n")?;
        if kind == Some("blob") {
            blobs.insert(id.clone(), bytes.to_vec());
        }
    }
    Some(blobs)
}

fn git(repo: &Path, args: &[&str]) -> Command {
    let mut command = graphhelm_process::command("git");
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .stderr(Stdio::piped());
    command
}

/// Runs one git command in what is left of the rule's time and gives its piped output.
fn run(command: Command, name: &str, deadline: Instant) -> Result<String, String> {
    match graphhelm_process_tree::run_for_answer(command, time_left(deadline)?) {
        Ok(Some((true, text, _))) => Ok(text),
        Ok(Some((false, _, _))) => Err(format!("git {name} failed")),
        Ok(None) => Err(format!("git {name} timed out")),
        Err(error) => Err(error),
    }
}

/// Parses a whole manifest. A listed key that holds another type declares nothing.
fn read(ecosystem: Ecosystem, text: &str) -> Result<Declared, String> {
    if text.len() > MAX_MANIFEST_BYTES {
        return Err("longer than 1 MiB".to_owned());
    }
    let text = text.trim_start_matches('\u{feff}');
    let toml = || toml::from_str::<Table>(text).map_err(|error| error.message().to_owned());
    Ok(match ecosystem {
        Ecosystem::Cargo => cargo(&toml()?),
        Ecosystem::Python => python(&toml()?),
        Ecosystem::Npm => npm(&serde_json::from_str(text).map_err(|error| error.to_string())?),
    })
}

fn table<'a>(parent: &'a Table, key: &str) -> Option<&'a Table> {
    parent.get(key).and_then(Toml::as_table)
}

fn name_of(package: Option<&Table>) -> Option<String> {
    Some(package?.get("name")?.as_str()?.to_owned())
}

fn cargo(manifest: &Table) -> Declared {
    let mut roots = vec![manifest];
    if let Some(targets) = table(manifest, "target") {
        roots.extend(targets.values().filter_map(Toml::as_table));
    }
    let mut tables: Vec<&Table> = roots
        .iter()
        .flat_map(|root| {
            [
                "dependencies",
                "dev-dependencies",
                "build-dependencies",
                "dev_dependencies",
                "build_dependencies",
            ]
            .into_iter()
            .filter_map(|key| table(root, key))
        })
        .collect();
    tables.extend(table(manifest, "workspace").and_then(|it| table(it, "dependencies")));
    let dependencies = tables
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| {
            let spec = value.as_table();
            // `workspace = true` points at the workspace table, which is read where it is written.
            if spec
                .and_then(|it| it.get("workspace"))
                .and_then(Toml::as_bool)
                == Some(true)
            {
                return None;
            }
            let renamed = spec.and_then(|it| it.get("package")).and_then(Toml::as_str);
            Some(renamed.unwrap_or(key).to_owned())
        })
        .collect();
    Declared {
        dependencies,
        own: name_of(table(manifest, "package")).into_iter().collect(),
    }
}

fn npm(manifest: &Json) -> Declared {
    let dependencies = [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .filter_map(|key| manifest.get(key)?.as_object())
    .flatten()
    .map(|(key, value)| {
        let alias = value.as_str().and_then(|it| it.strip_prefix("npm:"));
        alias
            .map_or(key.as_str(), |target| match target.rfind('@') {
                Some(at) if at > 0 => &target[..at],
                _ => target,
            })
            .to_owned()
    })
    .collect();
    let own = manifest.get("name").and_then(Json::as_str);
    Declared {
        dependencies,
        own: own.map(str::to_owned).into_iter().collect(),
    }
}

fn python(manifest: &Table) -> Declared {
    let project = table(manifest, "project");
    let poetry = table(manifest, "tool").and_then(|it| table(it, "poetry"));
    let mut lists: Vec<&Toml> = Vec::new();
    lists.extend(project.and_then(|it| it.get("dependencies")));
    lists.extend(
        project
            .and_then(|it| table(it, "optional-dependencies"))
            .into_iter()
            .flat_map(Table::values),
    );
    lists.extend(
        table(manifest, "dependency-groups")
            .into_iter()
            .flat_map(Table::values),
    );
    lists.extend(table(manifest, "build-system").and_then(|it| it.get("requires")));
    // A requirement starts with its name; a table entry (`include-group`) is not a string.
    let mut dependencies: Vec<String> = lists
        .iter()
        .filter_map(|list| list.as_array())
        .flatten()
        .filter_map(Toml::as_str)
        .map(|requirement| {
            requirement
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect();
    let mut tables: Vec<&Table> = Vec::new();
    if let Some(poetry) = poetry {
        tables.extend(table(poetry, "dependencies"));
        tables.extend(table(poetry, "dev-dependencies"));
        tables.extend(
            table(poetry, "group")
                .into_iter()
                .flat_map(Table::values)
                .filter_map(|group| table(group.as_table()?, "dependencies")),
        );
    }
    dependencies.extend(
        tables
            .into_iter()
            .flat_map(Table::keys)
            .filter(|key| key.as_str() != "python")
            .cloned(),
    );
    Declared {
        dependencies,
        own: name_of(project)
            .into_iter()
            .chain(name_of(poetry))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(ecosystem: Ecosystem, text: &str) -> Vec<String> {
        let mut names = read(ecosystem, text).expect("parses").dependencies;
        names.sort();
        names
    }

    fn own(ecosystem: Ecosystem, text: &str) -> Vec<String> {
        read(ecosystem, text).expect("parses").own
    }

    #[test]
    fn a_rule_with_no_time_left_is_a_blocking_finding() {
        let found = findings_by(Path::new("."), "HEAD", "HEAD", &[], Instant::now());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].blocking);
        assert!(found[0].detail.contains("ran out of its"), "{found:?}");
    }

    #[test]
    fn parsing_stops_when_the_time_is_over() {
        let one = Manifests::from([("package.json".to_owned(), "1".to_owned())]);
        let (none, blobs) = (Manifests::new(), Blobs::new());
        for (before, changed) in [(&one, &none), (&none, &one)] {
            assert!(judge(before, changed, &blobs, &[], Instant::now()).is_err());
        }
    }

    #[test]
    fn a_blob_git_does_not_have_is_absent_and_a_cut_answer_is_refused() {
        let ids = BTreeSet::from(["a".to_owned(), "b".to_owned()]);
        let blobs = split_batch(b"a missing\nb blob 3\nx\ny\n", &ids).expect("whole");
        assert_eq!(blobs, Blobs::from([("b".to_owned(), b"x\ny".to_vec())]));
        assert_eq!(split_batch(b"a missing\nb blob 3\nx\n", &ids), None);
        assert_eq!(split_batch(b"a missing\n", &ids), None);
        assert_eq!(split_batch(b"b blob 0\n\na missing\n", &ids), None);
    }

    #[test]
    fn a_base_manifest_that_is_not_utf8_declares_nothing_and_an_absent_one_is_a_finding() {
        let one = Manifests::from([("package.json".to_owned(), "1".to_owned())]);
        let none = Manifests::new();
        let later = Instant::now() + TIME_LIMIT;
        let found = |blobs: &Blobs| judge(&one, &none, blobs, &[], later).expect("in time");
        let not_text = Blobs::from([("1".to_owned(), vec![0xff])]);
        assert_eq!(found(&not_text).len(), 0);
        let absent = found(&Blobs::new());
        assert_eq!(absent.len(), 1, "{absent:?}");
        assert!(absent[0].detail.contains("git did not give the file"));
    }

    #[test]
    fn a_json_card_is_searched_as_its_keys_and_strings_and_other_cards_as_written() {
        let json = "\u{feff}{\"a\": [{\"b\": \"x\\ny\"}], \"c\": 1}";
        assert_eq!(card_text(json.to_owned()), "a\nb\nx\ny\nc");
        assert_eq!(card_text("Adds x\\ny".to_owned()), "Adds x\\ny");
    }

    #[test]
    fn quoted_keys_in_project_urls_and_scripts_are_not_dependencies() {
        let text = "[project]\nname = \"app\"\ndependencies = []\n[project.urls]\n\
                    \"Homepage\" = \"https://example.invalid\"\n[project.scripts]\n\
                    \"app-run\" = \"app:main\"\n";
        assert_eq!(names(Ecosystem::Python, text), Vec::<String>::new());
    }

    #[test]
    fn a_comment_holding_an_equals_sign_does_not_hide_the_next_name() {
        let text = "[project]\ndependencies = [\n  # pin = later\n  \"httpx>=0.27\",\n]\n";
        assert_eq!(names(Ecosystem::Python, text), ["httpx"]);
    }

    #[test]
    fn keys_of_a_multi_line_inline_table_are_not_dependencies() {
        let text = "[dependencies]\nserde = {\n  version = \"1\",\n  features = [\"derive\"],\n}\n";
        assert_eq!(names(Ecosystem::Cargo, text), ["serde"]);
    }

    #[test]
    fn an_unbalanced_brace_in_a_string_does_not_hide_the_names_below_it() {
        let text = r#"{"scripts": {"x": "echo }"}, "dependencies": {"a": "}", "left-pad": "1"}}"#;
        assert_eq!(names(Ecosystem::Npm, text), ["a", "left-pad"]);
    }

    #[test]
    fn a_very_deep_manifest_is_an_error_not_a_crash() {
        let deep = "[".repeat(100_000);
        assert!(read(Ecosystem::Npm, &deep).is_err());
        assert!(read(Ecosystem::Cargo, &format!("a = {deep}")).is_err());
        let dotted = format!("[{}a]\n", "a.".repeat(100_000));
        assert!(read(Ecosystem::Cargo, &dotted).is_err());
    }

    #[test]
    fn a_manifest_over_the_size_limit_is_not_parsed() {
        let long = |bytes: usize| format!("{{}}{}", " ".repeat(bytes - 2));
        assert!(read(Ecosystem::Npm, &long(MAX_MANIFEST_BYTES)).is_ok());
        assert!(read(Ecosystem::Npm, &long(MAX_MANIFEST_BYTES + 1)).is_err());
    }

    #[test]
    fn every_listed_cargo_table_is_read_and_a_rename_is_its_package() {
        let text = "[package]\nname = \"me\"\n[dependencies]\na = \"1\"\nx = { package = \"b\" }\n\
                    w = { workspace = true }\n[dev-dependencies.c]\nversion = \"1\"\n\
                    [build-dependencies]\nd = \"1\"\n[dev_dependencies]\ne = \"1\"\n\
                    [build_dependencies]\nf = \"1\"\n[workspace.dependencies]\ng = \"1\"\n\
                    [target.'cfg(windows)'.dependencies]\nh = \"1\"\n\
                    [features]\nnot = []\n[patch.crates-io]\nalso-not = \"1\"\n";
        assert_eq!(
            names(Ecosystem::Cargo, text),
            ["a", "b", "c", "d", "e", "f", "g", "h"]
        );
        assert_eq!(own(Ecosystem::Cargo, text), ["me"]);
    }

    #[test]
    fn every_listed_npm_key_is_read_and_an_alias_is_its_package() {
        let text = "\u{feff}{\"name\": \"me\", \"dependencies\": {\"a\": \"1\", \
                    \"x\": \"npm:@s/b@2\", \"y\": \"npm:c\"}, \"devDependencies\": {\"d\": \"1\"}, \
                    \"peerDependencies\": {\"e\": \"1\"}, \"optionalDependencies\": {\"f\": \"1\"}, \
                    \"overrides\": {\"not\": \"1\"}}";
        assert_eq!(
            names(Ecosystem::Npm, text),
            ["@s/b", "a", "c", "d", "e", "f"]
        );
        assert_eq!(own(Ecosystem::Npm, text), ["me"]);
    }

    #[test]
    fn a_listed_key_of_another_type_declares_nothing() {
        let none = Vec::<String>::new();
        assert_eq!(names(Ecosystem::Npm, r#"{"dependencies": ["a"]}"#), none);
        assert_eq!(names(Ecosystem::Cargo, "dependencies = \"a\"\n"), none);
        let text = "[project]\ndependencies = \"a\"\n";
        assert_eq!(names(Ecosystem::Python, text), none);
    }

    #[test]
    fn every_listed_python_key_is_read() {
        let text = "[project]\nname = \"me\"\ndependencies = [\"a[x]>=1\"]\n\
                    [project.optional-dependencies]\ng = [\"b ; python_version > '3'\"]\n\
                    [dependency-groups]\nt = [\"c\", { include-group = \"g\" }]\n\
                    [build-system]\nrequires = [\"d\"]\n\
                    [tool.poetry]\nname = \"me-too\"\n\
                    [tool.poetry.dependencies]\npython = \"^3\"\ne = \"1\"\n\
                    [tool.poetry.dev-dependencies]\nf = \"1\"\n\
                    [tool.poetry.group.x.dependencies]\ng = \"1\"\n\
                    [tool.uv]\ndev-dependencies = [\"not\"]\n";
        assert_eq!(
            names(Ecosystem::Python, text),
            ["a", "b", "c", "d", "e", "f", "g"]
        );
        assert_eq!(own(Ecosystem::Python, text), ["me", "me-too"]);
    }
}
