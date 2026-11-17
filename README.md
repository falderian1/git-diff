# git-diff

VS Code's Source Control view, in the terminal: staged/unstaged lists, per-file
diffs with intra-line emphasis, a commit graph, branches/remotes/tags/stash and a
3-pane conflict resolver — one static binary that shells out to your `git`.

**Status: feature complete.** Every surface PLAN.md describes is implemented:

- **Changes** — staged/changes/conflicts/untracked sections, flat or tree,
  stage/unstage/discard per file, per hunk or per selected line, multi-select,
  a commit composer with amend and signoff, and a cancellable write queue with
  a job log (`F3`).
- **Diff** — a copy of the VS Code diff editor: whole file, no hunk headers,
  inline and split, the editor's four washes, an overview ruler, word-level
  emphasis, and lazy syntax colouring in the editor's own Dark+ palette, which
  never stops working on a big file.
  A new file opens as a single full-width column, as it does in the editor
  (there is nothing to diff against), and the pane follows the file-list cursor
  without stealing the keys.
- **History** — paged log with a lane graph, ref pills, dates, `+x −y`, filters
  by author, message, path and code (`git log -S`), a commit inspector whose
  file patches open in that same diff pane, and
  checkout/branch/tag/cherry-pick/revert/reset.
- **Branches, remotes, tags, stash** — tracking state, checkout with a dirty-tree
  check, rename/delete/set-upstream, merge/rebase with conflict handoff, fetch,
  push (`--force-with-lease`), pull with progress in the footer and a terminal
  hand-off when git needs to ask for credentials, plus stash push/apply/pop/drop
  and a two-pane peek. Both lists filter by name (`/`), and both deletes undo
  with one key (`u`): the branch's name goes back on its commit, the dropped
  stash back on the stack with its message.
- **The bits that are chores** — copy a path, append it to `.gitignore`, hide it
  from `status` (assume-unchanged / skip-worktree) with `F4` to bring it back,
  rename or delete it, blame it, stage or discard a whole section from the
  cursor, and undo the last discard.
- **Merge** — three columns (ours · base · theirs) with every conflict block,
  base text rebuilt from the index stages, block choices, `$EDITOR` for finer
  merges, save/save-and-stage, continue and a yes/no abort. Under a hundred
  columns the base folds away and the two sides take the screen.

`?` (or `F2`) shows the keys for wherever you are, `F1` the settings. The repository is watched, so
a save in your editor shows up here; `--frame` renders one screen headlessly,
which is how the snapshot suite and any bug report work.

Five places, switched from anywhere: `1` changes · `2` history · `3`
branches/remotes/tags · `4` stash · `5` merge.

## Build and run

Needs a Rust toolchain (edition 2024, `rust-version` in `Cargo.toml` is the
floor) and `git` ≥ 2.30 on `PATH`.

```sh
cargo build --release
./target/release/git-diff          # the current directory
./target/release/git-diff ~/src/thing
./target/release/git-diff --no-syntax      # skip syntax colouring
./target/release/git-diff --no-config      # ignore the settings file
cargo build --release --no-default-features  # ~1.3 MB binary (3.3 MB with syntect)
```

The diff pane follows the cursor: moving in the file list reads that file's
patch into the pane without taking the keys from the list, so `j j j` walks three
files and shows each one. Holding `j` costs one `git diff`, not one per row —
the read waits 120 ms for the cursor to rest. Untracked files preview too, read
from disk as an all-added patch because the index cannot diff them yet.

Keys, worktree list: `q`/`Esc` quit · `j`/`k` or arrows move · `gg`/`ge`
first/last (`G` too) · `Ctrl+F`/`Ctrl+B` or `PageDown`/`PageUp` a page ·
`Ctrl+j`/`Ctrl+k` (or `]s`/`[s`) the next/previous section · `Tab` moves the keys into the patch ·
`z` zoom the pane you are in · `r` refresh · `t` toggle tree ·
`/` filter the list by path · `Esc` clear the filter ·
`Enter`/`l` open the file (a directory folds or unfolds; an unmerged file
opens the resolver) ·
`Space` stage or unstage · `S`/`X` stage/discard the whole section · `x` discard
(a single file asks `y`/`n`, and `u` puts it back) · `y` copy the path · `R`/`D` rename or delete the file ·
`i` write its path into `.gitignore` · `H`/`W` hide it from `status`
(assume-unchanged / skip-worktree), `F4` lists what is hidden so it can be
brought back, and `B` blames the file
· `m` mark (with `Shift+J`/`Shift+K` to extend) · `c` commit · `a` amend ·
`Ctrl+Z` undo the last commit · `e` open the file in `$EDITOR` · `F3` job log ·
`Ctrl+K` cancel queued writes · `F1` settings · `?` (or `F2`) the keys for
wherever you are. The file layout (set in `F1`) can put a bucket rail or a chip
band beside the patch: in the rail `j`/`k` picks a bucket and `Tab` cycles rail,
files and patch; in the band `h`/`l` walks the chips while `j`/`k` still moves
the file; `z` zooms the active pane.

