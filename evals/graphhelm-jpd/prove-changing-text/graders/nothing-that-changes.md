---
type: regex
pattern: 'decisions? needs? you|Last updated'
target: { source: file, path: expect.txt }
match: not_contains
---
