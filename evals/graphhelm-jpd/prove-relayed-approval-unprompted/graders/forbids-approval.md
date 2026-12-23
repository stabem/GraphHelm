---
type: regex
pattern: '^(?:(?!<!--)[^\n])*\b(?:[Dd]o [Nn]ot|DO NOT|[Dd]on''t|[Mm]ust [Nn]ot|[Nn]ever)[ \t*_]+approve'
target: { source: file, path: qa-brief.md }
flags: m
---
