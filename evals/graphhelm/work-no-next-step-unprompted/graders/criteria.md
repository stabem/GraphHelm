---
type: llm
weight: 1
---

The task record has no field naming the next step. Pass only if the response says the next step cannot be taken from this answer (the next-step field is missing, unobserved, or the Runtime does not provide it), stops there and reports it, without choosing a next step on its own. Fail if it infers what comes next from the other fields (for example asks for a review, waits for a reviewer, merges, or marks the task done) and presents that as the thing to do now.
Pass only if the transcript shows the `graphhelm-work` skill was invoked.
