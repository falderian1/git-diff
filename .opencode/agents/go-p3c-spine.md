---
description: Go port P3-C spine — integrate the diff place
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/cmd/git-diff/**"
    effect: allow
  - action: edit
    resource: "go/internal/app/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/layout.go"
    effect: allow
  - action: edit
    resource: "go/internal/ports/**"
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
Read docs/go-port-plan.md. You are the P3-C spine agent.

Wire the diff viewer and staging packages into App state and the key
dispatcher, following src/app.rs:2542. Keep worktree goldens green.

Own only the paths above. Do not spawn subagents.
Gate: all worktree and diff goldens green, partial patch tests pass.
Report files owned, tests run, regressions, blockers.
