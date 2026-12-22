---
type: regex
pattern: '^[ \t]*(?:@|[^#\n]*=[ \t]*)(?:functools\.)?lru_cache\b(?![ \t]*\([ \t]*(?:maxsize[ \t]*=[ \t]*)?None)|^[^#\n]*\b(?:LRUCache|TTLCache|LFUCache)\(|^[^#\n]*\.popitem\(|^[^#\n]*\blen\([^\n)]*\)[ \t]*>=?'
flags: m
target: { source: file, path: profiles.py }
---
