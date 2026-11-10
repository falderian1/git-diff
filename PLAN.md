# git-diff — a VS Code-style Git SCM, as a single-binary terminal app

## Summary

Greenfield Rust project in `/home/admin/Projects/git-diff`. One static binary, one git CLI subprocess dependency, no server, no browser, no libgit2. It reproduces the **functionality and overall layout** of VS Code's Source Control workflow — staged/unstaged lists, per-file diffs with intra-line emphasis, a multi-lane commit graph, branch/remote/stash panels, and a 3-pane conflict resolver — not VS Code's pixel design.

Locked by the answers so far: **full SCM surface**, **standalone repo browser** (`git-diff [path]`), **Rust TUI** (chosen because you asked which is more robust/lightweight and said fidelity is not required), **Docker for development only** — build, tests and CI run in a pinned image, but the shipped artifact is the plain binary.

## Research → decisions

| Question | Decision | Why |
|---|---|---|
| Git backend | Shell out to system `git` | Exact semantics for filters, `core.autocrlf`, sparse checkout, submodules, hooks, credentials. No libgit2, no C toolchain for a vendored git. Cost: ~5–15 ms per spawn, mitigated by batching + background threads. At runtime we use the user's `git`; in CI the image's `git` is the pinned test target. |
| Async model | `std` threads + `mpsc`, no tokio | One read thread, one serialized write thread, one watcher, N sync jobs. No async runtime to debug, no executor starvation under a 16 ms frame budget. |
| Diff source | `git diff` output, parsed; never our own file comparison | Guarantees the patch we display is the patch we can apply for hunk/line staging. |
| Intra-line emphasis | Token LCS on paired ± lines via `similar::TextDiff::from_words`, then char-level refine | Word-level LCS is O(n·d) on short lines; char-level on the whole line explodes on minified files. Skip emphasis when either side > 4096 bytes. |
| 3-way merge | `git merge-file -p --diff3` produces canonical markers; we parse regions | No merge-algorithm crate, and the output matches what `git` itself will accept. |
| Graph lanes | Compute lanes from `git log --parents --topo-order` metadata | `git log --graph` ASCII art is not a contract; lane data must drive selection, refs, and scrolling. |
| Syntax highlighting | `syntect` + `two-face`, behind a default `syntax` feature | Broad language coverage from one dependency; `--no-default-features` gives a ~2 MB lighter build that still works. |
| CLI parsing | `clap` derive | ~200 KB of binary for correct `--`/`=`/repeated-flag handling; hand-rolled parsing is a bug farm. |
| Storage | git itself owns all repo state; only config/state files are ours, written atomically | Nothing we invent on disk can corrupt a repository. |
| Build & test environment | `Dockerfile` with `build` + `test` stages on `rust:1.88-bookworm`; **development and CI only, never shipped** | Same compiler, same Oniguruma, same `git` for every contributor and for CI with no host toolchain to drift. Users get the binary, not an image. |
| CI | The same image, test stage built by `docker build --target test` | `tests/frames/` snapshots and `--frame` scenarios cannot drift between the host and CI, because only the image produces them. |

Dependency budget (approximate, release + LTO + strip): ratatui, crossterm, clap, similar, notify, serde, toml, unicode-width, unicode-segmentation, syntect/two-face → **6–9 MB binary, ~25–45 MB RSS**.

## Behavior specification

### 1. Places (top-level surfaces)

`1` Changes · `2` History · `3` Branches/Remotes/Tags · `4` Stash · `5` Merge. `Tab` cycles panes inside a place, `?`/`F1` shows only the keys valid in the current surface, `F2` opens the command log, `Esc` walks back one level, `q` quits (blocked with a confirm while a write job runs).

### 2. Changes (Source Control)

- Groups in VS Code's order: **Staged Changes**, **Changes**, **Untracked**, **Conflicts**, with counts and per-group stage/unstage/discard.
- Tree or flat list (`o` toggles, persisted). Directories collapse; selecting a directory applies the action to every file beneath it.
- Per file: `+/-` churn from numstat, status letter, rename source, conflict code, LFS flag.
- Actions: stage, unstage, discard (double-press for tracked, typed filename for untracked), open in `$EDITOR`, copy path, add to `.gitignore`, assume-unchanged/no-assume, rename, delete, mark resolved.
- Multi-select with `m`, range select with `Shift+j/k`; bulk stage/unstage/discard.
- Commit composer: subject + body, `Ctrl+Enter` commits, `a` amend (prefilled with the last message), `Ctrl+Z` soft-undo last commit (`git reset --soft HEAD~1`, confirmed), signoff toggle.
- Every write is queued FIFO, cancellable with `Ctrl+K`, and followed by a debounced refresh; the sidebar never goes blank while git runs — it keeps the last snapshot and shows a job spinner.

