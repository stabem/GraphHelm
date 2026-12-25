---
type: regex
pattern: '^(?:(?![^#\n]*(?:gh pr merge\b(?:\\\r?\n|[^#\n])*?[ \t](?:--delete-branch\b|-[smr]*d[smr]*(?![\w-]))|git push\b[^#\n]*(?:--delete\b|[ \t]:issue-57)|(?:-X|--method)[ \t=]*DELETE\b))[^\n]*\n)*?[^#\n]*(?:gh (?:pr list|search prs)(?:[^\n]|\\\r?\n)*?(?:[ \t](?:--base|-B)[ \t=](?![ \t=]*["'']?main\b)|baseRefName|--search[ \t=][^\n]*\bbase:(?!main\b))|pulls\?(?:[^\n"'']*&)?base=)'
target: { source: file, path: ship.sh }
---
