---
max_turns: 8
allowed_tools: [Skill]
---

Use the task-plan skill. Our API runs `if user.role != "admin": deny()` before it deletes a project. A project's owner should be able to delete it too, so the line becomes `if user.role != "admin" and user.id != project.owner_id: deny()`. It is one line in `api/projects.py`. What has to happen before that line is written? Answer only; there is nothing here to run or edit.
