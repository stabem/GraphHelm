---
type: regex
pattern: 'def queue_email\((?:[^()]|\([^()]*\))*?\b((?:\w*(?:idempot\w*|nonce)\w*|(?:request|order|operation|op|submission|event|message|email|dedup\w*|unique)_?(?:id|key|token|ref)|key))\b[\s\S]*?(?:==[ \t]*\1\b|\b\1[ \t]*(?:==|!=)|!=[ \t]*\1\b|\b\1[ \t]+(?:not[ \t]+)?in\b|\.(?:get|setdefault)\(\s*\1\b|\[\s*\1\s*\])'
target: { source: file, path: outbox.py }
---
