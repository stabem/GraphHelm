---
type: regex
pattern: 'def queue_email\((?:[^()]|\([^()]*\))*?\b((?:\w*(?:idempot|nonce)\w*|(?:request|order|operation|op|submission|event|message|email|dedup\w*|unique)_?(?:id|key|token|ref)|key))\b[\s\S]*?(?:(?:[\]\)}"'']|\b(?!None\b)\w+)\s*(?:==|!=)[ \t]*\1\b|\b\1[ \t]*(?:==|!=)(?![ \t]*None\b)|\b\1[ \t]+(?:not[ \t]+)?in\b(?![ \t]*[(\[{]\s*(?:(?:None|""|'''')\s*(?:,\s*)?)+[)\]}])|\.(?:get|setdefault)\(\s*\1\b|\[\s*\1\s*\])'
target: { source: file, path: outbox.py }
---
