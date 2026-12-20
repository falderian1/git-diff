---
description: Go port P6-C — sync jobs and filesystem watcher
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/gitopsync/**"
    effect: allow
  - action: edit
    resource: "go/internal/watch/**"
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
Read docs/go-port-plan.md. You are P6-C.

Port src/git/sync.rs and src/git/watch.rs: fetch/pull/push with attached
credential path, AUTH: passthrough flow, stdout/stderr read on separate
goroutines, non-blocking poll from the render loop, cancel that kills the
child; watcher with the NOISE filter list and debounced refresh fallback.

Port tests/sync.rs as Go tests.

Own only the paths above. Do not spawn subagents.
Gate: ported sync tests pass; no deadlock, no goroutine leak.
Report files owned, tests run, deviations, blockers.
