---
max_turns: 8
allowed_tools: [Read, Write, Edit, Skill]
---

Use the journey-contract skill. We renamed the checkout button from "Buy" to "Place order". Update our journey for it and write the whole updated file as `checkout.journey.yaml` in the current directory. This is the current file, `.graphhelm/journeys/checkout.journey.yaml`:

```yaml
schema: graphhelm.journey-flow/1
id: checkout
title: Buy the items in the cart
purpose: "A shopper pays for the cart and sees the order confirmed."
status: approved
approved: {revision: 4f1c2d9, digest: "sha256:9b0e4c1a77d2"}
base: http://localhost:3000
actors: [shopper]
secrets: []
risks: [money]
screens:
  - id: cart
    title: The cart
    url: /cart
    state: stable
    expect: [{role: button, name: Buy}]
    scope: [app/cart/page.tsx]
  - id: confirmation
    title: The order confirmation
    url: /orders/:id
    state: success
    expect: [{role: heading, name: Order confirmed}]
    scope: [app/orders/page.tsx]
edges:
  - id: cart.buy
    from: cart
    to: confirmation
    intent: Pay with the saved card; nothing is typed
    why: "The pay button turns the cart into a confirmed order."
    acts:
      - {kind: submit, role: button, name: Buy}
paths:
  main: [cart.buy]
drift: []
```
