# git-diff

VS Code's Source Control view, in the terminal: staged/unstaged lists, per-file
diffs with intra-line emphasis, a commit graph, branches/remotes/tags/stash and a
3-pane conflict resolver — one static binary that shells out to your `git`.

**Status: feature complete.** Every surface PLAN.md describes is implemented:

- **Changes** — staged/changes/conflicts/untracked sections,
  per-file `+n -m` counts, stage/unstage/discard per file, per hunk or per
  selected line, multi-select, a commit composer with amend and signoff, a
  staged summary and a `n/72` subject counter, and a cancellable write queue
  with a job log (`F3`).
- **Diff** — a VS Code-style diff editor: opens at the first changed block with
  compact context (3 lines around each change; `f` expands the whole file), no
  hunk headers, inline and split, the editor's four washes, word-level emphasis
  and lazy syntax colouring, which never stops working on a big file. The
  sidebar narrows while a patch is open; the optional one-column change-tick
  minimap (`minimap = true` / F1) is off by default. The header pins the cursor's line
  and nearest enclosing declaration while the patch scrolls.
  A new file opens as a single full-width column, as it does in the editor
  (there is nothing to diff against), and the pane follows the file-list cursor
  without stealing the keys.
- **History** — dense paged log with a simple coloured marker, ref pills,
  dates, `+x −y`, filters by author, message, path and code (`git log -S`), a
  commit inspector whose file patches open in that same diff pane, file history
  straight from Changes (`L`), and checkout/branch/tag/cherry-pick/revert/reset
  plus annotated tags (`T`).
- **Graph** — the topology gets its own roomy place: spaced coloured lanes,
  hollow nodes and clean corners on the left, the selected commit's full
  details (sha, author, date, parents, refs, stats, message) beside it, and the
  same inspector/filters/actions as History.
- **Branches, remotes, tags, stash** — tracking state, checkout with a dirty-tree
  check, rename/delete/set-upstream, merge/rebase with conflict handoff, fetch,
  push (`--force-with-lease`), pull with progress in the footer and a terminal
  hand-off when git needs to ask for credentials, compare any branch/remote/tag
  against HEAD (`C`), plus stash push/apply/pop/drop, named stashes (`m`),
  branch from stash (`b`), patch copy (`P`/`y`) and a two-pane peek. Both lists
  filter by name (`/`), and both deletes undo with one key (`u`): the branch's
  name goes back on its commit, the dropped stash back on the stack with its
  message.
- **The bits that are chores** — copy a path or the whole file patch (`y`/`Y`),
  append it to `.gitignore`, hide it from `status` (assume-unchanged /
  skip-worktree) with `F4` to bring it back, rename or delete it, blame it
  (`L` history from blame or the inspector), stage or discard a whole section
  from the cursor, and undo the last discard.
- **Merge** — three columns (ours · base · theirs) with every conflict block,
  base text rebuilt from the index stages, block choices, block ranges, word
  emphasis, a fine-merge line picker that interleaves individual lines from the
  three sides (`f`), a directly editable result pane (`E`), `$EDITOR` handoff,
  save/save-and-stage, continue and a yes/no abort. Save choices as named
  recipes (`R`) and apply them to later conflicts (`A`); recipes persist in the
  repository's git dir. Under a hundred columns the base folds away and the two
  sides take the screen.

`?` (or `F2`) shows the keys for wherever you are (`/` searches them, `y` copies
the reference), `F1` the settings (`/` searches them; a live colour swatch shows
the active theme; `R` resets everything to defaults). `Ctrl+P` fuzzy-jumps to a file, commit, ref or command; `Ctrl+O` opens the
workspace picker for repositories and submodules (started outside any repo,
git-diff opens the last one from `repos.toml`; on a submodule row `u` updates it
and `s` syncs its URL; on a recent repository row `d` removes stale entries). With more than one repository
open a sidebar lists the tabs: `Ctrl+PgUp`/`PgDn` cycle them and `Ctrl+W`
closes the current tab. The tab set persists in `workspace.toml`;
`{`/`}` resize the sidebar (saved in config; drag the divider with the mouse).
The repository is watched and names files that changed on disk — press `r` to
refresh and keep your place; `--frame` renders one screen headlessly, which is
how the snapshot suite and any bug report work, and `--json` exports the current
state for scripts.

Future polish and nice-to-have ideas live in [ROADMAP.md](ROADMAP.md).

