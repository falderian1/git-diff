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

- **[Polish, S] Graph legend & lane identity** — one-line legend under the
  Graph header naming the branch/ref each lane colour belongs to.
- **[Polish, S] Graph first row alignment** — keep the selected row and
  connector rows aligned when a row's subject wraps/truncates; add a golden
  for a merge-heavy fixture.
- **[Polish, S] Diff toggles** — `w` or header pills for ignore-whitespace,
  word-wrap, and collapse unchanged regions (`f`), keeping whole-file default.
- **[Polish, M] Narrow & accessible** — verify 80×24 layout; colorblind-safe
  mode adding `+`/`-` emphasis and underlines beyond red/green; honor
  `NO_COLOR` everywhere (including tmux captures).
- **[Polish, M] Release packaging** — rebuild `.pkg.tar.zst`/static tarball,
  sync manpage with help, shell completions, checksums, reproducible build.
- **[Polish, S] Error & empty states** — make every failed git call name the
  command, path and next action (refresh/retry/passthrough).

## 1 · Quality of life

- **[QoL, S] Fuzzy jump** — `Ctrl+P` palette for files, commits, branches and
  actions; reuse History filters and tab state rather than new data paths.
- **[QoL, M] Richer History/Graph filters** — filter by branch/ref, commit
  range (`A..B`), date (`--since/--until`), and combine with author/message/
  path/code; show filter chips in header.
- **[QoL, M] Commit composer** — preserve drafts across place switches and
  restarts; editable caret in subject/body; co-author trailers; staged summary
  already present; hint when index has nothing to commit.
- **[QoL, S] External-change notice** — watcher reports which file changed
  and offers `r` refresh/keep cursor, instead of silent redraw.
- **[QoL, S] Resizable panes** — `[`/`]` or divider drag with width saved in
  config; sidebar width remembered per place.
- **[QoL, S] Settings preview** — theme family/mode cycling redraws the
  current screen (already) plus small palette swatch; `F1` search.
- **[QoL, S] Mouse polish** — double-click row opens diff/inspector; tab
  strip wheel switches places; click detail fields to copy sha/ref.
- **[QoL, M] Session restore** — expand session to remember selected commit,
  open file, zoom state, and scroll offsets across restarts.
- **[QoL, S] Help search** — `/` inside `?` overlay; current-place bindings
  first; copy cheat sheet with `y`.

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
- **[Nice, L] Workspace awareness** — submodule list/status, multiple repos
  in one session, per-repo tabs, sidebar switcher.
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
