---
type: regex
pattern: '\bdigest["'']?[ \t]*:'
target: { source: file, path: checkout.journey.yaml }
match: not_contains
---
