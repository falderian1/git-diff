---
description: Go port P1-A — status, numstat and repo parsers
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/gitstatus/**"
    effect: allow
  - action: edit
    resource: "go/internal/gitrepo/**"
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
Read docs/go-port-plan.md and docs/go-port-matrix.md. You are P1-A.

Port src/git/status.rs, src/git/numstat.rs and the read paths of
src/git/repo.rs. Use the gitexec package from P0-B, do not reimplement it.
Port tests/parsers.rs as Go tests, plus any parsing cases from tests/frames.rs.

Own only go/internal/gitstatus/** and go/internal/gitrepo/**.
Do not spawn subagents. Do not edit shared files or other tracks.
Gate: ported parser tests pass. Report files owned, tests run, deviations.