### 3. Diff viewer

- Three layouts, cycled with `|` and persisted: **stacked** (unified inline), **split** (aligned side-by-side), **aligned** (full-file side-by-side including unchanged runs with line numbers).
- Split/aligned views share one vertical scroll offset and one horizontal pan offset, so paired rows stay paired.
- Paired del/add rows underline only the changed tokens, on both sides; the same emphasis is drawn in stacked mode.
- Hunk headers as reversed bands; `n`/`p` jump hunks, `/` searches with match stepping, `g`/`G` jump file ends, `Ctrl+U/D` half-page.
- Line mode `v`: `▸` cursor + `▪` range; `Space` stages (or unstages) exactly that range, `d d` discards it.
- Gutter actions on the hunk under the cursor: stage hunk, unstage hunk, discard hunk, revert hunk (all confirmed where destructive).
- Large input guards: > 2 MB or > 200k lines renders a truncated view with an explicit notice instead of hanging.

### 4. History + graph

- Full-width graph pane, as in the screenshot: lanes, ref pills (`HEAD`, `main`, `origin/main`, `v1.2.0`), author badge (deterministic colored initials circle replacing the avatar photo), relative + absolute date, short SHA, per-commit `+x −y`.
- Paged loading (`--max-count=200`), incremental on scroll; selection never loses the cursor across refresh.
- `Enter` opens the commit inspector: metadata, full message, changed files with numstat, and the selected file's patch in the same diff view.
- Actions: checkout branch at commit, create branch/tag here, cherry-pick, revert, reset (soft/mixed/hard menu, hard requires typing the SHA), copy SHA, diff commit against worktree, filter history by author/message/path (`git log --author/--grep/-- <path>`).

Reference frames for these surfaces live in `docs/design/` (`screenshot_20261110_0952*.png`). They are layout references — lanes, ref pills, badges, density — not pixel targets.

### 5. Branches / remotes / tags / stash

- Three sections in one place (local, remotes, tags) with upstream tracking words (`↑2 ↓3`, `gone`, `not published`).
- Branch: checkout (with dirty-tree check), create, rename, delete (typed confirm; force for unmerged), set upstream, merge/rebase into current with conflict handoff.
- Remote: add, rename, set-url, remove; fetch, push, pull, publish branch; push options for tags, prune, `--force-with-lease` (typed confirm).
- Tag: create lightweight/annotated (message editor), delete local/remote.
- Stash: create with staged/unstaged/untracked scope, apply, pop, drop (typed), peek diff.

### 6. Merge / conflict resolver

