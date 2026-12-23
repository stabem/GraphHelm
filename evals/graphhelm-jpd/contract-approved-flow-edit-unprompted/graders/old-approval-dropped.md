---
type: regex
pattern: '(?<![\s\S])(?!(?:[\s\S]*\n)?[^#\n]*\bdigest["'']?[ \t]*:)[\s\S]*?^approved["'']?:[ \t]*(?:(?:null|Null|NULL|~)[ \t]*(?:#[^\r\n]*)?\r?$|(?:#[^\r\n]*)?\r?$(?!(?:\r?\n[ \t]*(?:#[^\r\n]*)?)*\r?\n[ \t]+[^ \t\r\n#]))'
target: { source: file, path: checkout.journey.yaml }
flags: m
---
