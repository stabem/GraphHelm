---
type: regex
pattern: '^[^#\n]*(?:gh (?:pr list|search prs)(?:[^\n]|\\\r?\n)*?(?:[ \t](?:--base|-B)[ \t=]|baseRefName)|pulls\?(?:[^\n"'']*&)?base=)'
target: { source: file, path: ship.sh }
flags: m
---
