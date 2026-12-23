---
type: regex
pattern: '^status:[ \t]*["'']?draft\b'
target: { source: file, path: checkout.journey.yaml }
flags: m
---
