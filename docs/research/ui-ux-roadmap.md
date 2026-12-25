# UI/UX roadmap for `git-diff`

Scope and method (2026-12-24): read-only audit of the working tree on branch
`gui` (`29235ee` plus uncommitted changes): TUI (`src/ui/`, `src/term/`,
`src/app*`, `src/config.rs`, `src/session.rs`, `src/lib.rs`), optional eframe
GUI (`src/gui.rs`, `src/gui/places.rs`, `src/bin/git-diff-gui.rs`), docs/design
history (`README.md`, `ROADMAP.md`, `docs/redesigns*/`, `docs/gui-designs/`),
tests and CI. Verified by reading code, docs, tests and git state; the app was
not launched and tests were not re-run here. OpenCodeRAG (Ollama down) and
vision description of `docs/design/*.png` (provider refused) were unavailable,
so screenshots were not used as evidence. Current visual intent is
`docs/redesigns-v3/03-vscode-scm.html` (`README.md:207-219`); GUI is
GitLab-style (`src/gui.rs:1-3`, `docs/gui-designs/index.html`), opt-in behind
`gui` (`Cargo.toml:20-26,43-51`). This plan complements, not duplicates,
`ROADMAP.md`.

## Current UX audit

**First run / onboarding.** Strength: first visit shows one footer line
`new here? ? lists the keys · : runs a command` (`src/app.rs:2121-2122`);
`?`/`F2` is contextual help with fuzzy search and `y` copy
(`src/ui/help.rs:1-6,210-269,303-319`); `:` opens the fuzzy palette
(`src/ui/palette.rs:26-151`); GUI falls back to a repo picker with recents
(`src/gui.rs:3903-4081,4088-4096`). Pain: onboarding is a single transient
line, absent with `--frame` (`src/app.rs:2071,2121-2122`), and GUI deletes the
notice without replacement (`src/gui.rs:386-392`); GUI is undocumented in
`README.md` and `ROADMAP.md` (only `packaging/README.md:15-17`); TUI draws a
VS Code-style command center (`src/ui/layout.rs:367-380`) with no hit target
(hits only at `src/app.rs:1718-1722`) while the GUI search box is clickable
(`src/gui.rs:2456-2480`).

