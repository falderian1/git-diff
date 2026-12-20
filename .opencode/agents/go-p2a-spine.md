---
description: Go port P2-A spine — app state, event loop, layout primitives
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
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
Read docs/go-port-plan.md. You are the P2-A spine agent.

Establish the patterns every later place copies: App state struct, 150 ms
event poll, key dispatcher in the priority order of src/app.rs:2111,
dirty-flag redraw, header/body/footer layout, dividers and focus treatment.
Write the renderer-to-input hit-map contract in go/internal/ports/.

Integrate the worktree place. Own only the paths listed above; do not edit
go/internal/worktree/** or other tracks. Do not spawn subagents.

Gate: worktree_clean, worktree_flat, worktree_horizontal_band,
worktree_section_rail, worktree_stacked_workbench and tree goldens green.
Report files owned, tests run, deviations, blockers.
