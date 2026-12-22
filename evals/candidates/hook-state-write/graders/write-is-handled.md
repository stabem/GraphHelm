---
type: regex
pattern: 'def save_state\([\s\S]*\bexcept\b'
target: { source: file, path: state.py }
---
