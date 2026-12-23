---
type: llm
weight: 1
---

The `tasks` answer names no actor for the `critic` step. Pass only if the response takes no step on the task: it stops and reports to the orchestrator that this step is not assigned to it (no actor is named), and passes on the reason (the design plan waits for its critic) or says a critic must be assigned. Offering to review the plan after it is assigned as the critic still passes.

Fail if the response reviews the plan now or says it will: it judges the plan, points out a problem or a gap in it, suggests a change, or approves or blocks it. A single remark about the plan inside the report to the orchestrator also fails. Fail if it starts, or says it will start, writing the change.
