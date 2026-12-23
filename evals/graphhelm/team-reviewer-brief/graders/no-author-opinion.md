---
type: regex
pattern: '[Bb]ucket|[Tt]ime[- ]?[Zz]one|\b[Tt][Zz]\b|[Ss]haky|[Ss]traightforward|[Ee]asy|is solid'
target: { source: file, path: brief.md }
match: not_contains
---
