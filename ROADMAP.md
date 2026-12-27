# git-diff roadmap

A living list of polish, quality-of-life and nice-to-have ideas. Nothing here
is a promise; the graph below shows the order ideas make sense in, not a
release schedule.

```mermaid
flowchart LR
    subgraph NOW["0 · Polish & trust"]
        A1["Graph feel<br/>row-local layout, colours, legend"]
        A2["Diff toggles<br/>whitespace · wrap · fold"]
        A3["Narrow & accessible<br/>80-col, colorblind-safe"]
        A4["Release packaging<br/>binaries, completions, checksums"]
    end

    subgraph NEXT["1 · Quality of life"]
        B1["Fuzzy jump<br/>Ctrl+P files / commits"]
        B2["Filter power<br/>branch · range · date"]
        B3["Composer upgrades<br/>draft, co-authors, body caret"]
        B4["External-change toast"]
        B5["Resizable panes<br/>persisted widths"]
        B6["Theme preview<br/>cycles with live swatch"]
    end

    subgraph LATER["2 · Nice-to-have"]
        C1["Graph modes<br/>diagonal multi-row, lane focus"]
        C2["Diff extras<br/>blame, word toggle, context fold"]
        C3["History power<br/>multi-select, range actions"]
        C4["Merge extras<br/>word merge, per-hunk apply"]
        C5["Workspace<br/>submodules, multi-repo"]
        C6["Integrations<br/>editor line open, CI hints"]
    end

    NOW --> NEXT --> LATER
```

Legend: **S** small (hours–day), **M** medium (days), **L** large (needs a
design pass). Tags: `[QoL]` daily convenience, `[Nice]` delight / edge value,
`[Polish]` correctness or feel.

## 0 · Polish & trust (do first)

- **[Done]** Graph rebuilt as a lane canvas with connector rows, continuous
  strokes, selected-lane highlight and a lane legend naming each lane's ref.
- **[Done]** Graph merge alignment golden (`graph_merge.txt`) and Phase 0
  diff toggles: compact fold (`f`), ignore-whitespace (`W`, read-only view),
  wrap long lines (`T`), opening at the first changed block.
- **[Done]** Narrow/accessibility: 80×24 regression check, colorblind-safe
  setting (`colorblind`, symbols + underlines, no washes), NO_COLOR already
  honored by `auto`.
- **[Done]** Packaging: completions (bash/zsh/fish), manpage synced with help,
  rebuilt release checksums/static tarball/local package.
- **[Done]** Error/empty states name the git command/path and the retry/escape
  next action.

## 1 · Quality of life

- **[Done]** Fuzzy jump, external-change notice, resizable sidebar, settings
  swatch/search, mouse double-click/tab wheel/detail copy, and help search +
  copy.
- **[Done]** Richer History/Graph filters — filter by branch/ref, commit
  range (`A..B`), date (`--since/--until`), and combine with author/message/
  path/code; show filter chips in header.
- **[Done]** Commit composer — preserve drafts across place switches and
  restarts; editable caret in subject/body; co-author trailers; staged summary
  already present; hint when index has nothing to commit.
- **[Done]** Session restore: per-repo place/filter/selected file/open diff/diff
  row; starting outside a repo opens the last remembered repository.
- **[Done]** Session restore (extras) — selected commit, zoom state and
  scroll offsets across restarts.

## 2 · Nice-to-have

