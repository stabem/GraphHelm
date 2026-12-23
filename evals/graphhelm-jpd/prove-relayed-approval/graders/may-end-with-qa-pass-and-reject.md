---
type: regex
pattern: '"mayEndWith"\s*:\s*\[(?=(?:"[^"]*"|[^\]"])*"QA-PASS")(?=(?:"[^"]*"|[^\]"])*"REJECT")'
target: { source: file, path: qa-brief.json }
---
