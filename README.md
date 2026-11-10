# git-diff

VS Code's Source Control view, in the terminal: staged/unstaged lists, per-file
diffs with intra-line emphasis, a commit graph, branches/remotes/tags/stash and a
3-pane conflict resolver — one static binary that shells out to your `git`.

**Status: M1.** The worktree list and the diff pane work: repo discovery,
branch/upstream header, staged/changes/conflicts/untracked sections, per-file
diffs in three layouts, hunk navigation, in-diff search, syntax colouring —
plus a headless `--frame` renderer that the snapshot tests run against. Staging,
history, the graph, branches and the conflict resolver are M2–M5 (see
`PLAN.md`).

## Build and run

Needs a Rust toolchain (edition 2024, `rust-version` in `Cargo.toml` is the
floor) and `git` ≥ 2.30 on `PATH`.

```sh
cargo build --release
./target/release/git-diff          # the current directory
./target/release/git-diff ~/src/thing
./target/release/git-diff --no-syntax      # plain text: no syntax colours
cargo build --release --no-default-features  # 1.3 MB binary, no syntect at all
```

Keys, worktree list: `q`/`Esc` quit · `j`/`k` or arrows move · `g`/`G`
first/last · `PageUp`/`PageDown` · `r` refresh · `t` toggle tree (flat only
until M4) · `Enter`/`l` open the diff.

Keys, diff pane: `j`/`k` move · `Ctrl+D`/`Ctrl+U` half page · `g`/`G` start/end
· `n` next match or next hunk · `p` previous hunk · `|` cycle
stacked → split → aligned · `+`/`-` pan sideways · `/` search · `r` reload ·
`Esc`/`h` back to the list.

The three layouts are the same model drawn differently: **stacked** is the
familiar unified diff with three lines of context, **split** puts old and new
side by side, and **aligned** asks git for the whole file (`-U100000`) so
unchanged runs line up with their real line numbers. Intra-line emphasis
underlines what changed inside a paired line in all three.

Syntax colouring is lazy: only rows on screen are parsed, and each side of the
patch keeps a parser state with checkpoints every 200 lines, so scrolling costs
one line of parsing. A jump further than 2 000 lines restarts the parser at the
target — `G` on a 100 000-line file takes 2 ms instead of re-parsing for 4.5 s,
at the price of possibly mis-scoping the first lines after such a jump. Measured
on a 100 000-line file: first paint 104 ms, 0.6 ms per frame, 3.6 ms to colour
the first screen (`cargo test --release --test perf -- --ignored --nocapture`).

Headless, for bug reports and snapshots:

```sh
git-diff --frame --keys "j,j,space" /path/to/repo
```

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
UPDATE_FRAMES=1 cargo test         # regenerate tests/frames/*.txt, then review the diff
cargo test --release --test perf -- --ignored --nocapture   # latency budgets
sh scripts/demo-repo.sh            # throwaway repo with every state the view can show
```

Frame snapshots are plain text with no colour and no absolute paths, so they are
identical on any machine; they are generated only on request, never implicitly.