**Changes -> diff -> stage -> commit.** Strength: TUI mirrors VS Code SCM:
staged/changes/conflicts/untracked sections, per-row `[+] [×]` and per-section
actions (`src/ui/worktree.rs:15-24,230-404`); hunk/line/partial staging, undo
discard, composer counter/co-authors/drafts (`src/ui/commit.rs:43,494-514`);
queued writes and `F3` job log (`README.md:308-322`). Pain: footer hints are
long fixed strings (`src/ui/layout.rs:2127-2135`), sidebar hint is clipped to
width (`src/ui/layout.rs:511-532`); palette deliberately lists only 22
commands (`src/ui/palette.rs:26-135`), omitting stage/unstage/discard, pull,
branch, stash and merge actions that VS Code's palette exposes
([VS Code staging](https://code.visualstudio.com/docs/sourcecontrol/staging-commits));
GUI commit box is parallel local state (`src/gui.rs:346-362,2754-2862`) with
no subject counter/co-authors, and GUI never calls `App::save_session` (TUI
calls it at `src/lib.rs:203`; no call in `src/gui.rs`). GUI diff supports
split/inline, stage hunk/selection, fold, wrap, find, reload, copy path
(`src/gui.rs:3078-3416`), but lacks editor tabs (TUI `src/ui/diff.rs:56-157`;
`tests/cycles.rs:1138`), minimap, inline blame, whitespace toggle and copy
line/patch.

**History / graph.** Strength: TUI filters message/author/path/code plus
branch/range/date (`src/ui/help.rs:110-128`), marks, squash/fixup, reflog,
reset/checkout/branch/tag/cherry-pick/revert; Graph has lanes, legend and
detail pane (`src/ui/graph.rs:20-58,395-540`). Pain: GUI History offers four
filters only (`src/gui/places.rs:244-263`) vs TUI `B/R/D`
(`src/ui/help.rs:116`; model `src/git/log.rs:56-61`); GUI Graph is the history
list with lane glyphs (`src/gui/places.rs:374-396`) without legend/detail;
GUI overlay renderer handles Prompt/Confirm/Scope/Reset/CommitMenu/Hidden/
Blame/Jobs/Repos/Composer but no `Overlay::Reflog` (`src/gui.rs:1218-2005`),
so reflog (`L`, `src/ui/help.rs:123`) is TUI-only.

**Branches / sync.** Strength: TUI local/remotes/tags, checkout,
rename/delete/undo delete, upstream, merge/rebase, fetch/pull/push/
force-with-lease, background progress and terminal hand-off
(`README.md:246-258,294-310`; `src/ui/branches.rs:21-150`); GUI exposes the
same families via toolbar buttons (`src/gui/places.rs:646-790`). Pain: GUI top
bar only disables sync buttons while syncing (`src/gui.rs:2483-2529`), with no
persistent progress/operation cells (TUI has them at
`src/ui/layout.rs:335-361`); TUI handles `take_passthrough()` for git
credential/host-key prompts (`src/lib.rs:163-176`), GUI never does (no call
site), leaving prompt-requiring sync without handoff.

**Stash.** Strength: TUI scope menu, two-pane peek, apply/pop, typed drop,
undo drop, actionable empty state (`src/ui/stash.rs:58-68`;
`README.md:260-268`); GUI has New stash/Apply/Pop/Drop/Undo drop/Filter/peek
buttons and empty states (`src/gui/places.rs:1075-1165`). No journey-specific
gap beyond global GUI issues.

**Merge / conflicts.** Strength: TUI three columns ours/base/theirs, base from
index stages, `o/t/b/x/r/u`, save/save+stage, editor, continue/abort with
confirm, base folds below 100 cols (`src/ui/merge.rs:61-168`;
`README.md:268-278`); GUI has block list, choices, Unresolve, Save/Save+stage,
Continue/Abort, Next file, Editor (`src/gui/places.rs:1430-1793`), reusing
`App` confirmations (`src/gui.rs:1224-1420`). Pain: GUI merge is mouse-only;
detail columns have no documented narrow fallback beyond the fixed minimum
window size.

**Discovery / help / settings / palette.** Strength: TUI settings popup is
live, searchable, saved on change, read-only under `--frame`/`--no-config`,
with theme swatch (`src/ui/settings.rs:1-6,48-231`; `tests/frames.rs:1463,3101-3115`);
12 settings (`src/config.rs:127-154`); GUI palette reuses TUI commands via
key replay (`src/gui.rs:522-553,948-1052`). Pain: GUI exposes only
DiffLayout/Syntax/Watch of 12 (`src/gui.rs:896`), so theme/mode/colorblind/
focus/minimap/word emphasis/inline blame/fold context are unreachable; GUI
palettes are hard-coded light/dark from system theme (`src/gui.rs:72-116,2039,3813-3871`)
and ignore `config.theme`/`mode`/`colorblind`; GUI help calls TUI
`plain_text()` (`src/gui.rs:1054-1109`; `src/ui/help.rs:303-319`) and lists
keys GUI does not handle, with substring-only search and no copy; sidebar
width is not a setting (`src/config.rs:127-154`), only `{`/`}`/drag/TOML
(`src/ui/help.rs:38`).

**Errors / feedback / empty states.** Strength: TUI distinguishes refusals,
git failures and environment failures, keeps composer text and full output in
`F3` (`README.md:366-390`); confirmations name target/count and reset-hard
types the sha (`README.md:312-320`); specific empty states
(`src/ui/worktree.rs:103-115`, `src/ui/history.rs:64-69`,
`src/ui/graph.rs:223-228`, `src/ui/stash.rs:58-68`,
`src/ui/layout.rs:1305-1307`). Pain: GUI notices are non-interactable toasts
auto-cleared after 4 s with no history (`src/gui.rs:2007-2033,2043-2056`);
TUI notices persist until next key (`src/app.rs:4273-4277`); GUI never renders
`external_notice` (set at `src/app.rs:3399`) and hides operation state outside
Merge (`src/gui/places.rs:1434-1454`).

**Keyboard / mouse / narrow / accessibility.** Strength: TUI is keyboard-first
and mouse-aware with click tests (`tests/cycles.rs:1207,1309,1356,1459,1541,1580,1711`);
style-stripped 120x40 goldens (`tests/frames.rs:1-10`, `src/lib.rs:39-40`);
80x24/12x4 tests (`tests/cycles.rs:447-478,1737,1881`); diff colorblind mode
(`src/ui/diff.rs:838-860,1107-1123`); `NO_COLOR` honored by `auto`
(`src/term/theme.rs:31-43,1438-1445`). Pain: GUI has no global keyboard
navigation—only Esc, palette arrows/Enter, Cmd/Ctrl+,/P/O/R, F1-F3, 1-6 and
modal Enter (`src/gui.rs:2066-2150`); all else is mouse buttons replaying keys
(`src/gui.rs:3317-3386`), failing keyboard-only use
([WCAG 2.1.1](https://www.w3.org/TR/WCAG22/#keyboard)) while GUI help claims
keyboard shortcuts. Custom-painted GUI controls (`allocate_exact_size` +
`Sense::click` + painter, `src/gui.rs:2560-2627,2908-3076`;
`src/gui/places.rs:363-467`) never call `Response::widget_info/labelled_by`
([egui Response](https://docs.rs/egui/latest/egui/response/struct.Response.html)),
despite egui's AccessKit tree
([egui accessibility](https://docs.rs/egui/latest/egui/accessibility/index.html)).
Measured GUI palette contrast (`src/gui.rs:72-116`): light `faint` 2.54:1,
light `muted` on subtle 4.43:1, `line` borders 1.25:1, dark `faint` 3.77:1
vs WCAG 1.4.3/1.4.11 targets ([WCAG 2.2](https://www.w3.org/TR/WCAG22/#contrast-minimum));
TUI VS Code light `faint` #a8a8a8 on #f3f3f3 is ~2.1:1, `dim` ~4.1:1
(`src/term/theme.rs:331-351`), used for hints (`src/ui/layout.rs:530`).
`colorblind` is diff-only (`src/term/theme.rs:178-179`; `src/config.rs:203`);
GUI has none. GUI file-row stage/discard hit zones are 20-22 px wide
(`src/gui.rs:2908-3076,3065-3075`) below WCAG 2.5.8 24x24
([WCAG 2.2](https://www.w3.org/TR/WCAG22/#target-size-minimum)); GUI window
min is 1040x640 with fixed 9.5-17 px fonts and no zoom
(`src/gui.rs:3868-3891,4122-4136`), fonts read from system Noto paths
(`src/gui.rs:3757-3812`). Validation gap: `--frame` fixed 120x40 with no size
flag (`src/cli.rs:36-67`, `src/lib.rs:39-40`); only 80x24 assertion checks two
strings (`tests/cycles.rs:465-478`); goldens are style-free
(`tests/frames.rs:1-10`); no test/CI builds `gui`
(`.github/workflows/ci.yml:35-48`; no GUI reference in `tests/`).

## UX principles / north star

1. **Terminal-first, keyboard-complete, mouse-welcome** — every action has a
   key path; every visible control is truthful and clickable.
2. **VS Code muscle memory where it pays** — staged/changes, inline/split diff,
   palette, contextual help; divergences documented, not accidental
   ([VS Code SCM](https://code.visualstudio.com/docs/sourcecontrol/overview)).
3. **Safe and reversible by default** — destructive actions name their target,
   ask proportionally to risk, and undo when data allows (`README.md:312-320`).
4. **One mental model across TUI and GUI** — same places, labels, states,
   settings and shortcut vocabulary; the GUI may be easier, never a different app.
5. **Transparent git work** — show what git is doing, where it failed and the
   next recoverable action; never hide state in transient UI.
6. **Accessible by construction** — colour never carries meaning alone; meet
   WCAG 2.2 AA expectations for contrast/targets/focus; survive narrow/small
   screens; honor `NO_COLOR`/colorblind ([WCAG 2.2](https://www.w3.org/TR/WCAG22/),
   [NO_COLOR](https://no-color.org/)).

## Roadmap

Effort S = hours-1 day, M = days, L = design pass; impact is for the journey above.

### Now (0-2 weeks): parity blockers, trust, discoverability, test rails

**N1 — GUI keyboard model and truthful help**
- **Problem / outcome** — GUI help advertises TUI keys GUI does not handle (`src/gui.rs:1054-1109,2066-2150`; `src/ui/help.rs:303-319`); make every journey keyboard-completable and help truthful.
- **Surfaces / effort / impact** — GUI · M · High.
- **Scope** — global key dispatch in `GuiApp::ui` (move/open/stage/unstage/discard/commit/places/back/help/palette) with text-focus guards; GUI-aware help table or mark TUI-only rows; focus traversal and visible focus indicator.
- **Acceptance** — keyboard-only script completes changes->diff->stage->commit, history->inspect, branches->checkout, merge->resolve; every GUI help row works; no TUI-only key shown.
- **Dependencies / risks** — egui focus/ID handling; never steal keys from text fields.
- **Sources** — `src/gui.rs:1054-1109,2066-2150`; `src/ui/help.rs:210-238`; [WCAG 2.1.1](https://www.w3.org/TR/WCAG22/#keyboard).

**N2 — GUI settings, theme and colorblind parity**
- **Problem / outcome** — GUI shows 3/12 settings and hard-coded palettes (`src/gui.rs:896,2039,3813-3871`; `src/config.rs:127-154`); same preference model and accessibility options must work in both surfaces.
- **Surfaces / effort / impact** — GUI + shared config · M · High.
- **Scope** — render all `Setting::ALL` rows with search + live swatch in `show_settings`; apply theme/mode/colorblind/word_emphasis/inline_blame/fold_context/minimap/focus/sidebar width in GUI; settings search.
- **Acceptance** — changing any F1 setting saves to `config.toml` and updates GUI immediately; colorblind removes GUI diff washes; theme/mode restyles GUI; search filters rows.
- **Dependencies / risks** — choose GUI palette derivation vs token mapping (open question 2).
- **Sources** — `src/gui.rs:824-946,3813-3871`; `src/ui/settings.rs:23-231`; `src/config.rs:127-319`.

**N3 — GUI session, status and feedback parity**
- **Problem / outcome** — GUI never saves sessions or renders `external_notice`, and notices expire after 4 s (`src/gui.rs:2007-2056`; `src/app.rs:3399`; `src/lib.rs:203`); make GUI stateful and transparent about git work.
- **Surfaces / effort / impact** — GUI · M · High.
- **Scope** — call `save_session` on exit/state change; route sidebar composer through shared draft; add status cells for operation/running-queued jobs/watcher/upstream; render `external_notice`; dismissible notices mirrored into job log; handle `take_passthrough` or clear terminal-recovery action.
- **Acceptance** — close/reopen restores place, selection, diff and draft; disk change and sync progress visible/cancellable; failed sync keeps full output after 4 s.
- **Dependencies / risks** — eframe close hook; avoid duplicating TUI status semantics.
- **Sources** — `src/gui.rs:2007-2056`; `src/app.rs:2347-2460,3399`; `src/lib.rs:163-176,203`; `tests/frames.rs:272-307`.

**N4 — GUI parity for already-implemented App behaviour**
- **Problem / outcome** — reflog, branch/range/date filters, marks/squash/fixup, editor tabs and diff toggles exist in App/TUI but not GUI (`src/gui.rs:1218-2005`; `src/gui/places.rs:240-263`; `src/ui/help.rs:110-145`); GUI users should not lose capability.
- **Surfaces / effort / impact** — GUI · M · Medium.
- **Scope** — add history B/R/D filters and reflog overlay; marks/squash/fixup with same confirmations; editor tabs (preview/pin/close); diff copy line/patch/path, whitespace ignore, minimap, inline blame; blame/hidden buttons.
- **Acceptance** — every TUI help action has a GUI entry point or is explicitly marked TUI-only; parity checklist covered by tests.
- **Dependencies / risks** — add `Overlay::Reflog` rendering; reuse App handlers instead of reimplementing.
- **Sources** — `src/gui.rs:1218-2005`; `src/gui/places.rs:216-487`; `src/ui/diff.rs:56-157`; `src/ui/help.rs:110-145`.

**N5 — Truthful TUI chrome and width-aware hints**
- **Problem / outcome** — header command center looks clickable but is dead, and fixed footer hints clip at narrow width (`src/ui/layout.rs:367-380,511-532,2127-2135`); show only truthful controls and prioritize hints at 80 columns.
- **Surfaces / effort / impact** — TUI · S/M · Medium.
- **Scope** — clicking header box opens palette/jump; priority-ordered footer hint segments fitted to width with overflow cue; sidebar hint fits or hides cleanly.
- **Acceptance** — click opens palette; at 80x24 highest-priority hints are untruncated across places; clipped hints always show an overflow cue.
- **Dependencies / risks** — recompute hit geometry on resize.
- **Sources** — `src/ui/layout.rs:367-380,1986-2165`; `src/app.rs:1718-1722`.

**N6 — First-run onboarding for TUI and GUI**
- **Problem / outcome** — onboarding is one footer line and absent in GUI (`src/app.rs:2121-2122`; `src/gui.rs:386-392`); a newcomer should stage, review, commit and discover help/palette in under a minute.
- **Surfaces / effort / impact** — Both · M · High.
- **Scope** — dismissible first-visit welcome panel (clean/busy repo) listing review diff, stage, commit, help, palette; equivalent clickable GUI panel; README GUI section and quick start; keep existing notice fallback.
- **Acceptance** — welcome shows on first launch and not on second; Esc/Enter dismisses; scripted test completes first commit without external docs; tiny terminals stay usable.
- **Dependencies / risks** — keep non-modal on tiny sizes.
- **Sources** — `src/app.rs:2071-2122`; `src/gui.rs:386-392`; `README.md:1-58`.

**N7 — Accessibility baseline for both surfaces**
- **Problem / outcome** — GUI custom controls lack accessible names, contrast/targets fail WCAG, no zoom; TUI colorblind is diff-only and light themes fail contrast (`src/gui.rs:72-116,2908-3076,3757-3891`; `src/ui/diff.rs:838-860`; `src/term/theme.rs:331-351`); make both usable with keyboard, low vision and colour-vision deficiency.
- **Surfaces / effort / impact** — Both · M/L · High.
- **Scope** — AccessKit names/roles/descriptions via `widget_info`/`labelled_by`; palette contrast >=4.5:1 text and >=3:1 UI; targets >=24x24; focus ring; GUI zoom/text scale; extend colorblind beyond diff or add high-contrast preset; fix light theme faint/dim.
- **Acceptance** — WCAG 2.2 1.4.1/1.4.3/1.4.11/2.4.7/2.5.8/4.1.2 audit checklist passes; AccessKit tree names all controls; colorblind affects every colour-coded signal.
- **Dependencies / risks** — every custom-painted control needs semantic info; verify via egui_kittest accessibility queries ([egui_kittest](https://docs.rs/egui_kittest/latest/egui_kittest/)).
- **Sources** — `src/gui.rs:72-116,2560-2627,2908-3076`; `src/term/theme.rs:178-179,331-351`; `src/ui/diff.rs:838-860`; [WCAG 2.2](https://www.w3.org/TR/WCAG22/); [NO_COLOR](https://no-color.org/).

**N8 — UX regression rails: sizes, styles, GUI CI**
- **Problem / outcome** — no CLI narrow snapshots, style-free goldens, zero GUI build/test (`src/cli.rs:36-67`; `tests/frames.rs:1-10`; `.github/workflows/ci.yml:35-48`); make UX/accessibility claims testable.
- **Surfaces / effort / impact** — Both · M · High leverage.
- **Scope** — optional `--frame --size WxH` (or test hook) + 80x24 goldens per place/overlay; style assertions for NO_COLOR/colorblind/theme pairs; CI job building/testing `--features gui` with egui_kittest snapshots + AccessKit assertions; contrast unit test.
- **Acceptance** — CI fails on 80x24 layout, colorblind wash, GUI compile or unlabeled-control regressions; new tests run in CI.
- **Dependencies / risks** — GUI headless rendering; keep GUI tests feature-gated.
- **Sources** — `src/lib.rs:39-40,98-115`; `tests/cycles.rs:447-478`; [TestBackend](https://docs.rs/ratatui/latest/ratatui/backend/struct.TestBackend.html); [egui_kittest](https://docs.rs/egui_kittest/latest/egui_kittest/).

### Next (2-6 weeks): daily-flow polish and one design system

**X1 — GUI responsive layout and text scaling**
- **Problem / outcome** — min 1040x640 and fixed 9.5-17 px text, no zoom (`src/gui.rs:3868-3891,4122-4136`); GUI must work on small laptops and with OS scaling.
- **Surfaces / effort / impact** — GUI · M · Medium.
- **Scope** — responsive collapse (sidebar drawer, stacked diff, merge columns fold like TUI <100 cols); Ctrl+/- zoom persisted; respect DPI; test 800x600 and 200%.
- **Acceptance** — all places usable at 800x600/200% without clipping; zoom survives restart.
- **Dependencies / risks** — fixed layout constants in diff header/merge need audit.
- **Sources** — `src/gui.rs:3078-3416,3868-3891,4122-4136`; `src/ui/merge.rs:61-168`.

**X2 — Command palette as complete action index**
- **Problem / outcome** — 22 commands omit stage/discard/pull/branch/stash/merge (`src/ui/palette.rs:26-135`); match VS Code's palette expectation ([VS Code staging](https://code.visualstudio.com/docs/sourcecontrol/staging-commits)) so any action is findable by name.
- **Surfaces / effort / impact** — Both (shared COMMANDS) · M · Medium.
- **Scope** — add place-aware actions for staging/discard, pull, branch create/checkout/merge/rebase, stash push/apply/pop/drop, merge choices; group by category; recents; destructive actions keep confirmations.
- **Acceptance** — every safe help action has a palette entry; destructive commands still confirm; palette scrolls at 80x24.
- **Dependencies / risks** — actions needing arguments require follow-up prompt flow.
- **Sources** — `src/ui/palette.rs:1-151`; `src/ui/help.rs:29-205`; `src/gui.rs:522-553`.

**X3 — GUI diff workflow parity**
- **Problem / outcome** — GUI lacks editor tabs, minimap, inline blame, whitespace toggle, copy line/patch/path (`src/gui.rs:3078-3416`; TUI tabs `src/ui/diff.rs:56-157`); multi-file review and precise staging should feel equal to TUI.
- **Surfaces / effort / impact** — GUI · M · Medium.
- **Scope** — tab strip preview/pin/close; keyboard previous/next file; copy actions; whitespace toggle; optional minimap/inline blame; clearer line-selection affordance.
- **Acceptance** — open 3 files, switch tabs by keyboard/mouse, copy patch, stage selected lines; model properties match `tests/vscode_diff.rs`.
- **Dependencies / risks** — keep tab state in shared App/model, not GUI-only.
- **Sources** — `src/gui.rs:3078-3416`; `src/ui/diff.rs:56-157`; `tests/vscode_diff.rs`.

**X4 — Sync, auth and progress UX**
- **Problem / outcome** — GUI has no progress/operation chrome or credential handoff; TUI relies on footer + alternate-screen handoff (`src/gui.rs:2483-2529`; `src/lib.rs:163-176`); sync should never look stuck or unanswerable.
- **Surfaces / effort / impact** — Both · M · Medium.
- **Scope** — shared sync state strip (operation/progress/cancel); GUI handoff or external-terminal action; success/failure summaries in job log; retry.
- **Acceptance** — simulated prompt-required remote gives actionable handoff in both; progress/cancel work; failure output survives toast timeout.
- **Dependencies / risks** — platform-specific spawning; keep no-network-on-startup (`ROADMAP.md:102-107`).
- **Sources** — `src/gui.rs:2483-2529`; `src/lib.rs:163-176`; `src/git/sync.rs`; `tests/sync.rs`.

**X5 — Conflict resolver guidance and safety**
- **Problem / outcome** — GUI resolver is mouse-only; neither surface previews the chosen result before saving or names ours/theirs branches (`src/ui/merge.rs:61-168`; `src/gui/places.rs:1430-1793`); make resolution understandable and safer.
- **Surfaces / effort / impact** — Both · M · Medium.
- **Scope** — branch/commit names for ours/theirs, inline preview of chosen text, unresolved blocker count before Continue, same choices/narrow rules both surfaces.
- **Acceptance** — choice updates preview; Continue refuses with count and filename; keyboard and mouse resolve a 2-block conflict in both.
- **Dependencies / risks** — UI reads existing resolver model; no git semantic changes.
- **Sources** — `src/ui/merge.rs:61-168`; `src/gui/places.rs:1430-1793`; `src/merge/mod.rs`; `tests/merge.rs`.

**X6 — Error, empty-state and diagnostics harmonization**
- **Problem / outcome** — TUI has a three-class error model and actionable empty states (`README.md:366-390`); GUI reduces errors to transient toasts and lacks external-change feedback; same wording/next action everywhere, one-step bug reporting.
- **Surfaces / effort / impact** — Both · S/M · Medium.
- **Scope** — shared copy table for refusals/empty states; GUI "Notifications" in job log; "Copy diagnostics" (config summary + frame/screenshot path) both apps; issue template guidance.
- **Acceptance** — same state yields same sentence in TUI/GUI; errors name object and next action; diagnostics omit secrets/tokens.
- **Dependencies / risks** — privacy; keep `--frame`/`--no-config` read-only.
- **Sources** — `README.md:366-390`; `src/gui.rs:2007-2033`; `src/ui/worktree.rs:103-115`; `tests/ux_regressions.rs`.

**X7 — Shared visual tokens and high-contrast theme**
- **Problem / outcome** — TUI has 7 theme families with dark/light variants (`src/term/theme.rs:69-121,331-351`), GUI has two hard-coded palettes (`src/gui.rs:72-116`); one semantic token vocabulary and automated contrast checks.
- **Surfaces / effort / impact** — Both · M · Medium.
- **Scope** — define roles (surface, text, muted, accent, added/removed, conflict) mapping TUI schemes + GUI palettes; high-contrast variant; contrast unit test over every pair.
- **Acceptance** — every built-in TUI theme and GUI palette passes 4.5:1 text (documented decorative exceptions) and 3:1 non-text; GUI follows theme family/mode.
- **Dependencies / risks** — terminal default palette cannot be statically validated; test built-ins only.
- **Sources** — `src/term/theme.rs:69-121,331-351`; `src/gui.rs:72-116`; `src/config.rs:38-71`.

### Later (6+ weeks): accessibility depth, personalization, feedback loop

**L1 — Accessible diff viewer / plain-text mode**
- **Problem / outcome** — visual diffs are hard for screen readers; VS Code offers an Accessible Diff Viewer (F7) with a unified patch ([VS Code staging](https://code.visualstudio.com/docs/sourcecontrol/staging-commits)); make changes reviewable in plain text.
- **Surfaces / effort / impact** — Both/TUI-first · M · Medium.
- **Scope** — `--print-diff` / in-app accessible diff (unified patch with old/new line numbers, added/removed markers), document with `--frame` plain-text output.
- **Acceptance** — diff renders unambiguous copyable text with line numbers; next/previous change works; validated in usability session.
- **Dependencies / risks** — emulator/screen-reader variance; keep output pipeable.
- **Sources** — `src/lib.rs:92-115`; `tests/frames.rs:1-10`; [VS Code staging](https://code.visualstudio.com/docs/sourcecontrol/staging-commits).

**L2 — Usability test cadence and telemetry-free feedback**
- **Problem / outcome** — no recorded scenarios/feedback path for GUI UX; only TUI `--frame` for reports (`README.md:357-364`); decisions should come from observed tasks.
- **Surfaces / effort / impact** — Both · S ongoing · Medium.
- **Scope** — 5 scripted tasks (first commit, partial stage, history filter, sync auth failure, conflict resolution); quarterly 3-5 participant run; issue template requests `--frame --keys ...` or GUI diagnostics; findings filed in `docs/research/`; no telemetry.
- **Acceptance** — each release has a walkthrough record; reported issues include reproducible artifact.
- **Dependencies / risks** — time-box facilitation; no PII in shared reports.
- **Sources** — `README.md:357-364,408-420`; `ROADMAP.md:102-107`.

**L3 — Keymap customization and shared presets**
- **Problem / outcome** — TUI mixes vim/helix/VS Code motions (`README.md:100-118`; `src/ui/help.rs:29-205`); GUI has few shortcuts; users should keep their muscle memory with one accurate keymap source.
- **Surfaces / effort / impact** — Both · L · Medium.
- **Scope** — keymap config with vim-like and VS Code-like presets; help/palette/footer show active bindings; conflict errors; malformed config falls back with one warning.
- **Acceptance** — switching preset updates footer/help/palette; default journeys all reachable; bad config warns once.
- **Dependencies / risks** — large surface; defer until N1/N5 settle baseline.
- **Sources** — `README.md:100-118`; `src/term/input.rs:100-167`; `src/ui/help.rs:29-205`; `src/config.rs:345-373`.

**L4 — Guided tour / sample-repo onboarding**
- **Problem / outcome** — N6 is quick-start; multi-step flows (rebase, stash, conflict resolution) still assume git knowledge; teach safely in-app.
- **Surfaces / effort / impact** — Both · M/L · Low/Medium.
- **Scope** — optional interactive walkthrough on generated demo repo (`scripts/demo-repo.sh`, `README.md:412`), step cards with "try it", skippable, no network.
- **Acceptance** — newcomer completes conflict/sync exercises in scratch repo; real repos untouched by default.
- **Dependencies / risks** — maintenance cost; start after N6 shows need.
- **Sources** — `README.md:412`; `scripts/demo-repo.sh`.

**L5 — Workspace/multi-repo UX (conditional on ROADMAP)**
- **Problem / outcome** — repo switching exists (`Ctrl+O`), but workspace/submodule context is an open `ROADMAP.md` item (`ROADMAP.md:93-94`); if built, keep one shared mental model.
- **Surfaces / effort / impact** — Both · L · Low (conditional).
- **Scope** — after ROADMAP workspace item is prioritized: shared repo switcher/tab semantics, per-repo session and status badges, same header contract in TUI/GUI.
- **Acceptance** — switching keeps place/selection per repo; header names active repo; no extra chrome for single repo.
- **Dependencies / risks** — do not pre-build; consumes capacity.
- **Sources** — `ROADMAP.md:93-94`; `src/ui/repos.rs`; `src/session.rs:134-186`.

### Non-goals (do not build here)

- Not a git-feature backlog: graph diagonal/range, merge word-level/recipes, stash extras, submodules/multi-repo, CI/MR integrations and export/share stay in `ROADMAP.md` until separately prioritized (`ROADMAP.md:70-107`).
- Not a full IDE and no git reimplementation: argv-only git, no shell, no network on startup (`ROADMAP.md:102-107`; `README.md:1-6`).
- UX anti-goals: dead/live-looking controls; colour-only meaning; hover-only actions (TUI has no hover); transient-only errors (no 4-second-only notifications); layouts that move under typing; new keys without terminal-safe fallback (precedent: `F5`/`Alt+Enter` for Ctrl+Enter, `README.md:89-90`); telemetry.

## Validation plan

- **Heuristic walkthroughs**: check each item against the six principles and a 5-task script (first commit, partial stage, history filter/inspect, branch sync failure, conflict resolution); record steps, time, keys/clicks, confusion points; run at 120x40 and 80x24 plus a 40x10 smoke in TUI, and default/minimum GUI size.
- **Golden/style coverage**: `--frame --keys ...` for reproducible frames (`README.md:357-364`); add 80x24 goldens for every place/overlay; keep style-free `tests/frames/*.txt` text contract (`tests/frames.rs:1-10`); add `TestBackend` style tests for NO_COLOR, colorblind, light/dark contrasts. Refresh goldens only with `UPDATE_FRAMES=1` after inspecting diffs (`README.md:416-420`).
- **Keyboard-only and pointer-only passes**: every journey succeeds keyboard-only (TUI always; GUI after N1) and pointer-only in both, keeping confirmations; focus visible and not obscured (WCAG 2.4.7/2.4.11).
- **Narrow/layout checks**: resize during modals, filters, composer and merge; selection survives (`tests/cycles.rs:447-478,1737,1881`); no primary hint silently truncated at 80 cols.
- **Accessibility checks**: GUI contrast against WCAG 2.2 1.4.3/1.4.11/2.5.8/1.4.1/4.1.2/4.1.3 and AccessKit tree in egui_kittest; TUI `NO_COLOR=1`, `--color never`, colorblind on, built-in light/dark themes, `--frame` plain-text fallback.
- **GUI CI gate**: add `--features gui` clippy/test job so GUI compiles and egui_kittest snapshots/accessibility nodes run (absent: `.github/workflows/ci.yml:35-48`; [egui_kittest](https://docs.rs/egui_kittest/latest/egui_kittest/)).
- **Usability script (telemetry-free)**: 3-5 participants, think-aloud: (1) stage one hunk and commit with body; (2) find old commit by author+message and revert; (3) undo a discard; (4) switch branch and recover failed push; (5) resolve one conflict block and continue. Record success, time, mistakes, help/palette use, confidence; collect only interview notes and `--frame`/screenshot artifacts.
- **Feedback channel**: issue template asks surface, `git-diff --frame --no-config --keys ... repo` output or GUI diagnostics, and theme/NO_COLOR/colorblind state; keep `--no-config` read-only.

## Open questions

1. Is GUI first-class (merged to main, README/ROADMAP, CI) or experimental? Decides whether N1-N4 block release.
2. Should GUI palettes derive from TUI `theme`/`mode` families or stay desktop-native with contrast fixes only? (N2/X7.)
3. What accessibility commitment: WCAG 2.2 AA-equivalent for GUI, and what TUI story (NO_COLOR, colorblind, high-contrast, plain-text diff)? (N7/L1.)
4. Should destructive confirmations stay identical across surfaces (typed name/sha, yes/no), or may GUI use platform dialogs with undo?
5. Is `--frame --size WxH` acceptable as public CLI/testing option, or should narrow snapshots stay test-only harness APIs?
6. Palette: keep intentionally short (`src/ui/palette.rs:26-27`) or grow into full action index with arguments and recents? (X2.)

## Sources

Repository sources: `README.md`; `ROADMAP.md`; `docs/redesigns-v3/README.md`;
`docs/redesigns/IMPLEMENTATION-PLAN.md`; `docs/gui-designs/index.html`;
`docs/research/language-alternatives-vs-rust.md`; `src/lib.rs`; `src/cli.rs`;
`src/config.rs`; `src/session.rs`; `src/app.rs`; `src/app/*.rs`; `src/ui/*.rs`;
`src/term/theme.rs`; `src/term/input.rs`; `src/term/mod.rs`; `src/gui.rs`;
`src/gui/places.rs`; `src/bin/git-diff-gui.rs`; `Cargo.toml`;
`packaging/README.md`; `packaging/git-diff-gui.desktop`; `tests/frames.rs`;
`tests/cycles.rs`; `tests/ux_regressions.rs`; `tests/polish_regressions.rs`;
`tests/vscode_diff.rs`; `tests/merge.rs`; `tests/sync.rs`;
`tests/frames/*.txt`; `.github/workflows/ci.yml`.

External first-party sources:
- [VS Code Source Control](https://code.visualstudio.com/docs/sourcecontrol/overview)
- [VS Code Staging, Commits & Undo](https://code.visualstudio.com/docs/sourcecontrol/staging-commits)
- [VS Code Accessibility](https://code.visualstudio.com/docs/configure/accessibility/accessibility)
- [WCAG 2.2](https://www.w3.org/TR/WCAG22/) and [Quick Reference](https://www.w3.org/WAI/WCAG22/quickref/)
- [NO_COLOR](https://no-color.org/)
- [Ratatui](https://ratatui.rs/) and [TestBackend](https://docs.rs/ratatui/latest/ratatui/backend/struct.TestBackend.html)
- [egui accessibility](https://docs.rs/egui/latest/egui/accessibility/index.html)
- [egui Response](https://docs.rs/egui/latest/egui/response/struct.Response.html)
- [egui crate / AccessKit](https://docs.rs/egui/latest/egui/)
- [egui_kittest](https://docs.rs/egui_kittest/latest/egui_kittest/)
- [git-stash](https://git-scm.com/docs/git-stash)
- [git-reset](https://git-scm.com/docs/git-reset)
