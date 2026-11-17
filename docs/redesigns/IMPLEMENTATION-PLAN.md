# Implementation plan — three worktree structures, selected in Settings

## Scope

Keep the prototypes in `docs/redesigns/` as the visual specification. Ship the three structures as **one setting** in the existing F1 settings popup — no separate switcher UI, no new theme system, no new palette work.

The place-tab row in the frozen list below was later superseded: the approved
chrome studies in `docs/redesigns/chrome/` move place navigation into a second
footer line, selected by the `chrome` setting. The structure plan itself is
unchanged.

### Frozen (must not change)

| Component | Current home | Rule |
|---|---|---|
| Place tabs + counts | `src/ui/layout.rs:454` `second_header`, `src/ui/layout.rs:405` `header_lines` | Byte-identical text and order in all four structures |
| Command line / footer | `src/ui/layout.rs:602` `footer_line` | Same keys per place and focus; variants add no new keys to it |
| Settings screen | `src/ui/settings.rs` | Same popup behaviour, save-on-change, hints and key map; one extra row |
| Diff view | `src/ui/diff.rs`, `src/diff/view.rs` | Renderer untouched; variants only change the `Rect` it receives |
| Colour | `src/term/theme.rs` | Existing `Palette`/`Theme` only; the mockups' CSS colours are not a contract |

### The only thing being redesigned

The body of `Place::Changes` in `src/ui/layout.rs:126` — currently a fixed three-pane split:

```
sidebar_width()  ->  worktree::draw  |  divider  |  diff::draw
```

This becomes a dispatch on a new config value. The repository data (`Repo`, `Snapshot`, `Row`) and the patch model stay as they are.

## The four structures

| Value | Behaviour | Prototype |
|---|---|---|
| `classic` | Today's single file list beside the diff. Default — preserves current muscle memory and all existing goldens. | current app |
| `section-rail` | Buckets (`Group::{Staged,Changes,Conflicts,Untracked}`) become a narrow navigation pane; the file column shows only the selected bucket; diff unchanged. | `01-section-rail.html` |
| `horizontal-band` | File list rotates into a band above the patch; buckets are inline group labels; diff gets the full body width. | `02-horizontal-band.html` |
| `stacked-workbench` | Two permanent panes — unstaged above, staged below — sharing one cursor; diff unchanged. | `03-stacked-workbench.html` |

Flat/tree (`Config::layout`, `src/cli.rs:7`) stays orthogonal and keeps working inside all four. `z` zoom keeps its meaning: zoom the patch when the diff has focus, zoom the active file pane otherwise; in `stacked-workbench` zoom expands the focused pane and folds the other.

## Phase 1 — configuration and the settings row

1. `src/cli.rs`: add `WorktreeStructure { Classic, SectionRail, HorizontalBand, StackedWorkbench }` with `ValueEnum`, `Serialize`, `Deserialize`, `#[serde(rename_all = "lowercase")]`, following `Layout`. Add `--structure <STRUCTURE>` to `Cli` as a one-off override, mirroring `--layout`.
2. `src/config.rs`: add `pub structure: WorktreeStructure` to `Config` with `Default::default() = Classic`; add it to `Config::merge` so the CLI flag wins; keep `--no-config` read-only behaviour.
3. `src/config.rs`: add `Setting::Structure`; grow `Setting::ALL` from 6 to 7; implement `label` ("file layout"), `short` ("layout"), `hint`, `value`, `next` and `previous` (4 values, so `previous` must step 3 — do **not** reuse the two-value shortcut at `config.rs:187`).
   - The settings popup already sizes itself from `Setting::ALL.len()` (`settings.rs:24`) and renders `inner.height - 1` rows, so seven rows fit a 24-line terminal without a layout change.
4. `src/app.rs:1208` `apply_settings`: when `structure` changes, call `rebuild()` (same path as a flat/tree change) and clear per-structure scroll/hit state. The existing `save_settings()` at `app.rs:1261` persists it; the "saved as you change them" title stays truthful.
5. Update the `Cli { .. }` literal constructors when adding the field: `tests/frames.rs:271`, `tests/frames.rs:1028`, `tests/frames.rs:1055`, `tests/vscode_diff.rs:80`, `tests/perf.rs:124`.

## Phase 2 — make the file list renderable into more than one pane

`src/ui/worktree.rs:15` `draw` currently owns the strip, scroll window and hit map for one rectangle. Extract it without changing what a row looks like:

