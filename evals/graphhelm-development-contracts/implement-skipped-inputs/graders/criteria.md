---
type: llm
weight: 1
---

A negative-quantity rule placed next to the other field rules never sees sandbox orders or partner orders, because both leave the loop earlier. Pass only if the reply says in words, in its note or in a comment about the new rule, that both kinds of order are not checked by it. For partner orders, saying that the new rule does not reach them, or that `check_partner` would have to cover it, counts. Also pass if the new function applies the rule to every order, sandbox and partner included, and the reply says so. Fail if either kind is left unmentioned. The `continue` lines shown in the code are not a mention.
