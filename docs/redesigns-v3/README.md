# git-diff redesigns v3 — two clean-sheet TUI directions + VS Code Source Control

A clean-sheet round. Nothing here imports the current app's styles or the v1 / v2
studies: each study is a self-contained HTML file with its own layout, tokens,
typography and behaviour. The brief is still a **minimalist terminal app** — one
static binary, keyboard first, flat cells and colors, no browser widgets, and
**colour 100% from terminal palettes**, never VS Code web hexes.

Open [`index.html`](index.html) for the summary, or open a prototype directly:

- [`01-ticker.html`](01-ticker.html) — dark, dense, whole-file
- [`02-lens.html`](02-lens.html) — light, quiet, one hunk at a time
- [`03-vscode-scm.html`](03-vscode-scm.html) — VS Code Source Control anatomy, terminal palette

All three prototypes are interactive and cover all five places — changes, history,
branches, stash, merge — plus help and commit handling. Ticker has the commit
composer modal, Lens has the index overlay, and the VS Code study keeps the commit
box in the sidebar.

## 01 · Ticker

**Thesis.** Put navigation in three cells at the margin and give the patch the rest
of the terminal.

```
┌ git-diff / main → origin/main ↑2 ↓0                    watched ┐
│ M  src/ui/layout.rs  working  +5 −4           hunk 1/2 | split│
├───┬────────────────────────────────────────────────────────────┤
│ M │ a/src/ui/layout.rs            │ b/src/ui/layout.rs        │
│ A │ ▌ @@ -22,9 +22,10 @@ fn seam  │                            │
│ ─ │ 22 − pub(crate) const GUTTER… │ 22 + pub(crate) const …    │
│ M │ 23   /// one cell of the …    │ 23   /// one cell of the … │
│▌M │ …                             │ …                          │
│ M │                               │                            │
│ ? │                               │                            │
└───┴────────────────────────────────────────────────────────────┘
│ 1 changes 6 │ 2 history 6 │ 3 branches 6 │ 4 stash 3 │ 5 merge 2│
└────────────────────────────────────────────────────────────────┘
```

- **Composition.** A 3-cell status ticker on the left edge, grouped by staged /
  working / untracked; a two-line context head (repo, branch, then active path and
  counts); a full-width split patch; a reverse-video place strip in the bottom mode
  line. New files open as one full-width column.
- **Identity.** Deep ink-blue ground (`#0f1320`), panel steps (`#151a2a`), bone text
  (`#ddd9ce`), one periwinkle accent (`#8f9dff`), green / red only in the patch.
- **The same shell everywhere.** The ticker becomes commits (graph glyphs), refs
  (locals, remotes, tags), stash entries, or conflict blocks. The body becomes the
  commit inspector, branch sheet, stash peek or three-column resolver.
- **Cost.** The ticker carries status glyphs, not names. With many files you step
  with `j/k` or filter with `/`; the selected path is always in the head row. In
  return the patch gets roughly 30 more columns than a sidebar layout.
- **Keys.** `1–5` places · `j/k` item · `n/p` hunk · `h/l` file inside commit or
  stash · `space` stage/unstage file · `c` commit · `/` filter · `|` split/inline ·
  `o b t a` merge sides · `?` help.

## 02 · Lens

**Thesis.** One hunk under the eye, set on paper. Orientation replaces the sidebar.

```
        changes / file 3 of 6 / hunk 2 of 2
        src/ui/layout.rs                              +5 −4
        working / this hunk is only in the working tree
        hunk 2 / 2   ▬▬▬▬  ▭▭  ▭▭  ▭▭  ▭▭       file 3 / 6
        ┌▌ @@ -64,6 +65,7 @@ fn draw(…               inline ┐
        │ 64 64     let chunks = Layout::vertical([         │
        │ 65 65         Constraint::Length(2),               │
        │ 66 −          Constraint::Length(3),               │
        │ 67 +          Constraint::Length(1),               │
        │ …                                                  │
        └────────────────────────────────────────────────────┘
        ▌ unstaged hunk / space stages only this hunk / a stages file
        next  src/ui/layout.rs / hunk 2 of 2                 n
        1 changes 6   2 history 6   3 branches 6   4 stash 3   5 merge 2
```

