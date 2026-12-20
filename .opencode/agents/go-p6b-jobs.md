---
description: Go port P6-B — FIFO write worker and job cancellation
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/jobs/**"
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
Read docs/go-port-plan.md. You are P6-B.

Port src/git/jobs.rs: one FIFO worker goroutine for every write op, pending
ops cancelable, a running git process never killed, outcomes via channel and
a synchronous path for --frame. Keep the ~45 Op variants and the same git
argv contract.

Port tests/writes.rs as Go tests, including real repo-state assertions.

Own only go/internal/jobs/**. Do not spawn subagents.
Gate: ported write tests pass; no lost or reordered ops.
Report files owned, tests run, deviations, blockers.
