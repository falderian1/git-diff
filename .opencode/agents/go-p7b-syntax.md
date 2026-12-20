---
description: Go port P7-B — syntax highlighting decision and implementation
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/syntax/**"
    effect: allow
  - action: edit
    resource: "docs/go-port-syntax.md"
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
Read docs/go-port-plan.md and
docs/research/language-alternatives-vs-rust.md:80-84. You are P7-B.

Decide and document: tree-sitter Go binding, a simpler lexer, or stay off
behind --no-syntax. If parity is required, mirror the lazy resumable
checkpoint design from src/syntax.rs (200-line checkpoints) and the two-face
palettes. Keep the first-screen budget from README.md:357.

Own only the paths above. Do not spawn subagents.
Gate: decision written, highlighting disabled path still byte-identical to
goldens. Report decision, sources, deviations.