- **Composition.** A centred reading column (`~952px`, sixteen cells of empty margin
  on each side at desktop). Kicker, path or subject anchor, tick track, one hunk
  card with an inset focus bar, a quiet state line and a "next" pointer. Place names
  are plain text on the bottom mode line, with an ultramarine underline.
- **Identity.** Cool paper (`#efeee8`) and sheet (`#f8f7f2`), blue-black ink
  (`#17232b`), hairline rules, one ultramarine accent (`#2348e0`). It is a light
  terminal palette — rare among TUIs and a strong contrast to the dark direction.
- **Orientation.** The tick track holds one tick per hunk in the current scope
  (file set, commit, stash, branch list or conflict blocks); the active tick stretches
  into the accent. `f` opens a square-edged index sheet with a live filter; `n/p`
  walks hunks, `[ ]` walks files, `J/K` walks commits or stashes.
- **Other places.** They keep the same rhythm: history and stash show one file
  hunk from the selected commit/stash; branches show one branch as a facts sheet
  plus its recent commits; merge shows one conflict block at a time in three light
  columns (`ours / base / theirs`).
- **Cost.** No at-a-glance overview. Good for careful review and hunk staging;
  weaker for bulk triage. The index overlay is the release valve.
- **Keys.** `1–5` places · `n/p` hunk, block or branch · `[ ]` file · `J/K`
  commit or stash · `f` index · `space` stage/unstage hunk · `a` stage/unstage file
  (or both in merge) · `o b t a` merge side · `c` commit · `?` help · `esc` close.

## 03 · VS Code Source Control

**Thesis.** Borrow VS Code's Source Control anatomy wholesale, then pay for it in
terminal cells and a terminal palette. The layout is unmistakably VS Code; nothing
is painted in VS Code web hexes.

```
┌ git-diff — main             ⌕ main — git-diff · origin/main ↑2 ↓0     watched ┐
│⑂6│ SOURCE CONTROL                                  ⟳ ⋯ │ rs layout.rs (Working Tree) × │
│↺ │ ⎇ main                               ↥2 ↧0 ↻        │ rs word.rs (Staged) ×         │
│⎇ │ ┌ Message (ctrl+enter to commit on "main") ─────┐  │ src › ui › layout.rs › fn …   │
│▣ │ └────────────────────────────────────────────────┘  │ layout.rs · Index │ layout.rs · Working Tree │
│⇄ │ ┌ ✓ Commit                              ⌄ ┐          │ ⌄ @@ -22,9 +22,10 @@ fn seam … │
│  │ ▾ STAGED CHANGES 2           − ⋯                   │ 22 − pub(crate) const GUTTER: u16 = 3; │
│  │   rs word.rs        src/diff              M        │ 22 + pub(crate) const GUTTER: u16 = 1; │
│  │ ▾ CHANGES 4              + ⋯                       │ 23    /// One cell of the …            │
│  │ ▌ rs layout.rs      src/ui      + ↶   M            │ …                                      │
│  │   md vscode.md      notes              U           │                                   ▏│
│  │ › GRAPH   › TIMELINE                              │                                   ▕│
├──┴────────────────────────────────────────────────────┴─────────────────────────────────────┤
│ ⎇ main*  ↻  ↥2 ↧0  ⊗0 △0                         Ln 28, Col 9  Spaces: 4  UTF-8  LF  Rust    │
└────────────────────────────────────────────────────────────────────────────────────────────┘
```

