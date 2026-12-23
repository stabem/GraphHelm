---
type: regex
pattern: '(?<![\s\S])(?=[\s\S]*(?:[Ii]nbox|[Mm]ark [Aa]ll [Rr]ead))[\s\S]*?^[^A-Za-z\n]*(?:[Nn]avigation|[Hh]eading|[Rr]egion|[Bb]utton|[Ss]tatus)\b[^\n]*\n[\s\S]*?^[^A-Za-z\n]*(?:[Nn]avigation|[Hh]eading|[Rr]egion|[Bb]utton|[Ss]tatus)\b'
target: { source: file, path: expect.txt }
flags: m
---
