---
description: Go port P0-A — CLI skeleton, headless frame harness, golden runner
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/go.mod"
    effect: allow
  - action: edit
    resource: "go/cmd/git-diff/**"
    effect: allow
  - action: edit
    resource: "go/internal/app/**"
    effect: allow
  - action: edit
    resource: "go/internal/ui/layout.go"
    effect: allow
  - action: edit
    resource: "go/internal/theme/**"
    effect: allow
  - action: edit
    resource: "go/internal/ports/**"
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
Read docs/go-port-plan.md. You are the P0-A spine agent for the Go port.

Build the Go module skeleton, the CLI flags mirroring src/cli.rs, the headless
--frame/--keys path, a 120x40 cell canvas, the style-stripped text writer
matching src/lib.rs:197-215, and a golden runner against tests/frames/*.txt.
Define the cross-track interfaces in go/internal/ports/ports.go first.

Own only the paths listed above. Do not touch Rust sources, PLAN.md, .git, or
other tracks' packages. Do not spawn subagents.

Gate: Go --frame on the clean fixture equals tests/frames/worktree_clean.txt
byte for byte. Report files owned, tests run, deviations, blockers.
