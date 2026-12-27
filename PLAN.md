# git-diff — a VS Code-style Git SCM, as a single-binary terminal app

## Summary

Greenfield Rust project in `/home/admin/Projects/git-diff`. One static binary, one git CLI subprocess dependency, no server, no browser, no libgit2. It reproduces the **functionality and overall layout** of VS Code's Source Control workflow — staged/unstaged lists, per-file diffs with intra-line emphasis, a multi-lane commit graph, branch/remote/stash panels, and a 3-pane conflict resolver — not VS Code's pixel design.

Locked by the answers so far: **full SCM surface**, **standalone repo browser** (`git-diff [path]`), **Rust TUI** (chosen because you asked which is more robust/lightweight and said fidelity is not required), **host toolchain for development, CI for release artifacts** — the shipped artifact is a plain binary and nothing is containerised.

The changes pane has four selectable worktree structures — `classic`, `section-rail`, `horizontal-band` and `stacked-workbench` — shipped as one setting in the existing F1 popup rather than a separate switcher. Only the body of the changes place is rearranged. The chrome is a second setting in the same popup: `crumb` (the default) keeps place navigation in the header beside the repo, `ledger` moves it to its own footer line, and `keys` draws it as keycaps. The HTML files in `docs/redesigns/` specify the structures and those in `docs/redesigns/chrome/` specify the chrome; neither is shipped.

## Research → decisions

