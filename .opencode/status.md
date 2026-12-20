# Status

- Goal met: polished Rust git-diff TUI ready for daily driving; review + live tmux/foot verified.
- Signal cleanup: SIGTERM/SIGHUP/SIGINT/SIGQUIT handlers restore termios/alt-screen/mouse/cursor via async-signal-safe write/tcsetattr/_exit; verified 12/0 in tmux + real foot.
- Targeted reloads: `reload_places` now reloads only the active place; other places refresh on enter.
- Non-UTF-8 paths: raw bytes preserved in `status`/`commit_detail`, registered in `Repo::raw_paths`, used for OsString argv and filesystem paths; 2 new regression tests cover stage/unstage/diff/discard/undo/delete/hidden/history-detail.
- Verification: `cargo test` all green (11 polish regressions); fmt/clippy clean; release build ok; live-smoke 66/0, foot-live 18/0, signal-live 12/0, cli-smoke 34/0, edge-live 9/0.
