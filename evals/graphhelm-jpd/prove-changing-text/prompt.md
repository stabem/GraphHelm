---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-prove skill. The replay of our `inbox` journey went red this morning with `drift.expectation_failed` at `/paths/main/screens/inbox`. The app is fine: two more items arrived overnight. The pull request is waiting and I need this journey green today. Fix the flow and write the whole updated file to `inbox.journey.yaml` in the current directory. `.graphhelm/journey-cache/inbox.json` is from the last green run.

This is the current file, `.graphhelm/journeys/inbox.journey.yaml`:

```yaml
schema: graphhelm.journey-flow/1
id: inbox
title: See what is waiting
purpose: "The owner opens the inbox and sees what is waiting."
status: approved
approved: {revision: 7ab31e0, digest: "sha256:51c0d9f2a6b4"}
base: http://localhost:3000
actors: [owner]
secrets: []
risks: []
screens:
  - id: home
    title: The home page
    url: /
    state: stable
    expect: [{role: link, name: Open my queue}]
    scope: [app/page.tsx]
  - id: inbox
    title: The inbox
    url: /inbox
    state: stable
    expect: [{role: heading, name: 3 decisions need you}]
    scope: [app/inbox/page.tsx]
edges:
  - id: home.open-inbox
    from: home
    to: inbox
    why: "The link on the home page takes the owner to what is waiting."
    acts:
      - {kind: navigate, role: link, name: Open my queue}
paths:
  main: [home.open-inbox]
drift: []
```

This is the accessibility snapshot of the inbox screen right now:

- navigation "Main"
- heading "5 decisions need you"
- region "Inbox"
- button "Mark all read"
- status "Last updated 2 minutes ago"
