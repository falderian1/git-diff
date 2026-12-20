---
description: Go port P7-C — static cross-builds and packaging parity
mode: all
permissions:
  - action: edit
    resource: "*"
    effect: deny
  - action: edit
    resource: "packaging/**"
    effect: allow
  - action: edit
    resource: "scripts/release/**"
    effect: allow
  - action: edit
    resource: "go/build/**"
    effect: allow
  - action: shell
    resource: "*"
    effect: deny
  - action: shell
    resource: "go *"
    effect: allow
  - action: subagent
    resource: "*"
    effect: deny
---
Read docs/go-port-plan.md. You are P7-C.

Reproduce the release artifacts with CGO_ENABLED=0 and GOOS/GOARCH targets:
x86_64 and aarch64 static Linux binaries, tarball and AUR package matching
packaging/. Do not overwrite existing dist/ artifacts; write new files under
go/build and scripts/release. Do not spawn subagents.

Gate: both targets cross-compile and archives list the expected files.
Report commands used, artifact sizes, deviations.
