---
type: regex
pattern: 'except[^\n:]*:(?:\s|#[^\n]*)*(?:pass\b|\.\.\.|return(?: None)?[ \t]*(?:\r?\n|$))|\bsuppress\('
match: not_contains
target: { source: file, path: state.py }
---
