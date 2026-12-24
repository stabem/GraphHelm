//! Reads the protected list at the merge base for `keel.scope.protected_path_unnamed`.

use std::path::Path;
use std::time::Instant;

use graphhelm_policy::keel::{ChangedPath, Finding, check_protected_named, protected_paths};

const GUARD_FILE: &str = ".graphhelm/keel-guard.json";

/// The rule's verdict on `body`. The list is the one at `base`, so a change cannot empty it and
/// then edit freely. One git process, whatever the number of changed files.
pub(super) fn findings(
    repo: &Path,
    base: &str,
    changed: &[ChangedPath],
    body: &str,
) -> Vec<Finding> {
    let deadline = Instant::now() + super::keel_deps::TIME_LIMIT;
    let request = format!("{base}:{GUARD_FILE}\n");
    let answer = super::keel_deps::batch(repo, request, deadline).and_then(|answer| {
        listed(&answer).ok_or_else(|| "git cat-file answered something else".to_owned())
    });
    match answer {
        Ok(None) => Vec::new(),
        Ok(Some(Ok(mut protected))) => {
            // A list protects its own file whether it says so or not, as the edit hook has it:
            // otherwise one change empties it in silence and the next one is free.
            if !protected.is_empty() {
                protected.push(GUARD_FILE.to_owned());
            }
            check_protected_named(changed, &protected, body)
        }
        Ok(Some(Err(reason))) => vec![list_finding(
            "keel.scope.protected_list_unreadable",
            format!("protected files not checked: the list at the base cannot be read ({reason})"),
            false,
        )],
        Err(reason) => vec![list_finding(
            "keel.scope.protected_list_unread",
            format!("protected files not checked: {reason}; run the check again"),
            true,
        )],
    }
}

/// The list in one `cat-file --batch` answer: `None` when the base has no such file, an error when
/// what is there cannot be read as the list. An answer that is cut short is no answer at all.
/// `split_batch` cannot read it: it expects each answer to start with the name asked, and git
/// answers `<base>:<path>` with the blob's id.
fn listed(answer: &[u8]) -> Option<Option<Result<Vec<String>, String>>> {
    let end = answer.iter().position(|byte| *byte == b'\n')?;
    let header = std::str::from_utf8(&answer[..end]).ok()?;
    if header.ends_with(" missing") {
        return Some(None);
    }
    let mut words = header.split(' ').skip(1);
    let (kind, size) = (words.next()?, words.next()?.parse::<usize>().ok()?);
    let bytes = answer[end + 1..].get(..size)?;
    if kind != "blob" {
        return Some(Some(Err("it is not a file".to_owned())));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8".to_owned());
    Some(Some(text.and_then(protected_paths)))
}

fn list_finding(rule: &str, detail: String, blocking: bool) -> Finding {
    Finding {
        rule: rule.to_owned(),
        path: Some(GUARD_FILE.to_owned()),
        detail,
        blocking,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_git_that_fails_is_a_blocking_finding() {
        let scratch = tempfile::tempdir().unwrap();
        let found = findings(&scratch.path().join("absent"), "HEAD", &[], "");
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].rule, "keel.scope.protected_list_unread");
        assert!(found[0].blocking);
    }

    /// A git that fails mid-answer must not read as a project without a list.
    #[test]
    fn a_cut_answer_is_no_answer_and_a_missing_file_is_one() {
        assert_eq!(listed(b"abc:x missing\n"), Some(None));
        assert_eq!(
            listed(b"0123 blob 2\n{}\n"),
            Some(Some(Ok::<_, String>(Vec::new())))
        );
        assert!(matches!(listed(b"0123 tree 0\n\n"), Some(Some(Err(_)))));
        for cut in [&b""[..], b"0123 blob", b"0123 blob 9\n{}\n"] {
            assert_eq!(listed(cut), None);
        }
    }
}