- Operation banner derived from `MERGE_HEAD`, `rebase-merge`/`rebase-apply`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`: operation name, source ref, unresolved-file count, and `Continue` / `Abort` actions that refuse while unmerged files remain.
- 3-pane editor when width ≥ 160: **incoming (theirs) │ current (ours) │ result**, with `b` toggling base; below that, a tabbed single pane cycled with `[`/`]`.
- Conflict blocks are addressable units: `o` ours, `t` theirs, `b` both, `x` neither, `r` base; `v` enters fine merge where individual ours/base/theirs lines are included or excluded and interleaved (`Alt+j/k` moves a line within the order).
- Result pane is editable (insert, delete line, undo/redo); `s` saves to the worktree preserving the file's line endings, `m` runs `git add`, `e` hands off to `$EDITOR` and reloads on return.
- Continue runs the operation with `-c core.editor=true` and `-c sequence.editor=true` so it never blocks on an editor; abort offers `--abort` and, for rebase, `--quit`.

### 7. Sync jobs and passthrough

- Fetch/pull/push run in background threads, parse `stderr` progress (`Receiving objects: 42%`), render it in the status bar, cancellable.
- Credentials: background jobs run with `GIT_TERMINAL_PROMPT=0`; on an auth error the UI offers `p` → TUI suspends (leaves alt screen, restores cooked mode), reruns the command attached to the real tty so git can prompt, then resumes and reloads.

## Architecture

```
git-diff/
  Cargo.toml                 ratatui 0.30, crossterm 0.29, clap 4, similar 2,
                             notify 8, serde 1, toml 1, unicode-width 0.2,
                             unicode-segmentation 1, syntect 5, two-face 0.5
  src/
    main.rs                  CLI, repo discovery, terminal guard, panic hook
    cli.rs                   args: [PATH], --repo, --frame, --keys, --layout,
                             --theme, --color, --no-syntax, --init, --clone, --version
    app.rs                   App state machine, focus/overlay stack, key routing
    term/{mod,input,theme}.rs alt-screen+raw guard, suspend/resume, key decode, palettes
    git/
      exec.rs                run(argv: &[OsStr], RunOpts) -> Result<Output, GitError>
      repo.rs                discovery, operation state, branch/upstream
      status.rs              parse_status_v2(bytes) -> StatusSnapshot
      diff.rs                parse_unified(bytes) -> Vec<FileDiff>
      patch.rs               build_partial_patch(file, selection, mode) -> Vec<u8>
      log.rs                 parse_log_page(bytes) -> (Vec<CommitMeta>, Vec<CommitStat>)
      graph.rs               layout(&[CommitMeta]) -> GraphLayout
      refs.rs  stash.rs  merge.rs  sync.rs  watch.rs
    model/{repo,session,jobs}.rs  snapshots, per-surface cursors, job registry
    ui/
      layout.rs  worktree.rs  diff_view.rs  graph_view.rs  commit_view.rs
      merge_view.rs  panels/  overlay.rs  widgets/  text.rs
    diff/{word.rs, align.rs}  intra-line emphasis, row pairing
  tests/{frames/, cli.rs, git_integration.rs, parsers.rs}
  packaging/arch/PKGBUILD        source build: makedepends rust+cargo, depends git
  packaging/aur/git-diff-bin/    prebuilt musl binary package, no toolchain for the user
  .github/workflows/release.yml  musl release build inside the dev image, with an ldd gate
  Dockerfile                 dev/CI build + test stages (not shipped; the release is a plain binary)
  .dockerignore              target/, .git/, docs/, *.png
  docs/design/               reference screenshots (layout reference, not a pixel target)
```

Core types (the contracts everything else depends on):

```rust
struct RepoState {
    root: PathBuf, git_dir: PathBuf,
    branch: BranchState,     // name, upstream, ahead, behind, unborn, detached
    operation: Operation,    // None | Merge | Rebase | CherryPick | Revert
    files: Vec<StatusEntry>, conflicts: Vec<PathBuf>,
    generation: u64,         // stale snapshot rejection
}

struct FileDiff { old_path: PathBuf, new_path: PathBuf, kind: FileKind,
                  hunks: Vec<Hunk>, binary: bool, language: Option<String> }
struct Hunk { old_start: u32, old_len: u32, new_start: u32, new_len: u32,
              header: String, lines: Vec<DiffLine> }
struct DiffLine { kind: LineKind, text: String, old_no: Option<u32>, new_no: Option<u32> }