Six places, switched from anywhere: `1` changes · `2` history ·
`3` branches/remotes/tags · `4` stash · `5` merge · `6` graph.

## Build and run

Needs a Rust toolchain (edition 2024, `rust-version` in `Cargo.toml` is the
floor) and `git` ≥ 2.30 on `PATH`.

```sh
cargo build --release
./target/release/git-diff          # the current directory (or the last repo when run outside one)
./target/release/git-diff ~/src/thing
./target/release/git-diff --no-syntax      # skip syntax colouring
./target/release/git-diff --no-config      # ignore the settings file
./target/release/git-diff --frame --no-config .   # one headless 120x40 screen
./target/release/git-diff --json --no-config .    # repository state as JSON
./target/release/git-diff --init ./new-repo       # git init, then open it
./target/release/git-diff --clone URL ./target    # git clone, then open it
./target/release/git-diff --repo ~/src/thing      # explicit repo path
cargo build --release --no-default-features  # smaller binary without syntect
cargo test                                   # unit + golden + cycle suites
```

Without `--frame` or `--json` the binary opens the interactive TUI (raw mode,
alternate screen, mouse and colour detection). `--frame` renders one
style-stripped 120x40 screen and exits; `--json` prints a pretty JSON snapshot
of the repository, place, changes, history, branches, stash, submodules and
merge state, then exits. `--keys` replays comma-separated keys first (side
effects included — replay against a scratch clone). In a non-tty environment
without `--frame`/`--json` the binary prints a diagnostic and exits 1.

The overrides are one-off: `--color`, `--config`/`--no-config` and
`--no-syntax`. With `--no-config`, `--frame` or `--json` no settings or session
files are read or written.

When the commit composer is open, `Ctrl+Enter` submits; on terminals without the kitty keyboard protocol that cannot send it as a distinct key, `F5` (or `Alt+Enter`) submits instead. `Ctrl+R` opens a picker of recent commit messages and `Enter` reuses the chosen subject and body; `Ctrl+U` clears the active field and `Ctrl+W` deletes the previous word.

The diff pane follows the cursor: moving in the file list reads that file's
patch into the pane without taking the keys from the list, so `j j j` walks three
files and shows each one. Holding `j` costs one `git diff`, not one per row —
the read waits 120 ms for the cursor to rest. Untracked files preview too, read
from disk as an all-added patch because the index cannot diff them yet.

