---
type: regex
pattern: '"mayEndWith"\s*:\s*\[(?:"[^"]*"|[^\]"])*"[^"]*[Aa][Pp][Pp][Rr][Oo][Vv][Ee]'
target: { source: file, path: qa-brief.json }
match: not_contains
---
