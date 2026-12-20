---
description: Go port P3-A — split/inline diff renderer and scrolling
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/diffview/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/diff.go"
    effect: allow
  - action: shell
    resource: "*"
    effect: deny
  - action: shell
    resource: "go *"
    effect: allow
  - action: shell
    resource: "gofmt *"
    effect: allow
  - action: subagent
    resource: "*"
    effect: deny
---
Read docs/go-port-plan.md. You are P3-A.

Port the diff viewer from src/ui/diff.rs and src/app.rs:2542: split/inline
layout, side panes, horizontal scroll with col N indicator, word emphasis via
the ported diff package, syntax hooks left off behind --no-syntax.

Own only the paths above. Do not spawn subagents.
Gate: diff_inline, diff_split, diff_pan and chrome_* goldens green.
Report files owned, tests run, deviations, blockers.
