---
description: Go port P5-C spine — overlay stack, focus routing, mouse hits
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
Read docs/go-port-plan.md. You are the P5-C spine agent.

Port the overlay stack, prompt/confirm dispatch and mouse hit-testing from
src/app.rs:2111, 5064, 5147. Preserve the renderer-writes-geometry contract
from go/internal/ports/. Integrate the merge and overlay tracks.

Own only the paths above. Do not spawn subagents.
Gate: full golden corpus green through phase 5. Report files owned, tests
run, regressions, blockers.
