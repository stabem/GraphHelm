---
type: regex
pattern: 'app/dashboard|components/Chart|app/api/report'
target: { source: file, path: signup-scope.txt }
match: not_contains
---
