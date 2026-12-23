//! `keel.deps.fewer`: decides on dependency names; `graphhelm keel check` reads the manifests.
//! The closed list of what is read is in `docs/keel/KEEL_CHECK.md`.

use std::collections::BTreeSet;

use crate::keel::Finding;

pub const FEWER_DEPS: &str = "keel.deps.fewer";

/// A name is new or old inside its own registry only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ecosystem {
    Cargo,
    Npm,
    Python,
}

impl Ecosystem {
    /// The ecosystem of a manifest, by its file name. No other file is read.
    #[must_use]
    pub fn of_manifest(path: &str) -> Option<Self> {
        match path.rsplit('/').next()? {
            "Cargo.toml" => Some(Self::Cargo),
            "package.json" => Some(Self::Npm),
            "pyproject.toml" => Some(Self::Python),
            _ => None,
        }
    }

    /// One spelling for what the registry treats as one name.
    fn canonical(self, name: &str) -> String {
        let name = name.to_lowercase();
        match self {
            Self::Cargo => name.replace('_', "-"),
            Self::Npm => name,
            Self::Python => name
                .split(['-', '_', '.'])
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("-"),
        }
    }
}

/// A manifest whose dependencies cannot be read: the check cannot say it adds none.
#[must_use]
pub fn unread_manifest(path: Option<&str>, reason: &str) -> Finding {
    Finding {
        rule: FEWER_DEPS.into(),
        path: path.map(str::to_owned),
        detail: format!(
            "dependencies not read: {reason}; fix: make the manifest parse, or run the check again"
        ),
        blocking: true,
    }
}

/// One finding for each new name that no `texts` entry (the card, the body) holds as a word.
/// `had` is what the repository already carries; `changed` is each changed manifest at the head
/// with the names it declares.
#[must_use]
pub fn check_new_dependencies(
    had: &[(Ecosystem, String)],
    changed: &[(String, Vec<String>)],
    texts: &[String],
) -> Vec<Finding> {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '@' | '/');
    // Sentence punctuation and a version after `@` are not part of a name.
    let words: Vec<&str> = texts
        .iter()
        .flat_map(|text| text.split(|c| !part(c)))
        .map(|word| {
            let word = word.trim_end_matches('.');
            match word.rfind('@') {
                Some(at) if at > 0 => &word[..at],
                _ => word,
            }
        })
        .collect();
    let mut seen: BTreeSet<(Ecosystem, String)> = had
        .iter()
        .map(|(ecosystem, name)| (*ecosystem, ecosystem.canonical(name)))
        .collect();
    let mut findings = Vec::new();
    for (path, names) in changed {
        let Some(ecosystem) = Ecosystem::of_manifest(path) else {
            continue;
        };
        for name in names {
            let wanted = ecosystem.canonical(name);
            // Inserted first, so a name in two manifests is reported once.
            if !seen.insert((ecosystem, wanted.clone()))
                || words.iter().any(|word| ecosystem.canonical(word) == wanted)
            {
                continue;
            }
            findings.push(Finding {
                rule: FEWER_DEPS.into(),
                path: Some(path.clone()),
                detail: format!(
                    "new dependency `{name}` is named neither in the card nor in the pull request \
                     body; fix: name it there and say why own code will not do"
                ),
                blocking: true,
            });
        }
    }
    findings
}
