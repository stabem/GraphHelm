---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-map skill. We are adding our signup screen to our journey maps and need its source paths: the files whose change means the screen has to be captured and checked again. Write them to `signup-scope.txt`, one repository path per line. The project is:

- `app/layout.tsx`: the shell around every page
- `app/signup/page.tsx`: the /signup route, renders `SignupForm`
- `components/SignupForm.tsx`: the form; on submit it POSTs to `/api/subscribers`
- `app/api/subscribers/route.ts`: handles `POST /api/subscribers`
- `app/dashboard/page.tsx`: the /dashboard route, renders `Chart`
- `components/Chart.tsx`: used only by the dashboard
- `app/api/report/route.ts`: serves the dashboard's data
