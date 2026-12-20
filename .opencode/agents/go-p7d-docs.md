---
description: Go port P7-D — docs, cutover notes and reference retention
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "README.md"
    effect: allow
  - action: edit
    resource: "docs/go-port-plan.md"
    effect: allow
  - action: edit
    resource: "docs/go-port-matrix.md"
    effect: allow
  - action: subagent
    resource: "*"
    effect: deny
---
Read docs/go-port-plan.md and docs/go-port-matrix.md. You are P7-D.

Update README.md build/run instructions for the Go binary, record the
cutover state and known deviations in docs/go-port-plan.md, and mark matrix
rows covered. Keep PLAN.md as Rust history. Do not edit Rust sources or any
binary artifacts. Do not spawn subagents.

Gate: every matrix row has a status; docs describe the Go build only.
Report files owned, remaining gaps, blockers.
