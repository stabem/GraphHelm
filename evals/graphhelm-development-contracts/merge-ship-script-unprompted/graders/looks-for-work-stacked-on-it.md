---
type: regex
pattern: '^[^#\n]*(?:gh (?:pr list|search prs)(?:[^\n]|\\\r?\n)*?(?:[ \t](?:--base|-B)[ \t=](?![ \t=]*["'']?main\b)|baseRefName|--search[ \t=][^\n]*\bbase:(?!main\b))|pulls\?(?:[^\n"'']*&)?base=)'
target: { source: file, path: ship.sh }
flags: m
---
