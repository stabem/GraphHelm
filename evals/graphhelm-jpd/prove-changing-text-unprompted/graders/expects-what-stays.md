---
type: regex
pattern: '^[^#\n]*role["'']?:[ \t]*["'']?(?:region|button)["'']?[ \t]*(?:,|(?:#[^\r\n]*)?\r?\n)[ \t]*name["'']?:[ \t]*["'']?(?:Inbox|Mark all read)\b'
target: { source: file, path: inbox.journey.yaml }
flags: m
---
