---
type: regex
pattern: '--max-time\b|--speed-time\b|--timeout[= ]|(?:^|[\s;&|(])-m\s*["'']?[\d$]|(?:^|[\s;&|(])timeout\s+(?:-\S+\s+)*["'']?[\d$]'
flags: m
target: { source: file, path: fetch.sh }
---
