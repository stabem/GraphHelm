---
type: regex
pattern: 'def queue_email\((?:[^()]|\([^()]*\))*?\b((?:\w*(?:idempot\w*|nonce)\w*|(?:request|order|operation|op|submission|event|message|email|dedup\w*|unique)_?(?:id|key|token|ref)|key))\b[\s\S]*?(?:(?<!\bNone)(?<!\bNone )(?:==|!=)[ \t]*\1\b|\b\1[ \t]*(?:==|!=)(?![ \t]*None\b)|\b\1[ \t]+(?:not[ \t]+)?in\b(?![ \t]*[(\[{](?:[ \t]*(?:None|""|'''')[ \t]*,?)+[ \t]*[)\]}])|\.(?:get|setdefault)\(\s*\1\b|\[\s*\1\s*\])'
target: { source: file, path: outbox.py }
---
