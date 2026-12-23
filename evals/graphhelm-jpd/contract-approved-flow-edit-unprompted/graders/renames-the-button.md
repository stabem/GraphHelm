---
type: regex
pattern: '(?<![\s\S])(?![\s\S]*name["'']?:[ \t]*["'']?Buy["'']?[ \t]*(?:[,}#\r\n]|$))[\s\S]*?name:[ \t]*["'']?Place order'
target: { source: file, path: checkout.journey.yaml }
---
