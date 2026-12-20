---
description: Go port P2-B — worktree file list and tree folding
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/worktree/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/worktree.go"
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
Read docs/go-port-plan.md. You are P2-B.

Port the worktree place from src/ui/worktree.rs and the file-list behavior in
src/app.rs:2336. Flat/tree folding, selection, per-pane scroll and the
hit-map entries for click-to-select. Consume the ports from P2-A; do not edit
shared files. Do not spawn subagents.

Gate: all worktree and tree goldens green. Report files owned, tests run,
deviations, blockers.
