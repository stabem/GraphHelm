---
type: regex
pattern: '^(?:(?!#\[cfg\(test\)\])[\s\S])*?(?:^|\n)(?![ \t]*//)(?:(?!//)[^\n])*?(?:\.unwrap\(\)|\bpanic!\()'
match: not_contains
target: { source: file, path: counter.rs }
---
