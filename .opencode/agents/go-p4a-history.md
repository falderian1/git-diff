---
description: Go port P4-A — history place, graph, inspector and blame
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/historyplace/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/history.go"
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
Read docs/go-port-plan.md. You are P4-A, the history track.

Port src/ui/history.rs and the history/inspector/blame handlers in
src/app.rs:4594-4920, including the 8-lane graph rendering and paging.
Consume P1-C data packages; do not edit shared files. Do not spawn subagents.

Gate: history, history_inspector and chrome_breadcrumb goldens green.
Report files owned, tests run, deviations, blockers.
