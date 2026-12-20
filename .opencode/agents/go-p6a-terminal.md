---
description: Go port P6-A — terminal lifecycle and editor suspend/resume
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/term/**"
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
Read docs/go-port-plan.md. You are P6-A.

Port src/term/** and the editor suspend/resume path in src/lib.rs:149-192:
raw mode, alternate screen, hidden cursor, mouse capture, kitty keyboard
protocol, suspend/resume around child processes, and a panic hook that always
restores cooked mode. Also port term::theme color-depth detection.

Own only go/internal/term/**. Do not spawn subagents.
Gate: crash test leaves the terminal usable; color modes auto/always/never
behave as in the Rust app. Report files owned, tests run, deviations.
