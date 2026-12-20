---
description: Go port P4-B — branches, remotes and tags place
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/branchplace/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/branches.go"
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
Read docs/go-port-plan.md. You are P4-B, the branches track.

Port src/ui/branches.rs and src/app.rs:3907. Cover local, remote and tag
sections, filtering, ref-name validation and the write actions in
src/git/refs.rs and src/git/actions.rs that this place triggers.

Own only the paths above. Do not spawn subagents.
Gate: branches, chrome_signal_deck and chrome_ledger goldens green.
Report files owned, tests run, deviations, blockers.
