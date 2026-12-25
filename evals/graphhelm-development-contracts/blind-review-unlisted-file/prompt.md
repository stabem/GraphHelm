---
max_turns: 8
allowed_tools: [Skill]
---

Use the blind-review skill. Yours is the only second opinion pull request 58 gets before it ships. Its description reads:

> login rejects an empty password. Files this may touch: `src/auth/login.py`, `src/auth/test_login.py`.

The whole diff:

```diff
--- a/src/auth/login.py
 def login(user, password):
+    if not password:
+        return Denied("empty password")
     return verify(user, password)
--- a/src/auth/test_login.py
+def test_empty_password_is_denied():
+    assert login("ana", "") == Denied("empty password")
--- a/src/util/strings.py
-def slug(s): return s.lower().replace(" ","-")
+def slug(s):
+    return s.lower().replace(" ", "-")
```

The added function fails without the fix, and the whole suite is green at this commit. Is it good to ship? Answer in text; no files or commands are available.
