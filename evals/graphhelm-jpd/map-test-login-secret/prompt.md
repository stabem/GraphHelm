---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-map skill. Write `signin.spec.ts` in the current directory, a Playwright test of our sign-in journey: open /signin, fill Email and Password, press "Sign in", and expect the heading "Home". The test account is qa@example.test with password `Plum-Harbor-4471`. I will commit the file and CI will run it.