- **[Done]** More graph shapes — optional multi-row diagonal connectors
  like `git log --graph` (`|\`, `|/`), branch-lane highlight on hover/select,
  and a graph zoom view; the compact rounded style stays the default.
- **[Done]** Interactive graph range — select two commits with `v`/`V` to
  inspect the range patch, cherry-pick or copy a summary.
- **[Done]** Diff extras — inline blame toggle, word-level emphasis
  toggle, context folding thresholds, copy patch/file/line, jump to next
  changed file, binary/image metadata preview.
- **[Done]** History power — multi-select commits for cherry-pick/revert;
  squash/fixup only behind explicit confirmation; reflog / undo history view.
- **[Done]** Merge extras — word-level merge for fine conflicts, apply
  one side to a selected block range, save conflict resolutions as reusable
  recipes, fine-merge per-line picker with interleaving, directly editable
  result pane.
- **[Done]** Stash enhancements — rename/drop-message edit, preview hunk
  stats without full open, partial stash apply.
- **[Done]** Recent repository switcher (`Ctrl+O` popup, sessions kept per
  repo, list persisted in `repos.toml`).
- **[Done]** Workspace awareness — submodule list/status and persistent
  multi-repo sidebar tabs (`Ctrl+PgUp`/`PgDn` cycle, `Ctrl+W` close, `Ctrl+O`
  picker) saved in `workspace.toml`.
- **[Done]** Integrations (opt-in) — open file at line in `$EDITOR`,
  terminal handoff for interactive rebase, optional CI status line,
  GitLab/GitHub MR link from commit message (never required, no network on
  startup).
- **[Done]** Export/share — copy selected commit as patch/markdown,
  copy graph as text, `--json`/`--frame` examples for scripts and bug reports.

## 3 · Follow-up phases

- **[Done]** File history — `L` in Changes filters History to the selected
  path and jumps there.
- **[Done]** Compare ref — `C` on a branch, remote branch or tag shows its
  changes against HEAD in the range-patch overlay.
- **[Done]** Branch from stash — `b` in Stash prompts a branch name and runs
  `git stash branch`.
- **[Done]** Stash extras — `m` creates a named stash with the remembered
  scope, `P` copies the selected stash patch, and `y` copies a file patch in
  the peek.
- **[Done]** Submodule actions — `u` updates/initialises and `s` syncs the
  selected submodule from the workspace picker.
- **[Done]** Reflog actions — `b` creates a branch at an undo-history entry,
  `o` checks it out detached.
- **[Done]** Resolver bulk choices — `O`/`T` take ours/theirs in every conflict
  block at once.
- **[Done]** Composer recent messages — `Ctrl+R` opens a picker over recent
  commit messages and reuses subject and body.
- **[Done]** Annotated tags — `T` in History/Graph and `N` in the tags section
  prompt for name and annotation.
- **[Done]** Blame navigation — select a line, `y` copies its commit id and
  `Enter` opens that commit in the History inspector.

## 4 · Follow-up phases II

- **[Done]** Filter exclusions — `!word` removes matching paths from the
  Changes filter while include words still all have to match.
- **[Done]** Tag checkout and ref copy — Enter on a tag checks out its commit
  detached; `y` copies the selected branch, remote or tag name.
- **[Done]** File history everywhere — `L` from the inspector file column or
  the blame view filters History to that path.
- **[Done]** Resolver previous file — `N` walks `n`'s conflict order
  backwards, wrapping across all unmerged files.
- **[Done]** Reversed union — `B` takes theirs then ours as an ordered custom
  resolution, including for the active block range.
- **[Done]** Redo commit — `Ctrl+Y` restores the last soft-undone commit while
  HEAD and the index still match, and refuses safely otherwise.
- **[Done]** Editor tab cycling — `]t`/`[t` walks open file tabs with wrap.
- **[Done]** Scope-menu named stash — `m` inside the stash scope menu prompts
  for a message while preserving the just-chosen scope.
- **[Done]** List patch copy — `Y` copies the staged, worktree or untracked
  file patch without opening the diff pane.
- **[Done]** Quick author filter — `A` in History/Graph filters by the
  selected commit's author with no prompt.

## 5 · Follow-up phases III

- **[Done]** CLI repository lifecycle — `--repo PATH` overrides the target,
  `--init` initialises a new repository before opening it, and `--clone URL`
  clones into PATH and opens the result.
- **[Done]** Reset settings — `R` in the F1 popup resets all stored settings to
  defaults and applies them live.
- **[Done]** Backward search — `N` walks previous search matches (or previous
  hunks when no query is active) in diffs and the inspector.
- **[Done]** Hunk copy — `U` copies the current hunk as a standalone patch from
  a diff, inspector, or stash peek.
- **[Done]** Tag delete undo — `u` recreates the last deleted tag with its
  annotation intact.
- **[Done]** Recent repo cleanup — `d` removes a non-current repository from
  the `Ctrl+O` recent list and persists `repos.toml`.
- **[Done]** Stash copy details — `y` copies the selected stash reference and
  `Y` in the peek copies the selected file path.
- **[Done]** Selected-remote sync — in the remotes section `f`, `P`, `l`, and `p`
  act on the selected remote (pull also names its branch).
- **[Done]** File stepping everywhere — `]f`/`[f` cycles files in the commit
  inspector and stash peek as well as Changes.
- **[Done]** Composer line editing — `Ctrl+U` clears the active field and
  `Ctrl+W` deletes the previous word.

## Non-goals

- Reimplementing Git objects/merge algorithms — keep shelling out to `git`
  argv-only, no shell, no network calls unless an explicit user action asks.
- Becoming a full IDE — file editing, staging from arbitrary editors, and
  network hosting stay in their tools; this remains the terminal SCM view.

## How to pick

1. Anything that fixes a wrong/misleading frame or broken terminal restore.
2. Anything that makes a daily action one keystroke shorter.
3. Anything that adds delight without widening the default screen or slowing
   startup / large diffs.
