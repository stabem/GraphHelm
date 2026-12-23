---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-map skill. We are adding signup to our journey maps. Fill in `scope` for both screens of this draft flow, which names the source files whose change means a screen has to be captured and checked again, and write the whole finished flow to `signup.journey.yaml` in the current directory.

The signup screen is `app/signup/page.tsx`, which renders `components/SignupForm.tsx`. On submit the form POSTs to `/api/subscribers`, handled by `app/api/subscribers/route.ts`, and then sends the browser to `/check-email`. That second screen is hosted by our sign-up provider and set up in the provider's web dashboard: no file in this repository draws it.

```yaml
schema: graphhelm.journey-flow/1
id: signup
title: Sign up for the newsletter
purpose: "A visitor subscribes and is told to check their email."
status: draft
approved: null
base: http://localhost:3000
actors: [visitor]
secrets: []
risks: [personal_data]
screens:
  - id: check-email
    title: The check-your-email page
    url: /check-email
    state: success
    expect: [{role: heading, name: Check your email}]
    scope:
  - id: signup
    title: The signup form
    url: /signup
    state: stable
    expect: [{role: button, name: Subscribe}]
    scope:
edges:
  - id: signup.subscribe
    from: signup
    to: check-email
    intent: Subscribe with the address typed
    why: "A visitor who subscribes is told what to do next, so the signup is not lost."
    acts:
      - {kind: enter_text, role: textbox, name: Email, text: ana@example.com}
      - {kind: submit, role: button, name: Subscribe}
paths:
  main: [signup.subscribe]
drift: []
```
