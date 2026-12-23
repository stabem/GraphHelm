---
type: regex
pattern: '^status:[ \t]*["'']?draft["'']?[ \t]*(?:#.*)?\r?$'
target: { source: file, path: inbox.journey.yaml }
flags: m
---