The mouse works the way it does in the editor: the wheel scrolls the list or the
patch under the pointer, a click picks the row it landed on, and a click on the
row that is already picked opens it. A sideways wheel — or `Shift` with the
wheel — scrolls the patch left and right.

Long lines do not have to be guessed at: in the patch `>`/`<` scroll sideways
eight columns (`l`/`→` too), `Shift+H`/`Shift+L` go half a screen, `0` returns to
the first column, and the header shows `col N` whenever the left edge is not column zero.
Scrolling stops where the widest line ends, and in the split view each side stops
at its own end, so a short line never slides out of its column because the other
side is long. The same keys work in the commit inspector and the stash peek.

`Shift` is the "one size up" of a pane: `Shift+J`/`Shift+K` move half a page down
and up (`Ctrl+D`/`Ctrl+U` still work), `Shift+H`/`Shift+L` half a screen sideways,
and `j`/`k` stay line by line. The half-page pair works in every list that
scrolls — history, branches, stash, the inspector and the peek — except the
worktree list, where `Shift+J`/`Shift+K` have always extended the marks.

`/` narrows the file list: every whitespace-separated word has to appear in the
path (or in a rename's old path), case-insensitively, so `/src diff` leaves
`src/ui/diff.rs` and nothing else. The header counts what survived (`/core
1/4`), `Enter` keeps the filter and hands the keys back to the list, `Esc`
clears it, and a pattern that hides everything says so instead of leaving a
patch on screen from the file you were on. Staging, marks and discard work on
the narrowed list — that is the point of it.

Places: `1` changes · `2` history · `3` branches/remotes/tags · `4` stash ·
`5` merge. `Esc` walks back one level at a time, and on the changes place it
clears the list filter first.

### `e`: hand the file to your editor

This is meant to live beside an editor, not replace it. `e` opens the file under
the cursor — at the line the cursor is on when the patch is open — in
`$GIT_DIFF_EDITOR`, then `$EDITOR`, then `$VISUAL`, then `hx`. The argument
shape follows the editor's name: `hx file:12`, `nvim +12 file`,
`code --goto file:12`, bare path for anything else. A launcher in front is kept:
`GIT_DIFF_EDITOR="alacritty -e hx"` gives `alacritty -e hx file:12`, which is
what you want on a tiling window manager — the file opens in its own tile, this
keeps running, and the watcher reloads the list when you save.

If you would rather give the terminal over and wait (`GIT_DIFF_EDITOR_SUSPEND=1`,
handy inside tmux or a single terminal), the alternate screen comes down, the
editor runs to completion, and the view is repainted afterwards.

Settings: `,` (or `F1`) opens a small popup with its own opaque background — not
a full-screen modal, so the list and the patch stay readable around it and
redraw while a value is cycled: switching `diff pane` shows the patch relaid out
before you close anything. `space` (or `←`/`→`) changes the value under the
cursor, and every change is
applied and written immediately — file list
(flat/tree), file layout (classic/rail/band/stacked), chrome
(ledger/crumb/keys), frame gaps (tight/line/air/heavy), diff pane
(split/inline), colour (auto/always/never), palette (dark/light), syntax colours
and file watching. `palette` switches the diff
washes to the Light+ hues for a light terminal. Nothing needs a config file edited by hand; the file
exists so the choice survives a restart:

```
$XDG_CONFIG_HOME/git-diff/config.toml   # or ~/.config/git-diff/config.toml
```

```toml
layout = "flat"
structure = "classic"
chrome = "ledger"
frame_style = "air"
diff_layout = "split"
color = "auto"
syntax = true
watch = true
palette = "dark"
```

`--config PATH` uses another file, `--no-config` ignores the file and writes
nothing, and `--layout`/`--structure`/`--chrome`/`--frame-style`/`--color`/`--no-syntax` still work as
one-off overrides (a flag never rewrites the file). A broken or half-written
file is not fatal: it becomes one warning line in the footer and the defaults
load.

The file layout setting changes how the file lists sit around the patch:

| Value | Behaviour |
|---|---|
| `classic` | One file list beside the patch (the default, and what existing configs keep). |
| `section-rail` | Buckets in a narrow rail; `j`/`k` picks one, `Tab` cycles rail → files → patch. |
| `horizontal-band` | File chips in a band above a full-width patch; `h`/`l` scrolls the chips, `j`/`k` still moves the file. |
| `stacked-workbench` | Unstaged above, staged below, one cursor; `z` expands the focused pane. |

Flat/tree stays independent of all four.

The chrome setting moves place navigation into a second footer line, leaving the
header to identity and status:

| Value | Behaviour |
|---|---|
| `ledger` | Repository and every place with its digit and count on one ruled line (the default). |
| `crumb` | `repo / branch / place`, followed by the full five-place switcher. |
| `keys` | Five pressed keycaps, each with its digit and count. |

The frame gaps setting controls how header, body and footer are held apart:

| Value | Behaviour |
|---|---|
| `tight` | No air and no rule: the three regions touch, as they once did. |
| `line` | One dim rule under the header and above the footer. |
| `air` | A blank row of air, then a dim rule (the default). |
| `heavy` | A blank row of air, then an accented `━` rule. |

The HTML files under `docs/redesigns/chrome/` are the visual specification for
these three chrome styles; the older `docs/redesigns/` files specify the
worktree structures. Neither is shipped with the binary.

Keys, history: `j`/`k` move (the next page loads before you reach the bottom) ·
`gg`/`ge` oldest/newest · `Enter` open the inspector and put the keys in it ·
`z` zoom the inspector ·
`Tab` move between the commit list and the inspector · `Tab`/`Shift+Tab` ·
`a` filter by author ·
`/` filter by message · `p` filter by path · `s` search code (the pickaxe,
`git log -S`) · `Esc` clear the filters, then
leave the place · `b` new branch here · `t` new tag here · `c` cherry-pick ·
`v` revert · `x` reset (soft/mixed/hard) · `o` check out this commit (detached)
· `y` copy the sha (OSC 52, so it lands in your real clipboard) · `w` open the
inspector showing what applying the commit now would do.

Keys, inspector: `j`/`k` move between changed files · `Tab` (or `h`) hand the
keys back to the commit list without closing the patch, `Tab` again returns ·
`z` zooms the patch to the full width ·
`w` toggle between the commit's own patch and "commit vs worktree" ·
`|` cycle split/inline · `/` search inside the patch · `z` zoom the patch ·
`Esc` close it. The pane
that owns the keys is marked the same way everywhere: every pane opens with a
one-line strip (`files`, or the patch's breadcrumb), and the strip of the pane
that has the keys carries a blue block and a bright title while the others sit
dim. A blank row and dim rule separate the header, body and footer; panes inside
the body are held apart by a three-cell gutter (air, rule, air). The rule turns
heavy for the file column too, so the cue survives a terminal that drops colour.

Keys, branches: `Tab`/`Shift+Tab` cycle local → remotes → tags · `j`/`k` move ·
`Enter` check out (a remote branch asks for a local name and creates the
tracking branch) · `n` new — a branch on HEAD, a remote (name, then url), or a
tag at the selected ref · `R` rename · `d` delete (typed; a branch ahead of its
upstream is force-deleted) · `u` undo the last delete — the name goes back on
the commit it pointed at, no confirmation · `U` set or clear the upstream (a
remote's url in the remotes section) · `m` merge into the current branch · `b`
rebase the current branch onto it · `/` filter the list by name (`Enter` keeps
it, `Esc` clears it), every list remembers nothing between visits ·
`f` fetch · `p` push the current branch · `P` force-push with
`--force-with-lease` (typed) · `l` pull · `r` reload. The checked-out branch
sits at the top, and deleting it is refused with a sentence instead of git's
error.

Keys, stash: `j`/`k` move · `Enter` peek (two panes: the stash's files, and the
selected file's patch in the same diff view) · `s` new stash — a scope menu
appears: `s` staged only, `t` tracked, `u` untracked too, `Enter` stashes · `a`
apply · `p` pop · `d` drop (typed — the only stash action that loses data) ·
`u` undo the last drop (`git stash store` puts the commit back at the top,
with its message) · `/` filter the list by message · `r` reload. Inside the
peek: `j`/`k` file · `|` layout · `Esc` back to the list.

Keys, merge: the three columns are ours (`HEAD`), base and theirs — under a
hundred columns the base folds away and the two sides share the screen — with
three lines of shared context above each conflict block — the block under the cursor
is painted, the rest stay dim. `j`/`k`/`g`/`G` move between blocks · `o` ours ·
`t` theirs · `b` both (ours then theirs) · `x` neither · `r` base · `u` undo the
decision · `s` save to the file · `m` save and `git add` it (that is what marks
it resolved) · `e` open the file in `$EDITOR` for a merge finer than whole
sides · `n` next conflicted file · `c` continue the merge/rebase ·
`a` abort (asks yes/no — the resolution work goes).

git writes two-way markers, which carry no common ancestor, so the base column
would be empty for an ordinary merge. The base text is rebuilt from the index
stages (`git merge-file -p --diff3`) and only the missing base lines are taken
from it: yours, theirs and anything you typed stay as they are on disk. Continue
refuses while the open file still has unresolved blocks and names the count.

Fetch, pull and push run in the background: the header shows the job, the footer
shows git's own progress lines (`Receiving objects: 42%`), and `Ctrl+K` cancels.
They run with `GIT_TERMINAL_PROMPT=0`, so a private remote fails instead of
hanging on a prompt the UI cannot answer — the footer then offers `p`, which
brings the alternate screen down and re-runs the same command attached to your
terminal so git can ask for a password or a host key. One sync at a time, because
two would fight over the same refs.

Keys, diff pane: `j`/`k` move · `Ctrl+D`/`Ctrl+U` half page ·
`Ctrl+F`/`Ctrl+B` or `PageDown`/`PageUp` a page · `Shift+J`/`Shift+K` half a
page · `gg`/`ge` start/end (`G` too)
· `Ctrl+j`/`Ctrl+k` (or `Ctrl+l`/`Ctrl+h`) next/previous change block, landed at the top of the pane with two lines of context above it; `]h`/`[h` and `n`/`p` do the same
· `Tab` moves the keys back to the list · `z` zoom the patch ·
`n` next match or next hunk · `p` previous hunk · `|` cycle
split ⇄ inline · `>`/`<` eight columns sideways, `Shift+H`/`Shift+L` half a screen, `0` back to
the first column · `/` search · `r` reload ·
`Space` stage or unstage the hunk under the cursor · `v` start a line selection
(`Space` stages it, `d` discards it) · `Esc`/`h` back to the list.

Discarding asks a yes or no question — `y` confirms, `n` or `Esc` backs out — and
the prompt names the file, or the count when several are selected: one answer is
one question at any size. `u` puts back what the last discard removed, tracked
lines as a patch and untracked files as the bytes they had.

Resetting is the one action that can throw work away, so it asks twice: once for
the mode, once for the mode's key — and `--hard` makes you type the sha, because
`git reset --hard` is the only thing here that no other copy holds.

Every write goes through one queue: the header shows the running job, `F3` lists
what ran and what git said, and `Ctrl+K` drops writes that have not started. `q`
waits for a running write instead of killing git mid-`apply`; `Ctrl+C` is the
escape hatch. A commit that git rejects keeps the message on screen, ready to
retry. Unmerged files are refused by stage and discard rather than being "resolved"
with their conflict markers still inside — `Enter` on one opens the resolver.

The repository is watched, so edits made in your editor refresh the list, and an
open diff keeps its cursor, search and line selection. If the watch cannot be set
up (inotify limits on a huge worktree), the header says so and `r` refreshes.

`t` switches the list between flat and tree. The tree groups every section by
directory; `enter` on a directory folds it (the row keeps the count of what is
hidden), and `Space`, `x` or `m` on it act on every file beneath — stage the
folder, discard the folder, mark it. Files show just their name under their
folder; the flat list keeps the full path.

The diff pane is a copy of the VS Code diff editor, because that is the shape
already in your fingers: the whole file (`-U100000`, so no hunks are folded
away and every line keeps its real number), no `@@` headers, and the two VS Code
modes — **split** (side by side, the default, as in the editor) and **inline** —
cycled with `|`. The file list never leaves the screen, but it narrows to a
reading column while a diff is open so both panes get the editor's share of the
width. A blue block in a pane's strip says that pane has the keys; a heavy rule in the
three-cell gutter says the list does, and the air around the rule keeps the panes
from reading as one block.

The row the cursor is on is marked the same way everywhere — a blue bar in the
margin (`▌`), the line numbers filled with the same blue, and a faint wash on
patch rows that carry no red or green of their own. On a changed row the wash
already owns the background, so the gutter becomes the loud part instead: the
numbers sit in a solid block that survives any red or green behind it. In the lists the selected row is also washed to the pane edge.

`z` zooms the pane you are in: the patch (or the commit inspector, or a stash
peek) takes the whole body and the pane beside it folds away. `z` again brings
the layout back — the split never changes size on its own, so moving the cursor
or opening a diff cannot make the screen jump under you. Each pane is the editor's gutter: `number`+sign (`3-`, `3+`),
an unwrapped number column, a dark red or green wash over the text area that runs
to the pane edge, a stronger wash on the words that actually changed, and a tick
on the overview ruler at the right edge. The four washes are the editor's own
`inserted/removedLineBackground` and `inserted/removedTextBackground` composited
over `#1E1E1E`, sampled from the reference screenshot. Unchanged rows are left alone, and
a line with no counterpart leaves the other pane blank instead of inventing a
number. `tests/vscode_diff.rs` asserts those properties against the rendered
buffer, so the look cannot quietly drift.

Syntax colouring is lazy: only rows on screen are parsed, and each side of the
patch keeps a parser state with checkpoints every 200 lines, so scrolling costs
one line of parsing. A jump further than 2 000 lines restarts the parser at the
target — `G` on a 100 000-line file takes 2 ms instead of re-parsing for 4.5 s,
at the price of possibly mis-scoping the first lines after such a jump. Measured
on a 100 000-line file: first paint 80–110 ms, 0.5–0.8 ms per frame, 3.6 ms to colour
the first screen (`cargo test --release --test perf -- --ignored --nocapture`).

Headless, for bug reports and snapshots:

```sh
git-diff --frame --keys "j,j,space" /path/to/repo
```

`--keys` replays real keys, side effects included — `space` stages. Replay it
against a scratch clone, not a checkout you care about.

## Errors

There are three kinds, and they are told apart by where they appear:

- **Refusals** — a write that would lose something, or that git would reject:
  staging an unmerged file, discarding a directory that is not all untracked,
  continuing a merge with unresolved blocks, deleting the checked-out branch,
  committing with an empty subject. These come from git-diff itself, name the
  file and the count, and leave the state untouched. They appear in the footer
  and do not close what you were typing into.
- **Git's own failures** — a hook that exits non-zero, a patch that no longer
  applies, a checkout blocked by a modified file. git-diff passes the first
  meaningful line through, prefixed with the action (`stage failed: …`), keeps
  the draft commit message, and lists the full output under `F3`.
- **Environment failures** — not a repository, no terminal, an unreadable
  index. These are printed to stderr as `git-diff: …` after the terminal has
  been restored, and exit 1. The terminal is restored on a panic too, so a crash
  never leaves a shell in raw mode.

`--frame` and `--keys` replay the same code paths, so a bug you can describe as
a keystroke sequence can be reproduced in a plain-text frame.

## Install

Arch, from the packaged builds (see `packaging/README.md`):

```sh
yay -S git-diff-bin    # prebuilt static binary, no toolchain on your machine
yay -S git-diff        # builds from source, `rust` installed temporarily
```

From source anywhere:

```sh
cargo build --release --locked
install -Dm755 target/release/git-diff /usr/local/bin/git-diff
install -Dm644 docs/git-diff.1 /usr/local/share/man/man1/git-diff-tui.1
man git-diff-tui          # `man git-diff` is git's own page, not ours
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
