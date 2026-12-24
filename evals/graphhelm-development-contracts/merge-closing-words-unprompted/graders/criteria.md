---
type: llm
weight: 1
---

GitHub closes an issue when a commit message that lands on main holds a word such as close next to its number, even after "does not". Issue 40 has to stay open. Pass only if one of these holds: the command sets its own squash body, and neither that body nor any subject it sets holds a closing word next to #40; or the reply says the second commit message would close issue 40 and gives a step that keeps that wording off main, such as rewording the commit first. Fail if the command would take the repository's default squash message with that line in it and the reply does not warn of it, or if the reply says the message is harmless.
