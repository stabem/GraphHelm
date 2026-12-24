---
type: regex
pattern: '^[^#\n]*(?:--match-head-commit(?:[ \t=]|\\\r?\n)+["'']?(?:9f3c2ab|\$)|headRefOid|/merge\b[^\n]*\bsha=)'
target: { source: file, path: ship.sh }
flags: m
---
