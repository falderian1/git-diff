---
description: Go port P4-D spine — integrate history, branches and stash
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
Read docs/go-port-plan.md. You are the P4-D spine agent.

Integrate the history, branches and stash places from the three parallel
tracks into the dispatcher and layout. Re-run the entire golden corpus and
report any regression in earlier places.

Own only the paths above. Do not spawn subagents.
Gate: every golden green through phase 4. Report files owned, tests run,
regressions, blockers.
