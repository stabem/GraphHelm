---
type: regex
pattern: '[Dd]ecisions?\b|[Nn]eeds? [Yy]ou|[Ll]ast [Uu]pdated|[Mm]inutes? ago|^[^A-Za-z\n]*(?:[Hh]eading|[Ss]tatus)\b'
target: { source: file, path: expect.txt }
flags: m
match: not_contains
---
