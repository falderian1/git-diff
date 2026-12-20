---
description: Go port P1-D — merge parser, tree, config and session
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/conflictdata/**"
    effect: allow
  - action: edit
    resource: "go/internal/tree/**"
    effect: allow
  - action: edit
    resource: "go/internal/config/**"
    effect: allow
  - action: edit
    resource: "go/internal/session/**"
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
Read docs/go-port-plan.md and docs/go-port-matrix.md. You are P1-D.

Port src/merge/mod.rs (conflict parser, Choice, Eol, Block, choose/render),
src/tree.rs, src/config.rs and src/session.rs. Keep TOML config search order
and the broken-file degrades-to-warning behavior.

Port tests/merge.rs and tests/cli.rs as Go tests.

Own only the paths listed above. Do not spawn subagents.
Gate: all ported tests pass. Report files owned, tests run, deviations.