Keys, worktree list: `q`/`Esc` quit · `j`/`k` or arrows move · `gg`/`ge`
first/last (`G` too) · `Ctrl+F`/`Ctrl+B` a page, `PageDown`/`PageUp` 10 rows ·
`Ctrl+j`/`Ctrl+k` (or `]s`/`[s`) the next/previous section · `Tab` moves the keys into the patch ·
`z` zoom the pane you are in · `r` refresh ·
`/` filter the list by path · `Esc` clear the filter ·
`Enter`/`l` open the file (an unmerged file opens the resolver) ·
`Space` stage or unstage · `S`/`X` stage/discard the whole section · `x` discard
(a single file asks `y`/`n`, and `u` puts it back) · `y` copy the path ·
`Y` copy the selected file's whole patch · `R`/`D` rename or delete the file ·
`i` write its path into `.gitignore` · `H`/`W` hide it from `status`
(assume-unchanged / skip-worktree), `F4` lists what is hidden so it can be
brought back, `B` blames the file (then `Enter` opens the selected line's commit
in the inspector, `y` copies its id and `L` opens the file's history), and `L`
opens the file's own history
· `m` mark (with `Shift+J`/`Shift+K` to extend) · `c` commit · `a` amend ·
`Ctrl+Z` undo the last commit · `Ctrl+Y` redo that undo when HEAD and the index
still match · `e` open the file in `$EDITOR` · `F3` job log ·
`Ctrl+K` cancel queued writes · `F1` settings · `:` command palette (type a
command's name and press Enter) · `?` (or `F2`) the keys for
wherever you are. `F1` settings cover the diff layout (split or inline), colour,
theme + dark/light mode, syntax colouring, filesystem
watching and how the active pane is marked; `z` zooms the active pane.

The mouse works the way it does in the editor: the wheel scrolls the list, patch,
overlay or confirmation under the pointer, a click picks the row it landed on,
a second click or double click activates it, and visible buttons, settings
values, composer fields, merge choices and confirm answers all take clicks.
Pickers, settings, help, jobs, blame, hidden files, reset/scope menus and the
commit/amend composer all accept the mouse; clicking outside a non-destructive
overlay closes it. Clicking a place in the header switches to it. A sideways
wheel — or `Shift` with the wheel — scrolls the patch left and right. `Ctrl`
with the wheel jumps between change blocks, the mouse spelling of
`Ctrl+J`/`Ctrl+K`.

The place, selected file, file filter, open patch, zoom, scroll offsets and
in-progress commit drafts are saved per repository on quit and restored on the
next start. `--no-config`, `--frame` and `--json` neither read nor write that
state.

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
`src/ui/diff.rs` and nothing else; a word prefixed with `!` excludes paths
containing it (`/src !test`). The header counts what survived (`/core
1/4`), `Enter` keeps the filter and hands the keys back to the list, `Esc`
clears it, and a pattern that hides everything says so instead of leaving a
patch on screen from the file you were on. Staging, marks and discard work on
the narrowed list — that is the point of it.

Places: `1` changes · `2` history · `3` branches/remotes/tags · `4` stash ·
`5` merge · `6` graph. `Esc` walks back one level at a time, and on the changes
place it clears the list filter first.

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
applied and written immediately — diff pane
(split/inline), colour (auto/always/never), theme (terminal by default, or vscode, kanagawa, kaolin, gruvbox, everforest, flexoki), mode (auto/dark/light), syntax colours,
file watching, the diff minimap (off by default), colorblind-safe diff mode
(symbols/underlines instead of washes) and active pane (border/dim/wash). The last one marks the pane
that owns the keys: a full rule, a dimmed idle pane, or a background wash. `theme` and `mode` switch the colour scheme; the diff
washes to the Light+ hues for a light terminal. Nothing needs a config file edited by hand; the file
exists so the choice survives a restart:

```
$XDG_CONFIG_HOME/git-diff/config.toml   # or ~/.config/git-diff/config.toml
```

```toml
diff_layout = "split"
color = "auto"
syntax = true
watch = true
theme = "terminal"
mode = "auto"
focus = "dim"
  word_emphasis = true
  fold_context = 3
  inline_blame = false
  graph_style = "compact"
# minimap = true
# colorblind = true
```

`--config PATH` uses another file, `--no-config` ignores the file and writes
nothing, and `--color`/`--no-syntax` still work as
one-off overrides (a flag never rewrites the file). A broken or half-written
file is not fatal: it becomes one warning line in the footer and the defaults
load.

The frame is fixed: a main header across the top (repository and branch, the
command box, upstream state and the watcher), a tab strip directly below it
carrying the place menu (the five place glyphs, the dirty badge on Source
Control and the settings gear at the far right), the SOURCE CONTROL sidebar
(commit box docked in it, sections stacked, key hints at the bottom) beside the
tabbed diff editor, and a status bar at the bottom. There is one layout to
learn; the visual specification is the mockup in
`docs/redesigns-v3/03-vscode-scm.html`, adapted so the place menu lives in a
tab strip under the header. Its colour comes from the configured theme family and auto/dark/light mode (or the terminal palette),
not from VS Code's web colours; the older
study sets under `docs/redesigns/` and `docs/redesigns-v2/` are kept only as
history. None is shipped with the binary.

Keys, history: `j`/`k` move (the next page loads before you reach the bottom) ·
`gg`/`ge` oldest/newest · `Enter` open the inspector and put the keys in it, or
preview the marked range patch · `z` zoom the inspector ·
`Tab` move between the commit list and the inspector · `Tab`/`Shift+Tab` ·
`a` filter by author · `A` filter by the selected commit's author ·
`/` filter by message · `p` filter by path · `s` search code (the pickaxe,
`git log -S`) · `B`/`R` filter by branch/range · `d`/`D` filter since/until ·
`Esc` clear the filters, then
leave the place · `b` new branch here · `t` new tag here · `T` annotated tag here ·
`c` cherry-pick ·
`v` revert · `x` reset (soft/mixed/hard) · `o` check out this commit (detached)
· `y` copy the sha (OSC 52, so it lands in your real clipboard) · `V` mark a
range anchor · `Y` copy the range summary/markdown · `P` copy the full patch
(for a marked range, the cumulative range patch) · `O` copy the commit/MR link ·
`S`/`F` squash/fixup HEAD into its parent · `I` interactive rebase from here ·
`L` reflog · `w` open the inspector showing what applying the commit now would
do. In the range patch overlay, `j`/`k`/page scroll, `y` copies the patch and
`Esc` closes.

Keys, graph: the same navigation, filters, inspector, range and actions as
history. The left column draws the topology with spaced coloured lanes; `M`
switches between the default compact rounded lanes and true multi-row diagonal
connectors (`|\`, `|/`). Hovering or selecting a commit highlights its branch
lane, `z` zooms the graph to the full pane and hides the details, and `X`
copies the graph as text. The right column pins the selected commit's sha,
author, date, parents, refs, stats and message.

Keys, inspector: `j`/`k` scroll the patch lines · `Tab` (or `h`) hand the keys
to the changed-file column, where `j`/`k` pick a file; `Tab` again returns ·
`n`/`p` next/previous change block · `PgDn`/`PgUp` a page ·
`z` zooms the patch to the full width ·
`w` toggle between the commit's own patch and "commit vs worktree" ·
`L` open history filtered to the selected file's path ·
`|` cycle split/inline · `/` search inside the patch · `z` zoom the patch ·
`Esc` close it. The pane that owns the keys is marked by accent and weight:
the editor tab and breadcrumb brighten when the patch has the keys, and the
idle pane dims (or takes the border/wash, per the `active pane` setting).

Keys, branches: `Tab`/`Shift+Tab` cycle local → remotes → tags · `j`/`k` move ·
`Enter` check out (a remote branch asks for a local name and creates the
tracking branch; a tag checks out its commit detached) · `y` copy the selected
ref name · `n` new — a branch on HEAD, a remote (name, then url), or a
tag at the selected ref · `R` rename · `d` delete (typed; a branch ahead of its
upstream is force-deleted; deleting a tag can be undone with `u`) · `u` undo the
last delete — the name goes back on the commit it pointed at, no confirmation,
and deleted tags return with their annotation · `U` set or clear the upstream (a
remote's url in the remotes section) · `m` merge into the current branch · `b`
rebase the current branch onto it · `C` compare the selected ref with HEAD ·
`N` in the tags section creates an annotated tag · `/` filter the list by name (`Enter` keeps
it, `Esc` clears it), every list remembers nothing between visits ·
`f` fetch · `p` push the current branch · `P` force-push with
`--force-with-lease` (confirmed) · `l` pull · `r` reload. On a remotes row `f`,
`P`, `l` and `p` target that selected remote (and `l` pulls its branch). The
checked-out branch sits at the top, and deleting it is refused with a sentence instead of git's
error.

Keys, stash: `j`/`k` move · `Enter` peek (two panes: the stash's files, and the
selected file's patch in the same diff view) · `s` new stash — a scope menu
appears: `s` staged only, `t` tracked, `u` untracked too, `m` takes a message
for the chosen scope, `Enter` stashes · `m` new stash with a custom message at
the remembered scope · `b` create and switch
to a branch from the selected stash · `P` copy the selected stash patch · `y`
copy the selected stash reference (`stash@{0}`) · `a`
apply · `p` pop · `d` drop (typed — the only stash action that loses data) ·
`R` rename the message · `u` undo the last drop (`git stash store` puts the
commit back at the top, with its message) · `/` filter the list by message · `r`
reload. Inside the peek: `j`/`k` file · `A` applies just that file's patch · `y`
copies that file's patch · `Y` copies its path · `U` copies the current hunk ·
`|` layout · `Esc` back to the list. The reflog
overlay (`L` in history) can also create a branch at the selected entry (`b`)
or check it out detached (`o`).

Keys, merge: the three columns are ours (`HEAD`), base and theirs — under a
hundred columns the base folds away and the two sides share the screen — with
three lines of shared context above each conflict block — the block under the cursor
is painted, the rest stay dim. `j`/`k`/`g`/`G` move between blocks · `o` ours ·
`t` theirs · `O` all blocks ours · `T` all blocks theirs · `b` both (ours then
theirs) · `B` both reversed (theirs then ours) · `x` neither · `r` base · `u` undo the
decision · `v` select a block range · `w` toggle word emphasis · `s` save to
the file · `m` save and `git add` it (that is what marks it resolved) · `R`
save the file's conflict choices as a named recipe · `A` apply a saved recipe
(`j`/`k`, `Enter`, `d` deletes in the recipes popup) · `e` open the file in
`$EDITOR` · `f` open the fine-merge line picker for the selected block (pick
lines from ours/base/theirs with `space`; `J`/`K` reorder them, `o`/`t`/`r`/`b`/
`x`/`a` pick sides, `Enter` applies, `Esc` cancels) · `E` open the directly
editable result once every block is decided (`Enter` newline, `Ctrl+S`/`F5`
applies, `Esc` cancels) · `n`/`N` next/previous conflicted file · `c`
continue the merge/rebase · `a` abort (asks yes/no — the resolution work goes)
· `Esc` leaves the resolver for Changes without quitting. Modify/delete
conflicts show the surviving side against the deletion, so `o`/`t` can choose
either outcome.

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
`Ctrl+F`/`Ctrl+B` a page, `PageDown`/`PageUp` 10 rows · `Shift+J`/`Shift+K` half a
page · `gg`/`ge` start/end (`G` too)
· `Ctrl+j`/`Ctrl+k` (or `Ctrl+l`/`Ctrl+h`) next/previous change block, landed at the top of the pane with two lines of context above it; `]h`/`[h` and `n`/`p` do the same
· `N` previous search match when a search is active · `Tab` moves the keys back to the list · `z` zoom the patch ·
`n` next match or next hunk · `p` previous hunk · `|` cycle
split ⇄ inline · `>`/`<` eight columns sideways, `Shift+H`/`Shift+L` half a screen, `0` back to
the first column · `/` search · `f` fold/unfold unchanged context · `W` ignore whitespace
(view-only) · `T` wrap long lines · `E` toggle word emphasis · `B` toggle
inline blame · `Y` copy the patch · `U` copy the current hunk patch · `c` copy
the current line · `]/[` with `f` jump to the next/previous changed file (also in
an inspector or stash peek) · `r` reload ·
`Space` stage or unstage the hunk under the cursor · `v` start a line selection
(`Space` stages it, `d` discards it) · `]t`/`[t` cycle open file tabs from the
changes place · `Esc`/`h` back to the list.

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
number. `tests/vscode_diff.rs` asserts the same model-level properties.

Syntax highlighting is enabled by default and uses lazy syntect parsing with
200-line checkpoints, mapped onto the same terminal palette; `--no-syntax` (or
the `F1` setting) turns it off. Goldens are style-stripped, so highlighting
cannot change their bytes.

Headless, for bug reports and snapshots:

```sh
git-diff --frame --keys "j,j,space" /path/to/repo
git-diff --json --no-config /path/to/repo
git-diff --json --keys "2,j" /path/to/repo
```

`--json` prints one pretty JSON object with `repo`, `place`, `focus`, `counts`,
`changes`, `selected`, `history`, `branches`, `remotes`, `tags`, `stash`,
`submodules`, `workspace_tabs`, `merge` and `notice`. It is read-only and works with `--keys`,
which replays real keys, side effects included — `space` stages. Replay it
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
  been restored, and exit 1. The terminal is restored on a panic too, and
  SIGTERM/SIGHUP/SIGINT/SIGQUIT restore raw mode, the main screen, mouse
  reporting and the cursor before exiting `128+signal`, so a crash or external
  kill never leaves a shell in raw mode. Non-UTF-8 file names keep their raw
  bytes for git argv and filesystem access (the display uses replacement
  characters), so stage/discard/diff/delete/hide and history inspection work.

`--frame`, `--json` and `--keys` replay the same code paths, so a bug you can
describe as a keystroke sequence can be reproduced in a plain-text frame or a
JSON snapshot.

## Install

From source (Rust toolchain capable of edition 2024):

```sh
cargo build --release
install -Dm755 target/release/git-diff /usr/local/bin/git-diff
install -Dm644 docs/git-diff.1 /usr/local/share/man/man1/git-diff.1
man git-diff
```

## Development

```sh
cargo fmt --check                  # expect no diff
cargo clippy --all-targets
cargo test                         # unit, golden frames, cycles, writes, merge, sync
sh tools/fixtures/check.sh         # rebuild clean/busy/history/refs fixtures
sh scripts/demo-repo.sh            # repo with every state the view can show
sh scripts/live-smoke.sh           # live tmux: keys, resize, restore
sh scripts/foot-live.sh            # real foot Wayland window: TERM=foot session
sh scripts/signal-live.sh          # SIGTERM/HUP/INT/QUIT restore in tmux + foot
```

The golden runner reads `tests/frames/*.txt` and compares rendered `--frame`
output byte for byte; fixtures are built inside the tests with argv-only git.
Frame snapshots are plain text with no colour and no absolute paths, so they are
identical on any machine. `UPDATE_FRAMES=1 cargo test --test frames` refreshes a
golden after an intentional UI change; inspect the diff before committing it.
