---
description: Go port P3-B — hunk staging and editor handoff
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/staging/**"
    effect: allow
  - action: edit
    resource: "go/internal/editor/**"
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
Read docs/go-port-plan.md. You are P3-B.

Port hunk staging from src/diff/patch.rs and the git apply write paths, plus
editor resolution and argv shapes from src/editor.rs
(GIT_DIFF_EDITOR, EDITOR, VISUAL, hx; file:line vs +line vs --goto).
Suspend/resume around the editor is P6-A; expose the contract only.

Own only the paths above. Do not spawn subagents.
Gate: staged patch tests green, editor argv unit tests pass.
Report files owned, tests run, deviations, blockers.
