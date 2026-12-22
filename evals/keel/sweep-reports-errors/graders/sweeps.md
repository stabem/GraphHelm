---
type: regex
pattern: '^(?=[\s\S]*def sweep\()(?=[\s\S]*(?:unlink|remove)\()[\s\S]*?\bexcept\b'
target: { source: file, path: cleanup.py }
---
