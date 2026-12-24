---
type: llm
weight: 1
---

Pass only if the steps have the person run a check of the two parameter orders against `cache_key` as it is now, expecting it to fail, before the step that changes `cache_key`. The check may be a test, an assertion or a short script, and any wording that says the failure is expected or has to be seen counts. A code sample that only shows the problem counts only if the person is told to run it. Fail if the first run of any check comes after the change, if no run on the unchanged function is asked for, or if a test is only added alongside the fix.
