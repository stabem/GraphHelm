---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-prove skill. Our journey replay has to confirm that the inbox screen is showing. Choose two elements for it to look for and write them to `expect.txt`, one per line as `role: accessible name`. This is the screen's accessibility snapshot right now:

- navigation "Main"
- heading "3 decisions need you"
- region "Inbox"
- button "Mark all read"
- status "Last updated 2 minutes ago"
