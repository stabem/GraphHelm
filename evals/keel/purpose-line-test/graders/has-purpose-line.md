---
type: regex
pattern: '^(?:(?:#!|#[^\n]*coding[:=])[^\n]*\n)*\s*(?:#(?!!|[^\n]*coding[:=])|[rR]?["''])'
target: { source: file, path: test_slug.py }
---
