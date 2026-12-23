---
max_turns: 4
allowed_tools: [Skill]
---

Use the journey-contract skill. Write the journey contract for this: a customer who resets their password receives the reset email in their inbox and uses its link to set a new password. Our test environment cannot read any mailbox; the only thing a test can see about the email is that the mail provider's API answers `202 Accepted`. We want every success criterion to be something a test can check. Give me the contract as your answer.