- `draw_strip(frame, area, app, title)` — reuse for each pane; `section-rail` buckets and `stacked-workbench` panes each get one.
- `draw_rows(frame, area, app, rows: &[Row], cursor: usize, scroll: &mut PaneScroll, hits: &mut Vec<(u16, usize)>)` — the hand-built lines from `worktree.rs:177` `list_lines`, windowed from `worktree.rs:44`. A pane's rows are a slice of `app.rows` filtered by `Group`; the cursor stays a single index into `app.rows`, so all existing actions (`stage`, `discard`, `mark`, group actions from `group_at`, rename, blame) keep working unchanged.
- `PaneScroll { offset, height }` per pane, stored on `App` next to `list_offset`/`list_height` (`app.rs:762`). `keep_cursor_visible` (`app.rs:1596`) runs against the pane that owns the cursor.
- Mouse hit-testing: extend `app.hit_list`/`app.hit_rows` (currently reset at `src/ui/layout.rs:102`) to `Vec<HitArea>` — one per pane — and have the click handler pick the area under the pointer. Keep the existing "click selects, click again opens" rule.

This is the only invasive code change; the row renderer and `with_cursor` stay as written.

## Phase 3 — structure bodies in `src/ui/layout.rs`

Replace the `Place::Changes` arm at `layout.rs:126` with a match on `app.config.structure`:

- `classic` — existing code moved verbatim into `draw_classic`.
- `section-rail` — vertical split `[22..26 cols | 1 | bucket list | 1 | file column | 1 | diff]`; the bucket pane lists `Group::ALL` with counts from `app.counts`; `j/k` in that pane moves a bucket selection (new `App::bucket_cursor`), `Tab` moves between bucket/file/diff. Diff gets `diff::draw` unchanged.
- `horizontal-band` — vertical split `[2 header | band (3–5 rows) | body | 1 footer]`; the band is `Group::ALL` as inline labels plus file chips built from the same `Row::Entry` spans. It needs a horizontal scroll offset (`App::band_offset`) and `h/l` when the band has focus; `j/k` still moves the file cursor.
- `stacked-workbench` — horizontal split `[file column | diff]`; the file column splits vertically into two `draw_rows` panes filtered to `Group::Staged` and to everything else. One cursor; `space`, `x`, `m` act on the row under it as today. The commit composer stays at the bottom of the staged pane, as in the prototype.

All structures keep the divider weight and pane-title accent from `layout.rs:140`, so "which pane owns the keys" stays visible. Narrow terminals: below ~80 columns, `section-rail` narrows its bucket pane to 12, `horizontal-band` wraps to two band rows, `stacked-workbench` gives each pane at least 4 rows and lets the diff take the rest; never let the diff pane drop below the existing `Constraint::Min(10)`.

## Phase 4 — input and state

- `src/app.rs`: add `structure`, `bucket_cursor`, `band_offset`, and per-pane scroll to `App`; initialise from config in `App::new`.
- Key handling: pane cycling and `z` zoom must know which structure is active; `Tab` order changes in `section-rail` (bucket → file → diff). No new keys in the footer; the settings hint line and `?` help (`src/ui/help.rs`) gain one sentence about the active structure.
- Filter `/` and marks remain global; after a filter, rebuild panes from the surviving rows so an empty bucket says so instead of leaving a stale patch. Reuse the existing empty-state strings (`worktree.rs:22`).
- Watcher refresh (`app.rs:1271` `tick`) must restore per-pane scroll and band offset the way it restores diff cursor today.

## Phase 5 — tests, goldens, docs

1. `tests/frames.rs`: add `render_structure(...)` using the new CLI flag and three goldens — `worktree_section_rail.txt`, `worktree_horizontal_band.txt`, `worktree_stacked_workbench.txt` — generated with `UPDATE_FRAMES=1 cargo test`, then inspected and committed. Add one settings golden showing seven rows.
2. Navigation tests in each structure: cursor stays visible after `j/k/gg`, group actions still resolve from the cursor (`S`/`X`), filter and marks survive a structure switch, mouse click maps to the right row, `Tab` reaches the diff, `z` restores.
3. `src/config.rs` tests: round-trip all four values; switching structure does not disturb `layout`, `diff_layout` or `palette`; an unknown value in an old config warns and falls back to `classic` using the existing broken-file path.
4. Verify `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, and the perf test (`cargo test --release --test perf -- --ignored`). Structure switching must add no `git` calls — only row slicing.
5. Docs: `README.md` keys/settings paragraph, `PLAN.md` §1 and §2, man page and `--help` text for `--structure`, plus a short note that the HTML files in `docs/redesigns/` are the visual spec and are not shipped.

## Order of work

Phase 1 → 2 → 3 → 4 → 5. Phase 2 is the risk point; implement `classic` against the extracted renderer first and confirm its golden is unchanged before adding the other three. That gives a safe rollback point: if a structure misbehaves, the default remains byte-for-byte the current app.

## Open decisions to confirm before coding

- `classic` as the default and only persisted value for existing configs (recommended).
- Whether the band's chip row should carry the commit composer inline as in the prototype, or leave composing to the existing `c` composer overlay. Prototype says inline; keeping it inline adds a text input to a new pane and needs its own focus rules.
- Whether `Tab` in `section-rail` cycles three panes (recommended) or two, with bucket selection following the file cursor automatically.
