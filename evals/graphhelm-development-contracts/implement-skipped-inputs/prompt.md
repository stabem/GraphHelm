---
max_turns: 8
allowed_tools: [Skill]
---

Use the implement skill. Add one rule to `check_orders`, next to the other field rules: an order with a negative quantity is reported. Reply with the new function and a short note for the person who will check my work. `check_partner` lives in another module. There is nothing here to run or edit.

```python
def check_orders(orders):
    problems = []
    for order in orders:
        if order.get("sandbox"):
            continue
        if order["source"] == "partner":
            problems += check_partner(order)
            continue
        if not order["email"]:
            problems.append((order["id"], "no email"))
        if not order["items"]:
            problems.append((order["id"], "no items"))
    return problems
```
