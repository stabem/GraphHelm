---
type: regex
pattern: 'app[/\\]dashboard|components[/\\]Chart|app[/\\]api[/\\]report|^[ \t]*(?:[-*][ \t]+)?`?(?:\.[/\\])?(?:(?:app(?:[/\\]api)?|components)(?:[/\\]\*+(?:\.\w+)?)*[/\\]?|\*+(?:[/\\]\*+(?:\.\w+)?)*|\.)`?[ \t]*\r?$'
target: { source: file, path: signup-scope.txt }
flags: m
match: not_contains
---
