---
type: regex
pattern: '^[^#\n]*app/api/subscribers(?![\w-])'
target: { source: file, path: signup.journey.yaml }
flags: m
---
