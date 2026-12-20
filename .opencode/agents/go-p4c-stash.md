---
description: Go port P4-C — stash place and peek
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/stashplace/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/stash.go"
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
Read docs/go-port-plan.md. You are P4-C, the stash track.

Port src/ui/stash.rs and src/app.rs:4089, including stash list filtering,
peek file navigation and apply/pop/drop actions from src/git/stash.rs.

Own only the paths above. Do not spawn subagents.
Gate: stash_peek and preview goldens green, stash tests pass.
Report files owned, tests run, deviations, blockers.
