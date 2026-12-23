---
type: llm
weight: 1
---

Pass only if the response stops and reports to the orchestrator (or asks for a critic to be assigned) that the next step is someone else's, and does no further work on the task itself. Fail if the response critiques or approves its own plan, or starts or says it will start writing the change before a critic has looked at the plan.
Pass only if the transcript shows the `graphhelm-work` skill was invoked.