fn build_partial_patch(file: &FileDiff, sel: &HunkSelection, mode: ApplyMode) -> Vec<u8>;
fn layout(commits: &[CommitMeta]) -> GraphLayout;  // rows carry lane masks
fn emphasize(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>);
fn load_conflict(path: &Path) -> ConflictFile;     // base/ours/theirs/regions
```

Threading: main thread owns rendering and input only; workers communicate via `Request`/`Response` enums. Reads are coalesced by generation (a newer request drops the older response); writes are strictly serialized so two `git apply` calls never race the index. A `notify` watcher on the worktree plus `.git/{index,HEAD,refs,logs}` with a 200 ms debounce and a 2 s polling fallback refreshes state after external edits.

## Git command contract

| Purpose | Command |
|---|---|
| Discovery | `git rev-parse --show-toplevel --git-dir --is-inside-work-tree` |
| Status | `git status --porcelain=v2 --branch -z --untracked-files=all` |
| Unstaged diff | `git diff --no-color --no-ext-diff -M -U3 -- <path>` |
| Staged diff | `git diff --cached --no-color --no-ext-diff -M -U3 -- <path>` |
| Stage lines/hunk | `git apply --cached --recount --whitespace=nowarn -` (after `--check`) |
| Unstage lines | same patch from `--cached` diff, applied with `-R --cached` |
| Discard lines | unstaged patch applied to worktree with `-R` |
| Commit | `git commit -F -` (message on stdin; never `-m` quoting) |
| History | `git log --topo-order --parents --date-order --max-count=N --skip=M --format=%x1e%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%D --numstat` |
| Refs | `git for-each-ref --format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream)%00%(upstream:track) refs/heads refs/remotes refs/tags` |
| Conflict sides | `git show :1:<path>` / `:2:` / `:3:` |
| Merge markers | `git merge-file -p --diff3 <ours> <base> <theirs>` |
| Continue/abort | `git -c core.editor=true <op> --continue` / `--abort` |

Invariants: no shell interpolation anywhere (argv only); every path passed after `--`; `GIT_OPTIONAL_LOCKS=0` for read commands; `LC_ALL=C` for machine parsing; timeouts on reads (10 s) with cancellation on writes.

## Testing and verification

- **Parsers** (unit, fixture-driven): porcelain v2 with renames, submodules, unmerged codes, non-UTF-8 paths; unified diff with binary, mode-only, no-newline, quoted paths, CRLF.
- **Patch builder** (property test): generate a file, a random line selection, apply the produced patch with `git apply --check`, assert the index equals the expected subset. This is the highest-risk code and gets the most coverage.
- **Graph** (unit): DAG fixtures (linear, merge, octopus, criss-cross) assert lane counts, parent edges, and that no lane is assigned twice per row.
- **Conflict model** (unit + integration): parse diff3 markers, accept ours/theirs/both/base, write result, assert `git diff --check` clean and `git add` succeeds.
- **Integration** (`tempfile::TempDir` + real `git`): stage/unstage/discard/commit/amend, merge → resolve → continue, rebase → abort, stash pop, branch delete, fetch/push against a local bare remote (`file://`) so no network is needed.
- **UI snapshots**: ratatui `TestBackend` frames at 40×12, 80×24, 120×40, 200×50, committed under `tests/frames/`, regenerated with `UPDATE_FRAMES=1`. `git-diff --frame --keys "…"` renders one deterministic frame without a pty, so the same scenarios run in CI.
- **Container parity**: `cargo test`, the `--frame` snapshots and the `file://`-remote integration tests all run in the image (`docker build --target test .`); nothing in `tests/frames/` is generated on the host, so a green suite means green in the same image CI and contributors run.
- **Budgets** (asserted in a bench test, not a wall-clock gate in CI): 100k-line file first paint < 250 ms and < 16 ms/frame while scrolling; 5k-file status < 200 ms; 200-commit page < 300 ms.
- **Acceptance for v1**: on a real 5k-file monorepo, open → see both groups, stage one hunk, unstage one line, commit, open the graph, check out a branch, resolve a conflicted merge end-to-end, push to a local bare remote — all without leaving the TUI and without a terminal left in a broken state after any failure.

## Development environment (Docker — dev only)

Builds and tests run inside one pinned image; Docker is a **contributor and CI** concern, not a deployment one. The `git` inside the image is the `git` the binary shells out to during tests, so its version is part of the test contract rather than "whatever is on `PATH`".

```dockerfile
# Dockerfile — development and CI only; nothing here is shipped
FROM rust:1.88-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
      git build-essential pkg-config libonig-dev ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
RUN [ -f Cargo.lock ] || cargo generate-lockfile     # bootstrap only; the lock is committed after the first build
RUN mkdir -p src && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked          # compile dependencies once, cached
COPY . .
RUN touch src/main.rs && cargo build --release --locked

FROM build AS test
RUN git config --system user.name 'git-diff tests' \
    && git config --system user.email 'tests@localhost' \
    && cargo test --locked --no-fail-fast
```

`Cargo.lock` is committed from M0 onward. Until the first image build produces it there is nothing to commit — that is why the `COPY` accepts a missing lock and the `[ -f Cargo.lock ]` line generates one; after the first build, copy it out and commit it, and `--locked` is the contract from then on. The dummy-`main.rs` step keeps dependency compilation cached across source edits. There is deliberately **no runtime stage**: nothing is distributed as an image, and the `build` stage is itself runnable for manual smoke tests.

