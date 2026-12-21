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
- **[QoL, M] Richer History/Graph filters** — filter by branch/ref, commit
  range (`A..B`), date (`--since/--until`), and combine with author/message/
  path/code; show filter chips in header.
- **[QoL, M] Commit composer** — preserve drafts across place switches and
  restarts; editable caret in subject/body; co-author trailers; staged summary
  already present; hint when index has nothing to commit.
- **[Done]** Session restore: per-repo place/filter/selected file/open diff/diff
  row; starting outside a repo opens the last remembered repository.
- **[QoL, M] Session restore (extras)** — selected commit, zoom state and
  scroll offsets across restarts.

## 2 · Nice-to-have

- **[Nice, M] More graph shapes** — optional multi-row diagonal connectors
  like `git log --graph` (`|\`, `|/`), branch-lane highlight on hover/select,
  and a graph zoom view; keep the current compact rounded style as default.
- **[Nice, M] Interactive graph range** — select two commits with `v`/`V` to
  inspect the range patch, cherry-pick or copy a summary.
- **[Nice, M] Diff extras** — inline blame toggle, word-level emphasis
  toggle, context folding thresholds, copy patch/file/line, jump to next
  changed file, binary/image metadata preview.
- **[Nice, M] History power** — multi-select commits for cherry-pick/revert;
  squash/fixup only behind explicit confirmation; reflog / undo history view.
- **[Nice, M] Merge extras** — word-level merge for fine conflicts, apply
  one side to a selected block range, save conflict resolutions as reusable
  recipes.
- **[Nice, S] Stash enhancements** — rename/drop-message edit, preview hunk
  stats without full open, partial stash apply.
- **[Done]** Recent repository switcher (`Ctrl+O` popup, sessions kept per
  repo, list persisted in `repos.toml`).
- **[Nice, L] Workspace awareness** — submodule list/status and optional
  multi-repo sidebar/tabs still open.
- **[Nice, L] Integrations (opt-in)** — open file at line in `$EDITOR`,
  terminal handoff for interactive rebase, optional CI/branch status line,
  GitLab/GitHub MR link from commit message (never required, no network on
  startup).
- **[Nice, S] Export/share** — copy selected commit as patch/markdown,
  copy graph as text, `--json`/`--frame` examples for scripts and bug reports.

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
