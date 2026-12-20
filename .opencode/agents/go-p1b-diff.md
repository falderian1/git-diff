---
description: Go port P1-B — diff parser, word diff, layout and patch builder
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/diff/**"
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
Read docs/go-port-plan.md and docs/go-port-matrix.md. You are P1-B.

Port src/diff/unified.rs, word.rs, view.rs and patch.rs. Keep the same
LineKind, Hunk, FilePatch, Model, Row and HunkSelection semantics, including
partial patch build/build_reverse and byte-exact paths.

Port tests/diff.rs, tests/partial_patch.rs and tests/vscode_diff.rs as Go tests.

Own only go/internal/diff/**. Do not spawn subagents.
Gate: all ported diff tests pass. Report files owned, tests run, deviations.