| Question | Decision | Why |
|---|---|---|
| Git backend | Shell out to system `git` | Exact semantics for filters, `core.autocrlf`, sparse checkout, submodules, hooks, credentials. No libgit2, no C toolchain for a vendored git. Cost: ~5–15 ms per spawn, mitigated by batching + background threads. At runtime we use the user's `git`; in CI the image's `git` is the pinned test target. |
| Async model | `std` threads + `mpsc`, no tokio | One read thread, one serialized write thread, one watcher, N sync jobs. No async runtime to debug, no executor starvation under a 16 ms frame budget. |
| Diff source | `git diff` output, parsed; never our own file comparison | Guarantees the patch we display is the patch we can apply for hunk/line staging. |
| Intra-line emphasis | Character-level `similar::TextDiff::from_chars` on paired ± lines, then each region snapped outward to token boundaries | Implemented as measured rather than as first planned: `from_words` first then a char refine is two passes for the same result on the lines people actually edit, while snapping char regions to `[A-Za-z0-9_]`/`-`/`.` boundaries keeps the underline readable. Bounded by 4096 chars per side, 16 regions per line, and 2 000 changed pairs per file (below that, emphasis is skipped and the header says so) — a whole-file rewrite would otherwise pay a character diff per line for nothing. |
| Pane focus + motions | Panes wherever there are two: the Changes list and patch, and the history commit list and inspector (`Focus::{Worktree,Diff,Inspector}`, `Tab`/`Shift+Tab` hands the keys over). The pane that has them is marked with a blue block in its one-line strip (each pane opens with one: `files`, or the patch's breadcrumb) and a bright title, plus a heavy divider rule while the list has them — the divider alone was too subtle on a wide screen, and the strip gives the sidebar a title it never had. `z` zooms the pane that has them to the full body and folds the one beside it away (`z` again restores the split) — resizing is always an explicit keystroke, never a side effect of focus or of opening a diff. Motions follow helix where they could: `gg`/`ge` for the ends (`G` still works), `Ctrl+F`/`Ctrl+B` for a page, `Ctrl+D`/`Ctrl+U` for half. | The keys already came from vim/helix habit; the missing half was knowing *which* pane owns them — lazygit's answer, a visible focused panel, is one glyph in a title strip plus one border weight here rather than a box around a full-width pane. `g` is a prefix (helix's model), so a lone `g` waits for its second key instead of jumping. Paging moves the cursor and the view together; moving the cursor alone scrolls nothing once the target row is already on screen. |
| Worktree structure | One `structure` setting (classic / section-rail / horizontal-band / stacked-workbench) dispatches only the changes body; flat/tree stays orthogonal; per-pane scroll and hit maps live on `App`, the cursor stays one index into `app.rows` | Settings behaviour, diff renderer and palette are frozen, so a new structure must only change which `Rect` the existing renderers get and which slice of rows they see. Keeping one cursor means staging, marks, group actions and rename keep working unchanged, and `classic` stays the default for existing configs. |
| Chrome | One `chrome` setting (crumb / ledger / keys) keeps navigation in the header by default; `ledger` puts it on a second footer line | The place keys are unchanged, so navigation still works in all three styles; the manifest is drawn from the same place and count data the header used before, so no new repository query is introduced. |
| 3-way merge | `git merge-file -p --diff3` produces canonical markers; we parse regions | No merge-algorithm crate, and the output matches what `git` itself will accept. |
| Graph lanes | Compute lanes from `git log --parents --topo-order` metadata | `git log --graph` ASCII art is not a contract; lane data must drive selection, refs, and scrolling. |
| Partial staging | Rebuild the selected lines into a patch and let `git apply --cached` decide, with `--check` first | `git add -p` is interactive by design and cannot be driven from a TUI; owning the line-diff would mean re-implementing rename detection and CRLF handling that git already does correctly. The risk is concentrated in one pure function (`diff/patch.rs`) and covered by property tests instead of scattered through the UI. The rebuilt patch echoes what the diff said about the file rather than assuming it: `new file mode 100755` for an executable, C-quoted paths kept quoted, and the trailing context `git apply` insists on. |
| Destructive actions | A discard is always a `y`/`n` prompt, one file or a batch. A delete of untracked files is typed. | The row under the cursor already names the file, so typing the path back is friction without information; a `y` is as deliberate as a second keypress and reads as an answer. A batch of discards is the same question, because `u` keeps a copy of everything the discard removes — the typed proof is left for `D`, which leaves no copy anywhere. |
| Writes | One FIFO worker thread, cancellable while queued, then a refresh | Concurrent `git add`/`git commit` on one index is how indexes get corrupted; serialising them means the log is also a truthful history. The queue is cancellable only before the worker starts, because a half-applied patch cannot be un-issued. |
| Editor handoff | `e` runs `$GIT_DIFF_EDITOR`/`$EDITOR`/`$VISUAL`/`hx` with the file and the line under the cursor, launched **beside** the app by default and inherited into the terminal only when `GIT_DIFF_EDITOR_SUSPEND` asks for it | The app replaces the Source Control pane, not the editor; on a tiling window manager the editor gets its own tile and the watcher refreshes the list on save, while a laptop with one terminal still has the suspend path. Argument shape is chosen from the editor's name (`hx file:12`, `vim +12 file`, `code --goto file:12`, bare path otherwise) and a launcher prefix is preserved, because `alacritty -e hx` is how the editor is actually started. |
| Syntax highlighting | `syntect` + `two-face`, behind a default `syntax` feature, computed **lazily for the rows on screen**, with a per-side `ParseState` snapshotted every 200 lines | Broad language coverage from one dependency; `--no-default-features` gives a ~1.7 MB lighter build that still works. Both alternatives were tried and measured: a whole-file pass costs ~45 µs per line (2.3 s for 50 000 lines, so it was capped at 2 000 and big diffs lost their colours), while a per-line stateless pass gets multi-line constructs wrong. Lazy + resumable keeps colour everywhere and costs one line of parsing per newly visible row. Each side is parsed as the real pre- or post-image: worktree diffs already use `-U100000`, while history and stash patches get a second full-context fetch, because hunk lines are not a file and a comment opened on a deleted line must not colour the new side. A jump further than 2 000 lines restarts the parser at the target and leaves the next 200 lines uncoloured rather than guessing scopes from a fresh state (2 ms instead of 4.5 s on a 100 000-line file). Colours come from an embedded Dark+ `.tmTheme` parsed by syntect, so scope specificity is the theme engine's job; the light palette keeps InspiredGitHub. |
| CLI parsing | `clap` derive | ~200 KB of binary for correct `--`/`=`/repeated-flag handling; hand-rolled parsing is a bug farm. |
| Storage | git itself owns all repo state; only config/state files are ours, written atomically | Nothing we invent on disk can corrupt a repository. |
| Build & test environment | Distro toolchain on the host (`cargo check`/`test`/`clippy`/`fmt`); `ubuntu-latest` + rustup in CI | Fast iteration is the whole reason this is a TUI project; a container adds seconds to every edit. CI reproduces the checks from scratch, so drift shows up as a red build rather than as a mystery on someone else's machine. |
| CI | `ci.yml` (test, clippy, fmt) + `release.yml` (musl binaries, `ldd` gate) | Goldens are generated explicitly and committed, so CI compares against the same bytes the contributor reviewed; release binaries need musl, which the distro toolchain does not ship. |

Dependency budget (approximate, release + LTO + strip): ratatui, crossterm, clap, similar, notify, serde, toml, unicode-width, unicode-segmentation, syntect/two-face → **6–9 MB binary, ~25–45 MB RSS**.

## Behavior specification

### 1. Places (top-level surfaces)

`1` Changes · `2` History · `3` Branches/Remotes/Tags · `4` Stash · `5` Merge. `Tab` cycles panes inside a place, `F1` opens the settings (layout, diff layout, colour depth, dark/light palette, syntax, watch), `?`/`F2` shows only the keys valid in the current surface, `F3` opens the command log, `F4` the files hidden from `status`, `Esc` walks back one level, `q` quits (blocked with a confirm while a write job runs).

### 2. Changes (Source Control)

- Groups in VS Code's order: **Staged Changes**, **Changes**, **Untracked**, **Conflicts**, with counts and per-group stage/unstage/discard.
- Tree or flat list (`t` toggles, `--layout tree` starts in it). The tree groups every section by directory: a directory row folds with `enter` and counts what it hides, and staging, discarding or marking it applies to every file beneath — the reason to group them at all. Files show their leaf name and are indented under their folder; the flat list keeps the whole path, because that is what makes a rename readable.
- Per file: status letter, rename source, conflict marker. Churn counts, the LFS flag, `$EDITOR` hand-off (`e`), copy path (`y`) or whole file patch (`Y`), `.gitignore` append (`i`), `H`/`W` to hide a file from `status` with the `F4` list to bring it back, `R`/`D` to rename or delete, `B` to blame it (then `y` copies the selected line's commit id, `Enter` opens that commit in the History inspector, and `L` opens the file's history), `L` for that file's history, open editor tabs cycle with `]t`/`[t`, and section-wide stage/discard (`S`/`X`, resolved from the cursor's group).
- A discarded file is not gone for good within the session: `u` puts back the patch and the untracked bytes captured before the discard, up to 8 MiB.
- Actions: stage, unstage, discard (a single file asks `y`/`n`; a batch of untracked files asks for the word `discard`). An unmerged row is refused by stage and discard rather than silently staged with its conflict markers still in place; `Enter` on one opens the conflict resolver instead of a diff.
- Multi-select with `m`, range select with `Shift+j/k`; bulk stage/unstage/discard.
- Sideways scrolling: `>`/`<` (and `l`/`→`), `Shift+H`/`Shift+L` for half a screen, `0` for the first column, plus horizontal wheel and `Shift`+wheel. The model carries its widest line (`Model::width`, display columns with tabs as four) so the pan clamps where the text ends instead of drifting into blank space; in split view each side clamps to its own line, so a short line never slides out of its column. The pane header prints `col N` once the left edge leaves column zero. `Shift` is the one-size-up step of a pane: `Shift+J`/`Shift+K` are half a page down and up, in the patch, the inspector, the peek, history, branches and stash — everywhere except the worktree list, where `J`/`K` extend the marks.
- `/` narrows the file list by path — every whitespace-separated word must appear in the path (or a rename's old path), case-insensitively, and a `!word` token excludes paths containing that word; the header counts the survivors, `Enter` keeps the filter, `Esc` clears it, and staging, marks and discard then act on what is left. A pattern that hides everything says so and closes the stale patch.
- Commit composer: subject + body, `Ctrl+Enter` commits, `a` amend (prefilled with the last message), `Ctrl+R` picks a recent commit message, `Ctrl+U` clears the field, `Ctrl+W` deletes the previous word, `Ctrl+Z` soft-undo last commit (`git reset --soft HEAD~1`, confirmed), `Ctrl+Y` redoes that undo only while HEAD and the index still match, signoff toggle. A commit that git rejects (hook, identity, locked index) keeps the draft on screen instead of throwing it away.
- Every write is queued FIFO on one worker thread, cancellable with `Ctrl+K` while still queued (a half-applied patch cannot be un-issued), and followed by a refresh; the sidebar never goes blank while git runs — it keeps the last snapshot and shows a running job in the header. `F3` opens the log: what ran, what failed, and git's own error text.
- The repository is watched, so a change made outside the TUI refreshes the list and an open diff keeps its cursor, search query and line selection. If the watch cannot be established (inotify limits on a huge worktree) the header says so and `r` refreshes by hand — auto-refresh is never silently absent.
- `q` waits for a running write (a child git killed mid-`apply` is how an index ends up half-written) and `Ctrl+C` is the deliberate escape hatch; inside the composer `Ctrl+C` only drops the draft.

### 3. Diff viewer

- The diff pane copies the VS Code diff editor, because that is the shape people already know: the whole file, no `@@` hunk headers, two modes cycled with `|`, side by side by default (the choice persists in the settings file — see the Settings row): **split** (the *Side by Side* mode VS Code opens) and **inline** (the *Inline View* mode). The file list never leaves the screen — it is how the next file is chosen — but it narrows to a reading column while a diff is open, so both panes get roughly the editor's share of the width, split evenly. Both ask git for the entire file (`-U100000`), so unchanged lines sit at their real numbers instead of being folded away.
- Each pane is drawn like the editor: `number` immediately followed by the sign (`3-`, `3+`), an unwrapped gutter, the text area washed edge to edge, the words that actually changed washed harder, and an overview ruler tick down the right edge. Unchanged rows are not washed. A line with no counterpart leaves the other pane blank rather than inventing a number. The four washes are VS Code's own `inserted/removedLineBackground` and `inserted/removedTextBackground` composited over `#1E1E1E`, sampled from `docs/design/screenshot_20261110_095403.png`.
- Inline and split share one vertical scroll offset and one horizontal pan offset.
- `n`/`p` jump change blocks, `/` searches with match stepping, `g`/`G` jump file ends, `Ctrl+U/D` half-page.
- Line mode `v`: `▸` cursor + `▪` range; `Space` stages (or unstages) exactly that range, `d d` discards it.
- Gutter actions on the hunk under the cursor: stage hunk, unstage hunk, discard hunk, revert hunk (all confirmed where destructive).
- Large input guards: > 2 MB or > 200k lines renders a truncated view with an explicit notice instead of hanging.
- Split view collapses to one full-width column when a patch only touches one side — a new file, which VS Code shows as a single editor rather than a diff against nothing, and a deleted one for the same reason. It is worth ~60 columns on a 120-column terminal. The model records it as `Model.single: Option<Pane>` so the renderer never guesses.
- The diff pane follows the cursor. Selection changes queue a read that fires once the cursor has rested for 120 ms (one `git diff`, not one per row of a held key), and the read never takes focus — `j` keeps walking files while the pane updates. A directory keeps the last file on screen, like the editor. Untracked files are diffed against `/dev/null` with `git diff --no-index` (exit code 1 means "they differ", i.e. success here), so an untracked file previews its contents instead of an apology. `]f`/`[f` step changed files in Changes, an inspector and a stash peek; `U` copies the hunk under the cursor and `N` walks backward through search matches.
- Degradation is explicit, never silent: a patch too large for emphasis simply draws plain lines, `--no-syntax` says so in the header, and a deep jump leaves the lines it cannot scope in the caller's diff wash rather than colouring them from a guessed state. Every limit is measured, not guessed (`cargo test --release --test perf -- --ignored`).

### 4. History + graph

- Full-width graph pane, as in the screenshot: lanes, ref pills (`HEAD`, `main`, `origin/main`, `v1.2.0`), author badge (deterministic colored initials circle replacing the avatar photo), relative + absolute date, short SHA, per-commit `+x −y`.
- Paged loading (`--max-count=200`), incremental on scroll; selection never loses the cursor across refresh.
- `Enter` opens the commit inspector: metadata, full message, changed files with numstat, and the selected file's patch in the same diff view.
- Actions: checkout branch at commit, create branch/tag here (including annotated tags with a message), cherry-pick, revert, reset (soft/mixed/hard menu, hard requires typing the SHA), copy SHA, diff commit against worktree, filter history by author/message/path (`git log --author/--grep/-- <path>`, plus `A` to take the selected commit's author without a prompt). `L` in Changes, the inspector or blame opens History already filtered to the selected file; the reflog overlay can branch at or check out an entry.
- Dates are drawn from the commit timestamp, not from "now": `7 years ago` is computed against the wall clock at draw time, the absolute date beside it never changes. Author badges are initials in a colour derived from the email, so the same person keeps the same colour between runs.
- A cherry-pick or revert that conflicts leaves the repository mid-operation; the header shows the operation and the footer says how to continue or abort. The pane never pretends the action failed cleanly.

Reference frames for these surfaces live in `docs/design/` (`screenshot_20261110_0952*.png`). They are layout references — lanes, ref pills, badges, density — not pixel targets.

### 5. Branches / remotes / tags / stash

- Three sections in one place (local, remotes, tags), cycled with `tab`, with upstream tracking words (`↑2 ↓3`, `gone`, `not published`). The checked-out branch is pinned to the top of the local list, because it is the row a user looks for first and git refuses to delete it anyway.
- `/` narrows a section by name (case-insensitive substring on the branch, remote or tag name), `Enter` keeps it, `Esc` clears it before the place is left, and entering the place starts it whole. The rows are the filtered list while the cursor still counts rows, so `raw_index` maps a row back to its ref.
- Branch: checkout (with a dirty-tree check that names the files in the way), create, rename, delete (typed confirm; `-D` when the branch is ahead of its upstream), set upstream on `U` (empty answer clears it), merge/rebase into current with conflict handoff. `y` copies the selected branch, remote or tag name. Enter on a tag checks out its peeled commit detached. Deleting a tag is undoable with `u`, recreating the tag with its annotation. In the remotes section, `f`, `P`, `l` and `p` act on the selected remote (`l` names its branch too). `u` undoes the last delete: the oid is captured before `git branch -d`, and `git branch <name> <oid>` is the whole restore — no confirmation, because an undo that asks a question is not an undo.
- Remote: add (name, then url), rename, set-url, remove (typed); fetch, push, pull, publish branch; push options for tags, prune, `--force-with-lease` (typed confirm).
- Tag: create lightweight at the selected commit (or annotated with `T`/`N`, collecting name then message), delete, push to a remote. Annotated tags are created by `git tag -a -F -` and need a tagger identity, which the fixture sets.
- Branch comparison: `C` on a branch, remote branch or tag shows its changes since the merge base with HEAD (`git diff HEAD...<ref>`) in the range-patch overlay.
- Stash: create with a scope menu (`s` staged, `t` tracked, `u` untracked too; `m` prompts a message for the chosen scope), create a named stash with the remembered scope (`m`), branch from a stash (`b`), apply, pop, drop (typed), `u` to put a dropped stash back (`git stash store` re-adds the commit at the top with the message it had, since dropping moves no object), `/` filters the stack by message, peek, copy the reference with `y` and the patch with `P` (`y`/`Y` in the peek copy the file patch/path, `U` copies the current hunk). The peek is a two-pane view of the stash's own diff, parsed with the same parser as every other patch, and it passes `--include-untracked` so a stash made with `-u` shows the files it is holding.

### 6. Merge / conflict resolver

- Operation banner derived from `MERGE_HEAD`, `rebase-merge`/`rebase-apply`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`: operation name, source ref, unresolved-file count, and `Continue` / `Abort` actions that refuse while unmerged files remain.
- Three columns: **ours (HEAD) │ base │ theirs**, in merge order; under a hundred columns the base folds away and the two sides share the screen. Every column shows the same conflict blocks with three lines of shared context above each, so the block can be placed in the function around it; the block under the cursor is painted, the rest stay dim but readable, and the panes scroll to keep it in view. A missing side says so ("no such file on this side") instead of drawing a blank.
- git writes two-way markers by default (`<<<<<<<` / `=======`) with no common ancestor, so a middle column would be empty for the most ordinary merge there is. The base text is therefore rebuilt from the index stages with `git merge-file -p --diff3` (see the command contract) and only the missing base lines are taken from it — ours, theirs and any manual edit stay exactly as they are on disk.
- Conflict blocks are addressable units: `o` ours, `t` theirs, `b` both (ours then theirs), `B` both reversed (theirs then ours), `x` neither, `r` base, `u` undo the decision, `O`/`T` choose ours/theirs for every block at once; `j`/`k`/`g`/`G` move between blocks, `n`/`N` move to the next/previous conflicted file.
- `s` writes the choices to the worktree, preserving the file's detected line endings and a missing trailing newline; `m` saves and stages, which is what clears the unmerged index entries. Saving without staging is deliberate: a user may want to keep reading.
- Continue refuses while the open file still has unresolved blocks, naming the count; abort asks for the same key twice, because the resolution work in the operation is lost. Every verb runs with `-c core.editor=true` and `-c sequence.editor=true`, so nothing can block behind the alternate screen.
- `e` hands the conflicted file to `$EDITOR` for anything finer than a whole side; the resolver reloads from disk when the editor returns.
- `f` opens the fine-merge line picker for the selected block: every line from ours, base and theirs can be picked independently and interleaved (`J`/`K` reorder), stored as an ordered per-line override on the block so `render` stays pure. `E` opens the directly editable result pane once all blocks are decided (`Ctrl+S`/`F5` applies the buffer, `Esc` cancels); a block choice clears the manual override. The block choices, `e`, `s`/`m` and `c`/`a` also resolve a merge or rebase end to end.

### 7. Sync jobs and passthrough

- Fetch/pull/push run in background threads, parse `stderr` progress (`Receiving objects: 42%`), render it in the status bar, cancellable.
- The workspace picker (`Ctrl+O`) lists submodules with their status and runs `git submodule update --init --recursive -- <path>` on `u` or `git submodule sync --recursive -- <path>` on `s` through the write queue.
- Credentials: background jobs run with `GIT_TERMINAL_PROMPT=0`; on an auth error the UI offers `p` → TUI suspends (leaves alt screen, restores cooked mode), reruns the command attached to the real tty so git can prompt, then resumes and reloads.

## Architecture

```
git-diff/
  Cargo.toml                 ratatui 0.30, crossterm 0.29, clap 4, similar 2,
                             notify 8, serde 1, toml 1, unicode-width 0.2,
                             unicode-segmentation 1, syntect 5, two-face 0.5
  src/
    main.rs                  CLI, repo discovery, terminal guard, panic hook
    cli.rs                   args: [PATH], --frame, --json, --keys, --color,
                             --no-syntax, --config, --no-config, --version
    config.rs                the settings file: nine keys, flags win, broken file warns
    app.rs                   App state machine, focus/overlay stack, key routing
    term/{mod,input,theme}.rs alt-screen+raw guard, suspend/resume, key decode, palettes
    git/
      exec.rs                run(argv, stdin) -> Result<Output, GitError>, LC_ALL=C, no shell
      repo.rs                discovery, operation state, branch/upstream, diff
      status.rs              parse_status_v2(bytes) -> Snapshot
      write.rs               stage, unstage, discard, apply_cached/worktree, commit
      watch.rs               notify-backed worktree watcher, Access events filtered
      jobs.rs                FIFO write queue + worker thread, job log
      log.rs                parse_log(bytes) -> [Commit], Repo::log / commit_detail
      stats.rs              per-page +x -y from one --shortstat call, aligned by oid
      actions.rs            checkout, branch, tag, cherry-pick, revert, reset
      refs.rs                for-each-ref parse, branch/remote/tag verbs
      stash.rs               stash list/show/push/apply/pop/drop, scopes
      sync.rs                fetch/pull/push worker threads + tty passthrough
      merge.rs               conflicted paths, index stages, diff3 base, continue/abort
    diff/
      unified.rs             parse(&str) -> FilePatch
      view.rs                rows for inline / split, change blocks, emphasis pairing
      word.rs                character-level emphasis, token-snapped regions
      patch.rs               build(&FilePatch, &[HunkSelection]) -> String
    tree.rs                  directory grouping for the worktree list (pure model)
    editor.rs                  (editor handoff, argument shapes)
  syntax.rs                lazy, resumable per-line highlighting with checkpoints
    history/
      mod.rs                History state: pages, filters, inspector, place wiring
      graph.rs              lane layout from parent lists, one glyph per cell
    merge/mod.rs            conflict markers -> blocks -> choices -> text (pure)
    merge/fine.rs           per-line fine merge picker model
    merge/result.rs         directly editable merged result buffer
    ui/
      layout.rs  worktree.rs  diff.rs  commit.rs  history.rs
      branches.rs  stash.rs  merge.rs   three columns, every block, one cursor
      help.rs                the ? reference, generated from the place you are in
      settings.rs            the , screen: five rows, value column, hint column
  tests/{frames/, cli.rs, parsers.rs, diff.rs, vscode_diff.rs, writes.rs,
         partial_patch.rs, log.rs, history_actions.rs, refs.rs, stash.rs,
         sync.rs, merge.rs, perf.rs}
  docs/git-diff.1                man page (installed by both packages)
  packaging/README.md            release checklist and the two-package rationale
  packaging/arch/PKGBUILD        source build: makedepends rust, depends git
  packaging/aur/git-diff-bin/    prebuilt musl binary package, no toolchain for the user
  .github/workflows/{ci,release}.yml   fmt+clippy+tests; musl artifacts + ldd gate
  .github/workflows/ci.yml       cargo test --locked, clippy -D warnings, fmt --check
  .github/workflows/release.yml  musl release build, ldd gate, sha256 per asset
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
fn parse_conflict(text: &str) -> merge::File;       // blocks, ours/base/theirs, choices
```

Threading: main thread owns rendering and input only; workers communicate via `Request`/`Response` enums. Reads are coalesced by generation (a newer request drops the older response); writes are strictly serialized so two `git apply` calls never race the index. A `notify` watcher on the worktree plus `.git/{index,HEAD,refs,logs}` with a 200 ms debounce and a 2 s polling fallback refreshes state after external edits.

## Git command contract

| Purpose | Command |
|---|---|
| Discovery | `git rev-parse --show-toplevel --absolute-git-dir` |
| Status | `git -c core.fsmonitor=false status --porcelain=v2 --branch -z --untracked-files=all` |
| Unstaged diff | `git diff --no-color --no-ext-diff -M -U3 -- <path>` |
| Staged diff | `git diff --cached --no-color --no-ext-diff -M -U3 -- <path>` |
| Stage paths | `git add -A -- <paths>` (one call per batch) |
| Unstage paths | `git restore --staged -- <paths>`, or `git rm --cached -r --ignore-unmatch --` on an unborn branch |
| Discard tracked | `git restore --worktree -- <paths>` |
| Discard untracked | `std::fs::remove_file` per path — never `remove_dir_all`, so a directory reached through a crafted status entry cannot wipe a subtree |
| Stage lines/hunk | rebuilt patch on stdin to `git apply --cached --whitespace=nowarn`, after the same command with `--check` |
| Unstage lines | the same rebuilt patch with `--cached --reverse` (built from the `--cached` diff), except that a patch about to run backwards keeps an unselected addition as context and drops an unselected deletion — the file it starts from is the one on disk |
| Discard lines | the rebuilt patch with `--reverse` on the worktree, after `--check`, rebuilt for the backwards direction the same way |
| Commit | `git commit --file=- --cleanup=strip` (+`--amend`, `--signoff`); message on stdin, never `-m` quoting |
| Undo commit | `git reset --soft HEAD^`, or `git update-ref -d HEAD` for a root commit — both keep the index, so the work stays staged |
| History | `git log --topo-order --date-order -M --no-color --max-count=N+1 --skip=M --format=%x1e%H%x1f%P%x1f%an%x1f%ae%x1f%at%x1f%s%x1f%b%x1f%D` (+ `--author=`, `--grep=`, `-- <path>`) — one record per commit, `0x1e` before and `0x1f` between fields |
| Commit stats | `git log --no-walk=unsorted --format=%x1e%H --shortstat <oids…>` — one call per page, aligned back to the commits by oid, so a page of 200 rows costs two git processes and not 200 |
| List line counts | `git diff --numstat -z -M` for the index (`--cached`) and for the worktree, once per refresh, parsed into a per-path map; untracked files are counted from the file itself (git has no diff for them), and a directory or section row sums what is inside it |
| List filter | `/` narrows the file list by path; every whitespace-separated word must appear in the path or in a rename's old path, case-insensitively. The header counts the survivors, `Enter` keeps it, `Esc` clears it, and an empty result closes the patch instead of leaving a stale one behind. Staging, marks and discard operate on what the filter left. |
| Commit detail | `git show --numstat -M -z --format=… <oid>`, plus `git diff <oid>^ <oid> -- <path>` (or `git diff <oid> -- <path>` for "vs worktree") through the same patch parser as the worktree |
| Commit actions | `git checkout --detach <rev>`, `git switch <branch>`, `git branch <name> <rev>`, `git tag [-a -F -] <name> <rev>`, `git cherry-pick <rev>`, `git revert --no-edit <rev>`, `git reset --soft\|--mixed\|--hard <rev>` |
| Refs | `git for-each-ref --format=%(refname)%00%(objectname)%00%(HEAD)%00%(upstream)%00%(upstream:track) refs/heads refs/remotes refs/tags` |
| Conflict sides | `git show :1:<path>` / `:2:` / `:3:` |
| Merge markers | `git merge-file -p --diff3 <ours> <base> <theirs>` |
| Continue/abort | `git -c core.editor=true -c sequence.editor=true <op> --continue` / `--abort` / `--quit`; a merge continues with `git commit --no-edit` |

Invariants: no shell interpolation anywhere (argv only); every path passed after `--`; `GIT_OPTIONAL_LOCKS=0` for read commands; `LC_ALL=C` for machine parsing; timeouts on reads (10 s) with cancellation on writes.

`core.fsmonitor` is disabled on every `status` call because a repo-local value names an arbitrary command that git would execute — opening an untrusted clone would otherwise run a stranger's binary before the first frame is drawn. The same reasoning applies to `core.hooksPath` for anything that can run hooks (`commit`); such commands are the user's own writes, so they inherit the repo's config by design, but reads never do.

## Testing and verification

- **Parsers** (unit, fixture-driven): porcelain v2 with renames, submodules, unmerged codes, non-UTF-8 paths; unified diff with binary, mode-only, no-newline, quoted paths, CRLF.
- **Patch builder** (property test): generate a file, a random line selection, apply the produced patch with `git apply --check`, assert the index equals the expected subset. This is the highest-risk code and gets the most coverage.
- **Graph** (unit): DAG fixtures (linear, merge, octopus, criss-cross) assert lane counts, parent edges, and that no lane is assigned twice per row.
- **Conflict model** (unit + integration): parse diff3 markers, accept ours/theirs/both/base, write result, assert `git diff --check` clean and `git add` succeeds.
- **Integration** (`tempfile::TempDir` + real `git`): stage/unstage/discard/commit/amend/undo, and — until M5 — merge → resolve → continue, rebase → abort, stash pop, branch delete, fetch/push against a local bare remote (`file://`) so no network is needed.
- **Writes and the queue** (`tests/writes.rs`): each operation against a real repository, plus the queue's ordering, cancellation-before-start, and a cancelled job that provably never ran.
- **Frames that assert the repository**: a key replay is not just snapshotted, the fixture is queried afterwards (`git status --porcelain`, `git diff --cached`, `git log`) so a frame that *looks* staged but is not fails the test.
- **UI snapshots**: ratatui `TestBackend` frames at 40×12, 80×24, 120×40, 200×50, committed under `tests/frames/`, regenerated with `UPDATE_FRAMES=1`. `git-diff --frame --keys "…"` renders one deterministic frame without a pty, so the same scenarios run in CI.
- **Reproducible snapshots**: the frames carry no styles and no absolute paths, and the fixtures ignore the host's git config, so `tests/frames/*.txt` are byte-identical on any machine — contributor, CI runner, or a reviewer's laptop. Goldens are regenerated only by an explicit `UPDATE_FRAMES=1 cargo test`, and the diff is reviewed like code.
- **Budgets** (asserted in a bench test, not a wall-clock gate in CI): 100k-line file first paint < 250 ms and < 16 ms/frame while scrolling; 5k-file status < 200 ms; 200-commit page < 300 ms.
- **Acceptance for v1**: on a real 5k-file monorepo, open → see both groups, stage one hunk, unstage one line, commit, open the graph, check out a branch, resolve a conflicted merge end-to-end, push to a local bare remote — all without leaving the TUI and without a terminal left in a broken state after any failure.

## Development environment

Develop on the host with the distribution's Rust; build release artifacts in CI. No container sits in the loop.

**Toolchain.** Arch's `rust` package (`1:1.99.1` at time of writing) puts `rustc`, `cargo` and `rustfmt` in `/usr/bin`. `Cargo.toml`'s `rust-version` is the floor the code must keep compiling against. There is deliberately no `rust-toolchain.toml`: only rustup reads that file, so with a distro toolchain it would be a pin that silently does nothing — a trap, not a guarantee. If a pinned compiler ever becomes necessary, that is a decision to switch to rustup, not a file to drop in.

**Day to day.**

```sh
cargo check                    # seconds, incremental
cargo test                     # unit + integration + frame snapshots
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

The `git` on `PATH` is the one the binary shells out to and the one the fixtures run. Tests neutralise host configuration (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_SYSTEM=/dev/null`, explicit author/committer env, `LC_ALL=C`) so a golden frame cannot depend on whose machine produced it.

**Frame snapshots are generated explicitly, never implicitly.** A missing golden is a test failure; regenerating is a reviewable action:

```sh
UPDATE_FRAMES=1 cargo test     # writes tests/frames/*.txt
git add tests/frames && git commit -m "frames: regenerate"
```

Snapshots render with `--color never`, so they are byte-identical across terminal capabilities and CI images. `Cargo.lock` is committed from M0 onward and CI passes `--locked` everywhere.

**What the distro toolchain cannot do:** it ships no `rust-std` for the musl targets, so `cargo build --target x86_64-unknown-linux-musl` is not available locally. That is fine — static release binaries are built in CI (below); a local musl build is optional and would mean installing rustup alongside, which nobody needs to do.

**CI** (`.github/workflows/ci.yml`, `release.yml`): `ubuntu-latest` with rustup, stable, `git` and `musl-tools`. Every push runs `cargo test --locked`, `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`. A `v*` tag additionally builds both musl targets with `cargo build --release --locked --target …`, asserts `ldd` prints *"not a dynamic executable"*, and publishes each asset with its `sha256sum`.

`ci.yml` and `release.yml` are both committed; the release workflow runs on a `v*` tag (or by hand), so the `ldd` gate is enforced the first time a version is published rather than at every push — a musl build on three platforms per commit would cost more than the gate is worth.

The same three checks run locally, so a green CI is a confirmation rather than a discovery.


## Distribution

Three separate questions, routinely conflated: **where code is compiled**, **what the user installs**, and **what the user needs at runtime** (`git`, nothing else).

| Path | Compiles where | Rust on the user's machine |
|---|---|---|
| Contributor loop | your machine | it is a dev machine — by definition |
| `yay -S git-diff-bin` (AUR, prebuilt) | release CI | never |
| `yay -S git-diff` (AUR, source) | the user's machine | yes, temporarily — that is what a source package is |
| Direct download of the release asset | release CI | never |
| `cargo install --path .` | the user's machine | yes |

### Release artifacts

- `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl`, built by `release.yml` on `ubuntu-latest` (`rustup target add` + `musl-tools`), so the output needs **no glibc and no Oniguruma** — `syntect`'s bundled Oniguruma is compiled in.
- The release job asserts `ldd <binary>` reports *"not a dynamic executable"*. A dynamically linked artifact fails the release instead of shipping quietly — this is also what decides whether `oniguruma` becomes a package dependency.
- Each asset is a tarball (`git-diff`, `git-diff.1`, `LICENSE`) published with a `sha256sum`, and the install line is a single `install -Dm755 git-diff ~/.local/bin/git-diff`. The `release` workflow also fails when the binary exceeds the 9 MB budget, so size drift cannot ship unnoticed.
- musl-static is the shipped default so nobody has to reason about a glibc floor or a distro's C library vintage.

### AUR packaging (`packaging/`)

- **`git-diff`** — source PKGBUILD: `depends=('git')`, `makedepends=('rust')` (Arch's `rust` package ships `cargo`; there is no separate `cargo` package). Rust is compile-time only and linked statically into the binary, so removing it cannot break the installed app (`yay -Yc`, or `pacman -Rns $(pacman -Qtdq)`; note that `yay -S --cleanafter` does *not* remove the orphaned toolchain). This path installs Rust on the user's machine by definition — it is the deliberate, opt-in route.
- **`git-diff-bin`** — downloads the musl asset: `depends=('git')`, no `makedepends`, no compile, ~9 MB. This is the package for "install with yay and run".
- `oniguruma` is a dependency in **neither** package while `onig_sys` bundles statically; if the `ldd` gate shows a dynamic link, it is promoted to `depends` in the same commit.
- The source package builds against the distro toolchain with a plain `cargo build --release`, which is exactly the local loop — a contributor's build and a packager's build are the same command.

## Milestones

| # | Deliverable | Done when |
|---|---|---|
| M0 | Scaffold: crate, terminal guard, event loop, config, repo discovery, status list, git fixtures | `cargo test` green on the host, `cargo clippy --all-targets -- -D warnings` clean, goldens committed, `--frame` shows a correct file list for any repo |
| M1 | Diff viewer: parse, VS Code-style inline + split, syntax, change-block nav, search, word emphasis | Both modes on a 50k-line file within budget — measured on a 100k-line file in release (`tests/perf.rs`): first paint 107 ms, 0.6 ms per frame, 3.7 ms to colour the first screen, 2.4 ms to jump to the end. The look is asserted against the rendered buffer, not a text snapshot (`tests/vscode_diff.rs`) |
| M2 | Staging + commit: multi-select, hunk/line stage/unstage/discard, composer, watcher, job log (the tree view moved to M4) | Green suite including `tests/partial_patch.rs` (built patches re-applied with `git apply --cached --check` and compared to an independently computed index blob), `tests/writes.rs`, and frame tests that assert the repository state after a headless key replay; external edits refresh without losing the cursor |
| M3 | History + graph: paging, lanes, refs, stats, inspector, commit actions | `src/history/graph.rs` draws linear, merge, octopus and criss-cross histories (unit tests assert the cells cell-by-cell), the log pages 200 at a time with the cursor kept across refresh (`tests/log.rs`), and every action is exercised against a real repository (`tests/history_actions.rs`); a frame replay shows the list, a filtered list, an inspector and the sha-typing reset gate |
| M4 | Branches/remotes/tags/stash + sync jobs + TTY passthrough | Full local-bare-remote push/pull cycle — `tests/sync.rs` fetches, pushes and pulls against a real `file://` bare remote; `tests/refs.rs`, `tests/stash.rs` cover the verbs; frame tests replay checkout, delete, peek and the scope menu. The tree view groups every section by directory, folds with `enter`, and applies stage/discard/mark to everything beneath |
| M5 | Conflict resolver: banner, 3-pane, block accept, continue/abort | Merge conflict resolved end-to-end — `tests/merge.rs` builds real merge/rebase/cherry-pick conflicts; `tests/frames.rs` renders the resolver (`tests/frames/merge.txt`), checks the base column comes from the index stages, resolves with ours and stages it, proves `s` does not stage, and covers the unresolved-continue refusal plus the double-press abort |
| M6 | Hardening: perf, error taxonomy, help, interactive settings, packaging, README, man page, release pipeline | Release binary 3.7 MB (< 9 MB budget), clippy `-D warnings` clean, 323-test suite green on CI both feature sets, `?`/`F1` reference built from the place you are in (`tests/frames/help.txt`), `docs/git-diff.1`, `packaging/{arch,aur/git-diff-bin}/PKGBUILD`, and `release.yml` publishing checksummed x86_64/aarch64 musl tarballs whose `ldd` proves no dynamic deps |

## Risks and mitigations

| Risk | Mitigation |
|---|---|
| Partial-staging patch is subtly wrong | The patch is rebuilt from the parsed diff rather than sliced out of the source hunk, and `git apply --check` runs before every apply, so a bad header is rejected instead of rewriting unselected lines; the rejection surfaces as the job's error in the footer and in `F3`. Property tests re-apply thousands of generated selections and compare the resulting index blob |
| Credential prompt hangs the TUI | `GIT_TERMINAL_PROMPT=0` + suspend-and-passthrough on demand |
| Watcher storm in huge repos | Watch worktree non-recursively, `.git` selectively, debounce 200 ms, ignore `objects/`, poll fallback |
| Lane explosion on octopus merges | Cap at 16 lanes with a `»N` overflow marker; selection still works |
| Settings | Five keys in `$XDG_CONFIG_HOME/git-diff/config.toml`, changed from a small opaque popup on `,`/`F1` (its own background, not a dimmed full-screen layer), so the list and the patch stay visible around it and update as a value cycles (space or ←/→; the change applies and is written at once) rather than by editing a file or remembering flags. Flags win for one run and never rewrite the file; `--no-config` ignores it and writes nothing, and `--frame` never saves, so a screenshot run cannot edit your settings. A broken file is one warning line and the defaults — refusing to start over a typo would be the worse failure. Kept apart from the live config so `--color never` typed once is not persisted by an unrelated change. |
| Terminal capability variance | Detect truecolor/256/16 from `TERM`+`COLORTERM`, honor `NO_COLOR`, `--color` override; meaning never color-only |
| Non-UTF-8 content/paths | `OsStr` end-to-end, lossy display only at render |
| Panic leaves a broken terminal | `panic::set_hook` + RAII guard restores cooked mode and leaves the alt screen |

## Assumptions and defaults

- Linux only, x86_64 and aarch64. For users the requirement is the release binary plus `git` ≥ 2.30 on `PATH` — no Rust, no Oniguruma, no C toolchain.
- Contributors need `git` and a Rust toolchain — the distro package is enough; release binaries are built in CI, not locally.
- The source PKGBUILD is the one path that puts a toolchain on a user's machine, temporarily and by their explicit choice; the binary package, the downloaded artifact and the contributor loop never do.
- Binary and crate name `git-diff`; usage `git-diff [PATH]`, plus `--repo PATH` (explicit repository path), `--init` (initialise before opening), `--clone URL` (clone into PATH before opening), `--frame`, `--json`, `--keys`, `--no-config`.
- Syntax highlighting on by default via `syntect`; `--no-syntax` and a `syntax`-less build are supported.
- Config `~/.config/git-diff/config.toml`; state (recent repos, last layout/theme) `~/.local/state/git-diff/state.toml`; both written atomically, both optional.
- Excluded from v1 (not part of VS Code's own SCM surface): linked worktrees, submodules, Git LFS, reflog, interactive-rebase todo editor, image diff preview, GitHub/GitLab API integration, signing UI, Windows/macOS.
- Destructive actions always require confirmation; hard reset, deleting untracked files, stash drop and force-push require a typed token, while a discard is always a plain `y`/`n` because its undo copy is taken first.
