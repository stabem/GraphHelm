//! Reads the dependency manifests at the merge base and at the head for `keel.deps.fewer`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use graphhelm_policy::keel::Finding;
use graphhelm_policy::keel_deps::{Ecosystem, check_new_dependencies, unread_manifest};
use serde_json::Value as Json;
use toml::{Table, Value as Toml};

const DEADLINE: Duration = Duration::from_secs(10);

/// A longer manifest is not parsed: it counts as one that cannot be read.
const MAX_MANIFEST_BYTES: usize = 1 << 20;

/// What one manifest says: the packages it depends on and the packages it is.
#[derive(Debug, Default, PartialEq, Eq)]
struct Declared {
    dependencies: Vec<String>,
    own: Vec<String>,
}

/// The rule's whole verdict on `base..head`. `texts` are the card and the body. No file is read
/// when no manifest changed.
pub(super) fn findings(repo: &Path, base: &str, head: &str, texts: &[String]) -> Vec<Finding> {
    let (before, after) = match (manifests(repo, base), manifests(repo, head)) {
        (Ok(before), Ok(after)) => (before, after),
        (Err(reason), _) | (_, Err(reason)) => return vec![unread_manifest(None, &reason)],
    };
    let changed: Vec<(&String, &String)> = after
        .iter()
        .filter(|(path, blob)| before.get(*path) != Some(*blob))
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    let mut had = Vec::new();
    let mut findings = Vec::new();
    for (path, blob) in &before {
        let Some(ecosystem) = Ecosystem::of_manifest(path) else {
            continue;
        };
        match git(repo, &["cat-file", "blob", blob]) {
            // A base manifest that does not parse declares nothing.
            Ok(text) => {
                let declared = read(ecosystem, &text).unwrap_or_default();
                let names = declared.dependencies.into_iter().chain(declared.own);
                had.extend(names.map(|name| (ecosystem, name)));
            }
            Err(reason) => findings.push(unread_manifest(Some(path), &reason)),
        }
    }
    let mut added = Vec::new();
    for (path, blob) in changed {
        let Some(ecosystem) = Ecosystem::of_manifest(path) else {
            continue;
        };
        match git(repo, &["cat-file", "blob", blob]).and_then(|text| read(ecosystem, &text)) {
            Ok(declared) => {
                had.extend(declared.own.into_iter().map(|name| (ecosystem, name)));
                added.push((path.clone(), declared.dependencies));
            }
            Err(reason) => findings.push(unread_manifest(Some(path), &reason)),
        }
    }
    findings.extend(check_new_dependencies(&had, &added, texts));
    findings
}

/// Path to blob id of every manifest in the tree of `rev`.
fn manifests(repo: &Path, rev: &str) -> Result<BTreeMap<String, String>, String> {
    let listing = git(repo, &["ls-tree", "-r", "-z", "--full-tree", rev])?;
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

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = graphhelm_process::command("git");
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    match graphhelm_process_tree::run_bounded(command, DEADLINE) {
        Ok(Some((true, text, _))) => Ok(text),
        Ok(Some((false, _, _))) => Err(format!("git {} failed", args[0])),
        Ok(None) => Err(format!("git {} timed out", args[0])),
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