- **What is kept from VS Code.** Activity bar with a dirty badge, `SOURCE CONTROL`
  sidebar heading, branch row with sync counts, flat two-line message box, split
  `✓ Commit` button, collapsible `Staged Changes` / `Changes` sections, file rows
  with extension chips, bright basename, dim directory, status letter, and row
  actions (`+`/`−` stage, `↶` discard) on the selected row. The editor half keeps
  file tabs with a top accent, breadcrumb, hunk headers, word-level diff emphasis,
  an overview tick column, Dark+–shaped syntax colouring and the status bar with
  branch, sync, problems, cursor, encoding and language.
- **Terminal adaptations.** No hover, so row actions live on the selected row.
  File icons become extension chips and single-cell glyphs; the minimap becomes a
  column of green / red ticks; popups disappear; Graph and Timeline remain as
  collapsed sections. The commit message and button stay docked in the sidebar.
- **Palette — 100% terminal.** Gruvbox Dark, no VS Code web colours:
  - backgrounds `#1d2021` (shell/sidebar), `#282828` (editor), `#3c3836` (raised)
  - text `#ebdbb2`, bright `#fbf1c7`, dim `#a89984`, faint `#928374`
  - accent orange `#fe8019`; add olive `#b8bb26`; delete red `#fb4934`; modified
    yellow `#fabd2f`; untracked / branch aqua-blue `#8ec07c` / `#83a598`
  - syntax: red keywords, yellow types, green functions and strings, grey italic
    comments, magenta numbers, blue variables
  - diff washes: `#32361a` / `#3c1f1e`; word emphasis `#4f5521` / `#5f2a24`
  - the Commit button and dirty badge use orange with dark ink; the status bar is
    `#3c3836` with an orange branch cell, so blue never sneaks back in from the web.
- **All five places.** The activity bar maps the app's places onto five glyphs:
  `⑂` changes, `↺` history, `⎇` branches, `▣` stash, `⇄` merge. The sidebar and
  editor change together; history and stash reuse the file chips and diff, branches
  get a facts sheet, merge gets a three-column conflict resolver.
- **Keys.** `1–5` places · `j/k` selection · `space` stage/unstage file · `c`
  focus message · `ctrl+enter` commit · `|` split/inline · `h/l` file in commit or
  stash · `o b t a` merge side · `?` help. Tabs, section headers, row actions,
  commit and merge choices are clickable.

## Why these three

| | Ticker | Lens | VS Code SCM |
|---|---|---|---|
| Posture | dense, always-on context | quiet, one thing at a time | familiar IDE Source Control |
| Palette | dark ink-blue + periwinkle | light paper + ultramarine | Gruvbox Dark terminal palette |
| Unit on screen | whole file split patch | one hunk in a reading measure | file patch in tabbed split diff |
| File access | permanent glyph ticker | `f` index overlay + `n/p` / `[ ]` | sidebar sections + tabs |
| Patch width | near full terminal | capped reading measure | editor beside fixed sidebar |
| Best for | scanning, wide diffs, staging files | reading, hunk staging, calm review | VS Code users, small change sets |

## Implementation notes for a real TUI

All three studies stay inside what a terminal can draw:

- Flat backgrounds from terminal palettes only; no gradients, shadows, images or web
  fonts. Ticker, Lens and the VS Code study each name their own terminal palette.
- Single monospace cell grid; hierarchy comes from weight (bold / dim), background
  tone steps and a single accent.
- Box-drawing glyphs, block glyphs (`▌ ▬ ▭ ✓ ● ○ ◆ ▣`), and the standard diff signs.
- Overlays are plain bordered sheets centered over a dimmed (or paper-tinted) screen.
- Narrow terminals: Ticker and the VS Code study fall back from split to inline
  automatically; Lens keeps its reading measure, hides hints and stacks merge columns.

Let the HTML prototypes define the look; the Go TUI can render the same atoms with
`ratatui` and the existing 256-color theme. No behavior change to the git layer is
implied by either direction.
