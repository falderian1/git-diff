---
description: Go port P1-C — refs, log, stash, history and branches data
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/gitrefs/**"
    effect: allow
  - action: edit
    resource: "go/internal/gitlog/**"
    effect: allow
  - action: edit
    resource: "go/internal/gitstash/**"
    effect: allow
  - action: edit
    resource: "go/internal/history/**"
    effect: allow
  - action: edit
    resource: "go/internal/branches/**"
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
Read docs/go-port-plan.md and docs/go-port-matrix.md. You are P1-C.

Port src/git/refs.rs, log.rs, stash.rs, src/history/** (including the 8-lane
ASCII graph) and src/branches/mod.rs. Use gitexec and gitstatus from earlier
tracks; do not duplicate them.

Port tests/refs.rs, tests/log.rs, tests/stash.rs and
tests/history_actions.rs as Go tests.

Own only the paths listed above. Do not spawn subagents.
Gate: all ported tests pass. Report files owned, tests run, deviations.