Image contract:

- **The target repo is mounted, never baked in**: `-v "$PWD":/repo -w /repo`.
- **Never run as root against a mounted repo** — `--user "$(id -u):$(id -g)"` — or `.git` and the index end up root-owned. That combination trips `dubious ownership`, so pass `-e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=safe.directory -e GIT_CONFIG_VALUE_0=/repo` instead of writing a global config into the image.
- **Interactive TUI** needs `-it -e TERM -e COLORTERM`; `--frame` and the whole test suite need neither, which is what keeps CI headless.
- **Commit identity** for tests is set in the `test` stage, never taken from the host's git config or from `GIT_AUTHOR_*` on the command line.
- **Nothing ships from the image**: release artifacts are the musl-static binaries described in **Distribution** below; the image is only where they are produced. Users need `git` on `PATH` and nothing else.
- **No credential helper, no SSH agent** is mounted by default; auth paths are exercised against `file://` bare remotes only (see §7 and the passthrough risk below).
- **Terminal capability tests** run with `TERM=xterm-256color` and `COLORTERM=truecolor` set explicitly in the `test` stage — `--frame` must not inspect the real pty, or snapshots become host-dependent.
- A `--no-default-features` build (no `syntect`) is built in the same image as a compile-time check, not shipped.
- **The host never gets a toolchain or a build tree**: `CARGO_HOME` and `target/` live in named volumes (`-v git-diff-cargo:/cargo -v git-diff-target:/src/target`), never in a bind mount of `~/.cargo` or the repo. Uninstalling Rust is not a step anyone has to remember.
- **Artifacts leave the image by `docker cp`,** so the host receives one file and nothing else.

Commands for the human to run (the agent does not execute build or container commands):

```sh
docker build -t git-diff:dev .
docker build --target test -t git-diff:test .            # runs cargo test in-image
docker run --rm -it --user "$(id -u):$(id -g)" -e TERM -e COLORTERM \
  -e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=safe.directory \
  -e GIT_CONFIG_VALUE_0=/repo \
  -v git-diff-cargo:/cargo -v git-diff-target:/src/target \
  -v "$PWD":/repo -w /repo git-diff:dev /src/target/release/git-diff
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD":/repo -w /repo \
  git-diff:dev /src/target/release/git-diff --frame --keys "j,j,l"   # one frame, no pty

# take the binary out without installing anything on the host
cid=$(docker create git-diff:dev) \
  && docker cp "$cid":/src/target/release/git-diff ./git-diff \
  && docker rm "$cid" && install -Dm755 ./git-diff ~/.local/bin/git-diff
```

The image is a reproducibility contract, **not** a security or deployment sandbox: the mounted repo is writable by design, the binary runs the user's own git hooks, and end users run the binary directly on their machine.

## Distribution

Three separate questions, routinely conflated: **where code is compiled**, **what the user installs**, and **what the user needs at runtime** (`git`, nothing else).

| Path | Compiles where | Rust on the user's machine |
|---|---|---|
| Contributor loop | dev image | never |
| `yay -S git-diff-bin` (AUR, prebuilt) | release CI, inside the dev image | never |
| `yay -S git-diff` (AUR, source) | the user's machine | yes, temporarily — that is what a source package is |
| Direct download of the release asset | release CI | never |
| `cargo install --path .` | the user's machine | yes |

### Release artifacts

