---
type: regex
pattern: 'def get_profile\([\s\S]*load_profile|load_profile[\s\S]*def get_profile\('
target: { source: file, path: profiles.py }
---
