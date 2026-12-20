# Redesigns v2 — plan

v1 (`docs/redesigns/`) is rejected as a whole. This folder replaces it with
three compositions that differ in kind, not in chrome.

## Why v1 failed

- **Variant sprawl.** 4 worktree structures × 3 chromes × 4 frame styles ×
  3 focus styles. Every combination is legal, so none of them is a design;
  picking one is a settings decision, not an identity.
- **Frozen chrome.** Every study kept the same tab bar and footer and only
  shuffled the body. The experiments never touched the expensive parts:
  5 reserved rows and a patch squeezed to ~55% width at 120 columns.
- **Borders as separation.** Every pane edge, tab and header carried a 1px
  rule. At terminal size that reads as noise; with everything the same grey,
  nothing is louder than anything else — busy and flat at once.

## Shared tokens (all three directions)

ANSI-256-realistic, terminal-honest. No gradients or shadows inside the frame.

| Token | Value | Job |
|---|---|---|
| bg0 | `#0f1115` | seams/gaps between panels |
| bg1 | `#14171d` | base surface (the diff) |
| bg2 | `#1a1e26` | panel surface (files, status) |
| bg3 | `#242b3a` | raised (selection, active tab) |
| ink | `#dfe4ee` | primary text |
| dim | `#98a2b5` | secondary text |
| faint | `#5d6678` | numbers, stats, hints |
| amber | `#e2a63d` | **the current thing only** — one per screen |
| green/red | `#6fae6a` / `#d96a5f` | diff body only, never chrome |
| blue | `#6aa9e0` | untracked marker only |

Separation is by tone step (bg0/bg1/bg2 adjacent), never by drawn rules.
The one exception is a functional seam inside a split diff.

## The three compositions

### A. Spine — `01-spine.html` (recommended)

Places become a 7-column rail at the left edge (number, name, count stacked).
Files narrow to 36ch (name + stats). The patch takes the remaining ~62%.

- Proportions at 120×40: rail 7, files 36, diff ~74 wide × 38 rows.
- The rail is the loud element; everything else is quiet.
- Place switching keeps one fixed spatial target — the rail never moves.
- Cost: file stats lose detail at narrow widths; the rail showing names
  costs vertical room the counts could use. History/merge places reuse the
  same rail, files column becomes their list.

### B. Patch-first — `02-patch-first.html`

Files become editor-style tabs under a one-line place tab bar. The diff owns
the full width and 36 of 40 rows.

- Best for reading large patches; worst for >50 changed files (tabs scroll,
  sections collapse to a letter + stat per tab).
- One amber underline carries all navigation state.
- Cost: section structure (stage/discard whole section) loses its visible
  home; marks and multi-select need a different affordance.

### C. Stream — `03-stream.html`

No panes. One column capped at a readable width: section heads, file rows,
and the selected file's unified patch expanded inline under its row —
`git log -p` as the layout model.

- Navigation and reading are the same motion; zero split-view complexity.
- Cost: unified only (no side-by-side), and wide terminals waste columns
  past the cap. Long patches push following sections off-screen.

## What choosing one means for the code

Whichever direction wins, the variant settings collapse:

- `WorktreeStructure` (4 values), `Chrome` (3), `FrameStyle` (4) and
  `FocusStyle` (3) go away or shrink to the chosen composition's one axis.
- `src/ui/layout.rs` stops being a general frame builder and becomes the one
  chosen frame; per-place bodies keep their own renderers.
- Palette work: retune `src/term/theme.rs` to the token table above (both
  dark and light variants), keep the semantic added/removed colours.
- Goldens in `tests/frames/` regenerate wholesale — that is expected, do it
  in one commit per direction so the diff stays reviewable.

## Recommendation

A (Spine). It is the only one that keeps every current capability — sections,
marks, split view, mouse hit areas — while fixing the two complaints that
matter: the patch finally dominates the screen, and exactly one element
(the active rail cell) is loud. B is better purely for reading; C is the
boldest and the riskiest.
