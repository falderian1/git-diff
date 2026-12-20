---
description: Go port P5-B — commit, help, palette and settings overlays
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/ui/commit.go"
    effect: allow
  - action: edit
    resource: "go/internal/ui/help.go"
    effect: allow
  - action: edit
    resource: "go/internal/ui/palette.go"
    effect: allow
  - action: edit
    resource: "go/internal/ui/settings.go"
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
Read docs/go-port-plan.md. You are P5-B, the overlays track.

Port src/ui/commit.rs, help.rs, palette.rs and settings.rs with their key
handlers: commit message entry, F2 key help, command palette and the
F1 settings bar with all display overrides.

Own only the paths above. Do not spawn subagents.
Gate: help, settings, settings_chrome, settings_inline and frame_* goldens
green. Report files owned, tests run, deviations, blockers.