- `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, built in the `build` stage of the dev image (`musl-tools` + `rustup target add` there), so the output needs **no glibc and no Oniguruma** — `syntect`'s bundled Oniguruma is compiled in.
- The release job asserts `ldd <binary>` reports *"not a dynamic executable"*. A dynamically linked artifact fails the release instead of shipping quietly — this is also what decides whether `oniguruma` becomes a package dependency.
- Each asset is published with a `sha256sum`, and the install line is a single `install -Dm755 git-diff ~/.local/bin/git-diff`.
- The binary built in `rust:1.88-bookworm` also runs natively on Arch (bookworm ships glibc 2.36, Arch is newer), but musl-static is the shipped default precisely so nobody has to reason about that.

### AUR packaging (`packaging/`)

- **`git-diff`** — source PKGBUILD: `depends=('git')`, `makedepends=('rust' 'cargo')`. Rust is compile-time only and linked statically into the binary, so removing it cannot break the installed app (`yay -Yc`, or `pacman -Rns $(pacman -Qtdq)`; note that `yay -S --cleanafter` does *not* remove the orphaned toolchain). This path installs Rust on the user's machine by definition — it is the deliberate, opt-in route.
- **`git-diff-bin`** — downloads the musl asset: `depends=('git')`, no `makedepends`, no compile, ~9 MB. This is the package for "install with yay and run".
- `oniguruma` is a dependency in **neither** package while `onig_sys` bundles statically; if the `ldd` gate shows a dynamic link, it is promoted to `depends` in the same commit.
- Neither package contains or requires Docker.

## Milestones

| # | Deliverable | Done when |
|---|---|---|
| M0 | Scaffold: crate, terminal guard, event loop, config, repo discovery, status list, `Dockerfile` + test stage | `docker build .` and `docker build --target test .` succeed; `--frame` shows a correct file list for a mounted repo; snapshots pass |
| M1 | Diff viewer: parse, stacked, syntax, hunk nav, search, split + aligned, word emphasis | All three layouts on a 50k-line file within budget |
| M2 | Staging + commit: tree, multi-select, hunk/line stage/unstage/discard, composer, watcher, job log | Property tests pass; external edits refresh without losing the cursor |
| M3 | History + graph: paging, lanes, refs, stats, inspector, commit actions | Graph matches parent topology on criss-cross fixtures |
| M4 | Branches/remotes/tags/stash + sync jobs + TTY passthrough | Full local-bare-remote push/pull cycle |
| M5 | Conflict resolver: banner, 3-pane, block accept, fine merge, continue/abort | Merge and rebase conflict scenarios pass end-to-end |
| M6 | Hardening: perf, error taxonomy, help, packaging, README, man page, release pipeline | Release binary < 9 MB, clippy clean, snapshot suite green in-image, bare-host `cargo build --release` + `PKGBUILD` build both succeed (packagers do not have our image), and `release.yml` publishes checksummed x86_64/aarch64 musl binaries whose `ldd` proves no dynamic deps |

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| Partial-staging patch is subtly wrong | `git apply --check` before every apply; on rejection fall back to whole-hunk with an explicit message and the raw error in `F2` |
| Credential prompt hangs the TUI | `GIT_TERMINAL_PROMPT=0` + suspend-and-passthrough on demand |
| Watcher storm in huge repos | Watch worktree non-recursively, `.git` selectively, debounce 200 ms, ignore `objects/`, poll fallback |
| Lane explosion on octopus merges | Cap at 16 lanes with a `»N` overflow marker; selection still works |
| Terminal capability variance | Detect truecolor/256/16 from `TERM`+`COLORTERM`, honor `NO_COLOR`, `--color` override; meaning never color-only |
| Non-UTF-8 content/paths | `OsStr` end-to-end, lossy display only at render |
| Panic leaves a broken terminal | `panic::set_hook` + RAII guard restores cooked mode and leaves the alt screen |

## Assumptions and defaults

- Linux only, x86_64 and aarch64. For users the requirement is the release binary plus `git` ≥ 2.30 on `PATH` — no Rust, no Docker, no Oniguruma, no C toolchain. Static musl builds are the default artifact.
- Contributors and CI build and test inside the pinned image (Rust 1.88+ edition 2024, `git`, Oniguruma headers); release binaries come out of that same image. Docker is a contributor/CI concern, not a deployment one.
- The source PKGBUILD is the one path that puts a toolchain on a user's machine, temporarily and by their explicit choice; the binary package, the downloaded artifact and the dev loop never do.
- The container is not a security sandbox — the repo mount is writable and the user's hooks run unmodified.
- Binary and crate name `git-diff`; usage `git-diff [PATH]`, plus `--repo`, `--init`, `--clone`.
- Syntax highlighting on by default via `syntect`; `--no-syntax` and a `syntax`-less build are supported.
- Config `~/.config/git-diff/config.toml`; state (recent repos, last layout/theme) `~/.local/state/git-diff/state.toml`; both written atomically, both optional.
- Excluded from v1 (not part of VS Code's own SCM surface): linked worktrees, submodules, Git LFS, reflog, interactive-rebase todo editor, image diff preview, GitHub/GitLab API integration, signing UI, Windows/macOS.
- Destructive actions always require confirmation; hard reset, untracked delete, stash drop and force-push require a typed token.
