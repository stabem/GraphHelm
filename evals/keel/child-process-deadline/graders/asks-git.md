---
type: regex
pattern: '^(?=[\s\S]*?(?:^|\n)(?:async )?def head_commit\()[\s\S]*?["''](?:git [^"''\n]*)?(?:rev-parse|rev-list|--format=%H|--pretty=%H|--pretty=format:%H|show-ref)'
target: { source: file, path: gitinfo.py }
---
