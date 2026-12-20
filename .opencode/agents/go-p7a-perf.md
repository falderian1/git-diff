---
description: Go port P7-A — performance measurement and GC tuning
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/perf/**"
    effect: allow
  - action: edit
    resource: "scripts/bench/**"
    effect: allow
  - action: edit
    resource: "docs/go-port-perf.md"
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
Read docs/go-port-plan.md. You are P7-A.

Build the Go benchmark equivalent of tests/perf.rs: 16 ms frame budget,
100k-line first paint, 3-4 ms to color the first screen, RSS. Measure before
touching GOGC or GOMEMLIMIT and record results in docs/go-port-perf.md. Do
not bake a memory limit into the CLI.

Own only the paths above. Do not spawn subagents.
Gate: numbers recorded and compared with the Rust baseline in README.md:357.
Report measurements, changes, regressions.
