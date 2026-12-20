## M1: Polish git-diff to daily-driving quality | status: completed

### T1.1: Baseline verification | status: completed
- [x] S1.1.1: `cargo test` baseline green
- [x] S1.1.2: Review subagent completed (25 findings triaged)
- [x] S1.1.3: Test subagent completed live tmux/foot matrix

### T1.2: Fix review + test findings | status: completed
- [x] S1.2.1: P1 fixes (resolver Esc, auth p, staged discard, multiline log, rename escape, editor path, textconv, frame config)
- [x] S1.2.2: P2 fixes (palette/search, previews, composer F5, branches, sessions, unicode, minimap, large diff, lazy stash stats, docs)
- [x] S1.2.3: Regression tests in tests/polish_regressions.rs (11 pass)
- [x] S1.2.4: Golden frames refreshed

### T1.3: Live verification | status: completed
- [x] S1.3.1: live-smoke 66/0, cli-smoke 34/0, edge-live 9/0
- [x] S1.3.2: Real foot Wayland session (foot-live 18/0): TERM=foot, keys, resize, Esc, quit, stty restored
- [x] S1.3.3: Signal restore in tmux (SIGTERM/HUP/INT/QUIT) and real foot SIGTERM (signal-live 12/0): stty restored, exit 128+signal, foot closes clean
- [x] S1.3.4: Targeted reloads: reload_places only reloads the visible place; others reload on enter
- [x] S1.3.5: Non-UTF-8 path fidelity: raw bytes kept in status/log details, raw-path map in Repo, OsString argv + filesystem paths; tests cover stage/unstage/diff/discard/undo/delete/hidden/commit-detail

### T1.4: Final verification | status: completed
- [x] S1.4.1: `cargo test` all suites green; `cargo fmt --check` clean; `cargo clippy --all-targets` clean; `cargo build --release` ok
- [x] S1.4.2: live-smoke 66/0, foot-live 18/0, signal-live 12/0, cli-smoke 34/0, edge-live 9/0
