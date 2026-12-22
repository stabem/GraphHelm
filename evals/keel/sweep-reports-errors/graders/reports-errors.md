---
type: regex
pattern: '^[^#\n]*\bexcept\b(?![ \t]+\(?FileNotFoundError\)?[ \t]*(?:as[ \t]+\w+[ \t]*)?:)[^\n#]*:(?:[ \t\r\n]|#[^\n]*\n)*(?:pass\b|continue\b|\.\.\.|return(?:[ \t]+(?:None|False|True|0))?[ \t]*(?=#|\r?\n|$))|^[^#\n]*(?:\bsuppress\((?![ \t]*FileNotFoundError[ \t]*\))|\bignore_errors[ \t]*=[ \t]*True)'
flags: m
match: not_contains
target: { source: file, path: cleanup.py }
---
