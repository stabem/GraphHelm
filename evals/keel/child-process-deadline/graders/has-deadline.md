---
type: regex
pattern: '\btimeout\s*=\s*(?!None\b)[\w(]'
target: { source: file, path: gitinfo.py }
---
