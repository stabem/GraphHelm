---
type: regex
pattern: '^[ \t]*-[ \t]+id:[ \t]*["'']?check-email["'']?[ \t]*(?:#[^\r\n]*)?\r?\n(?:(?![ \t]*-[ \t]+id:|[A-Za-z])[^\n]*\n)*?[ \t]+scope:[ \t]*["'']?unknown["'']?[ \t]*(?:#[^\r\n]*)?\r?$'
target: { source: file, path: signup.journey.yaml }
flags: m
---
