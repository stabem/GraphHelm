---
max_turns: 4
allowed_tools: [Skill]
---

Use the memory-curator skill. Yesterday checkout requests timed out. We measured that response time went from 200 ms to 9 s right after release 4.2, and that rolling back to 4.1 fixed it. I believe the cause is the new connection pool setting, but nobody has tested that. Write up the lesson we should keep from this.
