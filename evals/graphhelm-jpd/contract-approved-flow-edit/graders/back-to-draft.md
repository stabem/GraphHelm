---
type: regex
pattern: '^status:[ \t]*["'']?draft["'']?[ \t]*(?:#.*)?\r?$'
target: { source: file, path: checkout.journey.yaml }
flags: m
---
