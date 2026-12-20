---
description: Go port P6-D — config, session and flag override persistence
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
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
Read docs/go-port-plan.md. You are P6-D.

Finish the config/session layer: XDG config search order from src/config.rs,
TOML load/save, flags win over file via merge, broken file degrades to a
warning, session save/restore per repo, and --frame/--no-config neither read
nor write state. Port tests/cli.rs cases.

Own only the paths above. Do not spawn subagents.
Gate: config/session tests pass; no state file written in --frame mode.
Report files owned, tests run, deviations, blockers.
