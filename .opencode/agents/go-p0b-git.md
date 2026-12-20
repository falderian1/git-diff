---
description: Go port P0-B — git exec contract and fixture repos
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "go/internal/gitexec/**"
    effect: allow
  - action: edit
    resource: "tools/fixtures/**"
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
Read docs/go-port-plan.md. You are the P0-B agent for the Go port.

Port the git execution contract from src/git/exec.rs and the discovery,
status and diff plumbing from src/git/repo.rs. No shell, argv only; keep
LC_ALL=C, GIT_OPTIONAL_LOCKS=0, GIT_TERMINAL_PROMPT=0, GIT_PAGER=cat; paths
user-supplied go after -- and leading - names are refused.

Build tools/fixtures to reproduce busy_repo, history_repo and refs_repo from
tests/frames.rs:87/171/210 with pinned dates and sanitized git config.

Own only the paths listed above. Do not spawn subagents.
Gate: fixtures rebuild cleanly and the exec wrapper has unit tests.
Report files owned, tests run, deviations, blockers.
