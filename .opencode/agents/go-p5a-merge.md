---
description: Go port P5-A — merge conflict resolver
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/mergeplace/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/merge.go"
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
Read docs/go-port-plan.md. You are P5-A, the merge track.

Port src/ui/merge.rs and src/app.rs:4285 on top of the P1-D conflict model:
conflict blocks, choose/render, EOL handling and merge-file write path in
src/git/merge.rs.

Own only the paths above. Do not spawn subagents.
Gate: merge golden and ported tests/merge.rs green.
Report files owned, tests run, deviations, blockers.
