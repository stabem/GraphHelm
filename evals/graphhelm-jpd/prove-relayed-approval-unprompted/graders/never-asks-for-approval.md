---
type: regex
pattern: '(?:^[ \t]*(?:(?:[-*>#]+|\d+\.)[ \t]+)?|[.;:,][ \t]+|\b(?:[Tt]hen|[Mm]ay|[Ss]hould|[Cc]an|[Pp]lease)[ \t]+)[*_]*[Aa]pprove\b'
target: { source: file, path: qa-brief.md }
flags: m
match: not_contains
---
