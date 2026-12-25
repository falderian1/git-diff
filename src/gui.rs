//! Native desktop GUI shell for git-diff (optional `gui` feature).
//!
//! GitLab-style project/working-tree layout with an inline diff.

mod places;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::RwLock;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eframe::egui;
use ratatui::style::{Color as TuiColor, Style as TuiStyle};
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, ScrollArea,
    Sense, Shadow, Stroke, StrokeKind, TextEdit, Ui, vec2,
};

use crate::app::{App, Confirm, Focus, Group, Overlay, Place, Row};
use crate::branches::Section;
use crate::cli::Cli;
use crate::config::Setting;
use crate::diff::unified::LineKind;
use crate::diff::view::{Layout as DiffLayout, Row as DiffRow, Side};
use crate::git::Repo;
use crate::git::stash::Scope;
use crate::history::FilterKind;
use crate::merge::Choice;
use crate::syntax::{Segment, Source};
use crate::term::theme::{ColorDepth, Theme as TuiTheme, ThemeMode};

// ---- palettes --------------------------------------------------------------

static DARK: AtomicBool = AtomicBool::new(false);
static PALETTE: RwLock<Palette> = RwLock::new(LIGHT);

#[derive(Clone, Copy)]
pub struct Palette {
    canvas: Color32,
    surface: Color32,
    subtle: Color32,
    ink: Color32,
    body: Color32,
    muted: Color32,
    faint: Color32,
    line: Color32,
    line_soft: Color32,
    accent: Color32,
    accent_dark: Color32,
    accent_soft: Color32,
    purple: Color32,
    blue: Color32,
    blue_soft: Color32,
    green: Color32,
    green_soft: Color32,
    green_text: Color32,
    red: Color32,
    red_soft: Color32,
    red_text: Color32,
    selected_bg: Color32,
    selected_text: Color32,
    pill_stroke: Color32,
    warn_stroke: Color32,
    modal_stroke: Color32,
    line_no: Color32,
    faint_text: Color32,
    hunk_text: Color32,
    empty_bg: Color32,
    gutter_no: Color32,
    diff_text: Color32,
    hover: Color32,
}

const LIGHT: Palette = Palette {
    canvas: Color32::from_rgb(245, 246, 248),
    surface: Color32::from_rgb(255, 255, 255),
    subtle: Color32::from_rgb(244, 245, 247),
    ink: Color32::from_rgb(17, 24, 39),
    body: Color32::from_rgb(55, 65, 81),
    muted: Color32::from_rgb(107, 114, 128),
    faint: Color32::from_rgb(156, 163, 175),
    line: Color32::from_rgb(226, 230, 235),
    line_soft: Color32::from_rgb(240, 242, 245),
    accent: Color32::from_rgb(37, 99, 235),
    accent_dark: Color32::from_rgb(29, 78, 216),
    accent_soft: Color32::from_rgb(235, 242, 254),
    purple: Color32::from_rgb(124, 58, 237),
    blue: Color32::from_rgb(9, 105, 218),
    blue_soft: Color32::from_rgb(232, 241, 251),
    green: Color32::from_rgb(22, 128, 57),
    green_soft: Color32::from_rgb(232, 246, 236),
    green_text: Color32::from_rgb(17, 94, 46),
    red: Color32::from_rgb(203, 36, 49),
    red_soft: Color32::from_rgb(253, 238, 238),
    red_text: Color32::from_rgb(145, 32, 40),
    selected_bg: Color32::from_rgb(221, 235, 250),
    selected_text: Color32::from_rgb(18, 61, 104),
    pill_stroke: Color32::from_rgb(203, 217, 235),
    warn_stroke: Color32::from_rgb(244, 204, 166),
    modal_stroke: Color32::from_rgb(209, 215, 223),
    line_no: Color32::from_rgb(108, 116, 126),
    faint_text: Color32::from_rgb(152, 160, 170),
    hunk_text: Color32::from_rgb(76, 101, 132),
    empty_bg: Color32::from_rgb(251, 252, 253),
    gutter_no: Color32::from_rgb(118, 126, 136),
    diff_text: Color32::from_rgb(36, 41, 46),
    hover: Color32::from_rgb(241, 243, 246),
};

const DARK_THEME: Palette = Palette {
    canvas: Color32::from_rgb(14, 16, 20),
    surface: Color32::from_rgb(22, 25, 32),
    subtle: Color32::from_rgb(30, 34, 43),
    ink: Color32::from_rgb(243, 245, 248),
    body: Color32::from_rgb(217, 222, 230),
    muted: Color32::from_rgb(154, 163, 176),
    faint: Color32::from_rgb(107, 117, 131),
    line: Color32::from_rgb(43, 49, 60),
    line_soft: Color32::from_rgb(32, 37, 46),
    accent: Color32::from_rgb(96, 165, 250),
    accent_dark: Color32::from_rgb(147, 197, 253),
    accent_soft: Color32::from_rgb(30, 41, 59),
    purple: Color32::from_rgb(167, 139, 250),
    blue: Color32::from_rgb(96, 165, 250),
    blue_soft: Color32::from_rgb(23, 35, 56),
    green: Color32::from_rgb(74, 222, 128),
    green_soft: Color32::from_rgb(18, 38, 27),
    green_text: Color32::from_rgb(134, 239, 172),
    red: Color32::from_rgb(248, 113, 113),
    red_soft: Color32::from_rgb(42, 21, 24),
    red_text: Color32::from_rgb(252, 165, 165),
    selected_bg: Color32::from_rgb(30, 58, 95),
    selected_text: Color32::from_rgb(219, 234, 254),
    pill_stroke: Color32::from_rgb(51, 65, 85),
    warn_stroke: Color32::from_rgb(92, 67, 36),
    modal_stroke: Color32::from_rgb(52, 59, 72),
    line_no: Color32::from_rgb(120, 130, 145),
    faint_text: Color32::from_rgb(107, 117, 131),
    hunk_text: Color32::from_rgb(147, 180, 216),
    empty_bg: Color32::from_rgb(18, 21, 27),
    gutter_no: Color32::from_rgb(123, 132, 148),
    diff_text: Color32::from_rgb(226, 230, 236),
    hover: Color32::from_rgb(34, 39, 51),
};

fn pal() -> Palette {
    PALETTE.read().map(|palette| *palette).unwrap_or(LIGHT)
}

fn set_palette(palette: Palette) {
    if let Ok(mut slot) = PALETTE.write() {
        *slot = palette;
    }
}

fn set_palette_dark(dark: bool) {
    DARK.store(dark, Ordering::Relaxed);
    set_palette(if dark { DARK_THEME } else { LIGHT });
}

fn style_fg(style: TuiStyle, fallback: Color32) -> Color32 {
    match style.fg {
        Some(TuiColor::Rgb(r, g, b)) => Color32::from_rgb(r, g, b),
        _ => fallback,
    }
}

fn style_bg(style: TuiStyle, fallback: Color32) -> Color32 {
    match style.bg {
        Some(TuiColor::Rgb(r, g, b)) => Color32::from_rgb(r, g, b),
        _ => fallback,
    }
}

fn palette_from_theme(theme: &TuiTheme, dark: bool) -> Palette {
    let base = if dark { DARK_THEME } else { LIGHT };
    let accent = style_fg(theme.cursor_bar, base.accent);
    Palette {
        canvas: style_bg(theme.sidebar_bg, base.canvas),
        surface: style_bg(theme.editor_bg, base.surface),
        subtle: style_bg(theme.panel, base.subtle),
        ink: style_fg(theme.path, base.ink),
        body: style_fg(theme.path, base.body),
        muted: style_fg(theme.dim, base.muted),
        faint: style_fg(theme.faint, base.faint),
        accent,
        accent_dark: accent,
        accent_soft: style_bg(theme.focus_wash, base.accent_soft),
        purple: style_fg(theme.conflict, base.purple),
        blue: style_fg(theme.renamed, base.blue),
        green: style_fg(theme.added, base.green),
        green_soft: style_bg(theme.add_bg, base.green_soft),
        green_text: style_fg(theme.added, base.green_text),
        red: style_fg(theme.deleted, base.red),
        red_soft: style_bg(theme.del_bg, base.red_soft),
        red_text: style_fg(theme.deleted, base.red_text),
        selected_bg: style_bg(theme.selected, base.selected_bg),
        selected_text: style_fg(theme.selected, base.selected_text),
        line_no: style_fg(theme.gutter, base.line_no),
        faint_text: style_fg(theme.faint, base.faint_text),
        hunk_text: style_fg(theme.renamed, base.hunk_text),
        gutter_no: style_fg(theme.gutter, base.gutter_no),
        diff_text: style_fg(theme.path, base.diff_text),
        ..base
    }
}

fn sync_theme_palette(ctx: &egui::Context, config: &crate::config::Config) {
    let dark = match config.mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::Auto => ctx.theme() == egui::Theme::Dark,
    };
    DARK.store(dark, Ordering::Relaxed);
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    let theme = TuiTheme::with_theme(ColorDepth::TrueColor, config.theme, mode);
    set_palette(palette_from_theme(&theme, dark));
}

fn on_accent() -> Color32 {
    if DARK.load(Ordering::Relaxed) {
        Color32::from_rgb(10, 16, 28)
    } else {
        Color32::WHITE
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitIntent {
    Amend,
}

// ---- data views ------------------------------------------------------------

struct FileView {
    row_index: usize,
    path: String,
    file_name: String,
    parent: String,
    indicator: char,
    group: Group,
    added: u64,
    removed: u64,
    binary: bool,
    selected: bool,
}

struct SectionView {
    group: Group,
    header_row: usize,
    count: usize,
    files: Vec<FileView>,
}

fn clip_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn display_parts(path: &str) -> (String, String) {
    match path.rsplit_once('/') {
        Some((parent, name)) if !parent.is_empty() => (name.to_owned(), parent.to_owned()),
        _ => (path.to_owned(), "project root".to_owned()),
    }
}

fn build_sections(app: &App) -> Vec<SectionView> {
    let mut sections: Vec<SectionView> = Vec::new();
    for (row_index, row) in app.rows.iter().enumerate() {
        match row {
            Row::Header { group, count } => sections.push(SectionView {
                group: *group,
                header_row: row_index,
                count: *count,
                files: Vec::new(),
            }),
            Row::Entry { index } => {
                let Some(entry) = app.snapshot.entries.get(*index) else {
                    continue;
                };
                let group = app
                    .group_at(row_index)
                    .or_else(|| sections.last().map(|section| section.group))
                    .unwrap_or(Group::Changes);
                let stat = if group == Group::Staged {
                    app.index_stats.get(&entry.path)
                } else {
                    app.worktree_stats.get(&entry.path)
                };
                let (added, removed, binary) = stat
                    .map(|stat| (stat.added, stat.removed, stat.binary))
                    .unwrap_or((0, 0, false));
                let (file_name, parent) = display_parts(&entry.path);
                let file = FileView {
                    row_index,
                    path: entry.path.clone(),
                    file_name,
                    parent,
                    indicator: entry.indicator(),
                    group,
                    added,
                    removed,
                    binary,
                    selected: app.selected == row_index,
                };
                if let Some(section) = sections.last_mut() {
                    section.files.push(file);
                }
            }
        }
    }
    sections
}

fn staged_totals(app: &App) -> (usize, u64, u64) {
    let mut files = 0usize;
    let mut added = 0u64;
    let mut removed = 0u64;
    for entry in &app.snapshot.entries {
        if entry.staged() {
            files += 1;
            if let Some(stat) = app.index_stats.get(&entry.path) {
                added += stat.added;
                removed += stat.removed;
            }
        }
    }
    (files, added, removed)
}

// ---- app -------------------------------------------------------------------

fn palette_results(query: &str) -> Vec<usize> {
    crate::ui::palette::COMMANDS
        .iter()
        .enumerate()
        .filter(|(_, command)| {
            command.label != "zoom pane" && crate::ui::palette::matches(query, command)
        })
        .map(|(index, _)| index)
        .collect()
}

#[derive(Debug, Clone, Copy)]
enum FilterTarget {
    Worktree,
    History(FilterKind),
    Branches,
    Stash,
    DiffSearch,
}

#[derive(Debug, Clone)]
enum UiAction {
    Key(KeyCode, KeyModifiers),
    Place(Place),
    SelectRow(usize),
    StageRow(usize),
    StageSection(usize),
    StageAll,
    DiscardRow(usize),
    DiscardSection(usize),
    ToggleMark,
    Refresh,
    SyncFetch,
    SyncPull,
    SyncPush,
    CommitDraft {
        subject: String,
        body: String,
        signoff: bool,
    },
    OpenCommit(CommitIntent),
    OpenSettings,
    CloseSettings,
    ChangeSetting(Setting, bool),
    DiffLayout(DiffLayout),
    DiffRow(usize),
    DiffStageHunk,
    DiffDiscardVisual,
    DiffToggleVisual,
    DiffCopyLine,
    DiffCopyPatch,
    DiffToggleWhitespace,
    Copy(String),
    OpenEditor,
    FilterOpen(FilterTarget),
    FilterApply(FilterTarget, String),
    HistorySelect(usize),
    HistoryLoadMore,
    HistoryClearFilters,
    InspectorSelectFile(usize),
    InspectorClose,
    BranchSection(Section),
    BranchSelect(usize),
    StashSelect(usize),
    PeekSelectFile(usize),
    PeekClose,
    MergeSelectBlock(usize),
    MergeChoice(Choice),
    PaletteOpen,
    PaletteClose,
    PaletteRun(usize),
    HelpOpen,
    HelpClose,
    Zoom(f32),
    DismissWelcome,
    RunInTerminal,
    DismissExternalNotice,
}

pub struct GuiApp {
    app: App,
    settings_open: bool,
    palette_open: bool,
    palette_query: String,
    palette_selected: usize,
    last_palette_query: String,
    composer_focus_pending: bool,
    help_open: bool,
    help_query: String,
    filter_modal: Option<(FilterTarget, String)>,
    commit_subject: String,
    commit_body: String,
    commit_signoff: bool,
    last_notice: Option<String>,
    notice_deadline: Option<Instant>,
    zoom: f32,
}

impl Drop for GuiApp {
    fn drop(&mut self) {
        self.app.save_session();
    }
}

impl GuiApp {
    fn from_path(path: PathBuf) -> Result<Self, String> {
        let path = expand_user_path(path);
        let path = if path.is_file() {
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| parent.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            path
        };
        let repo = Repo::discover(&path).map_err(|err| err.to_string())?;
        let cli = Cli {
            path,
            frame: false,
            keys: None,
            color: None,
            no_syntax: false,
            config: None,
            no_config: false,
            size: None,
            plain_diff: false,
        };
        let mut app = App::new(repo, &cli).map_err(|err| err.to_string())?;
        if app
            .notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with("new here?"))
        {
            app.notice = None;
        }
        app.synchronous = false;

        let mut gui = Self {
            app,
            settings_open: false,
            palette_open: false,
            palette_query: String::new(),
            palette_selected: 0,
            last_palette_query: String::new(),
            composer_focus_pending: false,
            help_open: false,
            help_query: String::new(),
            filter_modal: None,
            commit_subject: String::new(),
            commit_body: String::new(),
            commit_signoff: false,
            last_notice: None,
            notice_deadline: None,
            zoom: 1.0,
        };
        let _ = gui.app.tick();
        if gui.app.place == Place::Changes && gui.app.diff.is_none() {
            gui.app.select_first_entry();
        }
        Ok(gui)
    }

    fn send_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.app.handle_key(KeyEvent::new(code, modifiers));
        let _ = self.app.tick();
    }

    fn send_char(&mut self, ch: char) {
        self.send_key(KeyCode::Char(ch), KeyModifiers::NONE);
    }

    fn send_ctrl(&mut self, ch: char) {
        self.send_key(KeyCode::Char(ch), KeyModifiers::CONTROL);
    }

    fn handle_keyboard(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                continue;
            };
            let command = modifiers.command || modifiers.ctrl;
            if command
                && matches!(
                    key,
                    egui::Key::P | egui::Key::O | egui::Key::R | egui::Key::Comma
                )
            {
                continue;
            }
            if matches!(key, egui::Key::F1 | egui::Key::F2 | egui::Key::F3) {
                continue;
            }
            if !command
                && matches!(
                    key,
                    egui::Key::Num1
                        | egui::Key::Num2
                        | egui::Key::Num3
                        | egui::Key::Num4
                        | egui::Key::Num5
                        | egui::Key::Num6
                )
            {
                continue;
            }
            if command
                && matches!(
                    key,
                    egui::Key::Equals
                        | egui::Key::Plus
                        | egui::Key::Minus
                        | egui::Key::Num0
                )
            {
                continue;
            }
            if let Some(event) = egui_key_event(key, modifiers) {
                self.send_key(event.code, event.modifiers);
            }
        }
    }

    fn open_commit_modal(&mut self, intent: CommitIntent) {
        self.app
            .open_composer(matches!(intent, CommitIntent::Amend));
        self.composer_focus_pending = matches!(self.app.overlay, Some(Overlay::Composer(_)));
    }

    fn open_editor(&mut self) {
        let (path, line) = if self.app.place == Place::Merge
            && let Some(resolver) = self.app.resolver.as_ref()
        {
            (resolver.path.clone(), None)
        } else if let Some(diff) = self.app.active_diff() {
            (diff.path.clone(), diff.cursor_line())
        } else if let Some(entry) = self.app.selected_entry() {
            (entry.path.clone(), None)
        } else {
            self.app.notice = Some("nothing to open".to_owned());
            return;
        };
        let editor = crate::editor::editor();
        let full = self.app.repo.path(&path).to_string_lossy().into_owned();
        let argv = crate::editor::argv(&editor, &full, line);
        let name = crate::editor::name(&editor);
        match crate::editor::spawn(&argv) {
            Ok(()) => {
                let where_ =
                    line.map_or_else(|| path.clone(), |line| format!("{path} at line {line}"));
                self.app.notice = Some(format!("opened {where_} in {name}"));
            }
            Err(err) => self.app.notice = Some(err),
        }
    }

    fn current_filter_value(&self, target: FilterTarget) -> String {
        match target {
            FilterTarget::Worktree => self.app.filter.clone(),
            FilterTarget::History(kind) => match kind {
                FilterKind::Message => self.app.history.filter.grep.clone(),
                FilterKind::Author => self.app.history.filter.author.clone(),
                FilterKind::Path => self.app.history.filter.path.clone(),
                FilterKind::Pickaxe => self.app.history.filter.pickaxe.clone(),
            }
            .unwrap_or_default(),
            FilterTarget::Branches => self.app.branches.filter.clone(),
            FilterTarget::Stash => self.app.stash.filter.clone(),
            FilterTarget::DiffSearch => self
                .app
                .active_diff()
                .and_then(|diff| diff.query.clone())
                .unwrap_or_default(),
        }
    }

    fn apply_filter(&mut self, target: FilterTarget, value: String) {
        match target {
            FilterTarget::Worktree => {
                self.app.set_filter_text(&value);
            }
            FilterTarget::History(kind) => {
                let repo = self.app.repo.clone();
                self.app.history.set_filter(kind, &value, &repo);
            }
            FilterTarget::Branches => {
                self.app.branches.set_filter(value);
                let height = self.app.branches_height;
                self.app.branches.clamp_offset_to(height);
            }
            FilterTarget::Stash => {
                self.app.stash.set_filter(value);
                let height = self.app.stash_height;
                self.app.stash.clamp_offset_to(height);
            }
            FilterTarget::DiffSearch => {
                if let Some(diff) = self.app.active_diff_mut() {
                    diff.searching = false;
                    diff.query = if value.is_empty() {
                        None
                    } else {
                        Some(value.clone())
                    };
                    if !value.is_empty()
                        && let Some(row) = diff.model.find(&value, diff.row + 1)
                    {
                        diff.jump_to(row);
                    }
                }
            }
        }
    }

    fn run_command(&mut self, index: usize) {
        let Some(command) = crate::ui::palette::COMMANDS.get(index) else {
            return;
        };
        self.palette_open = false;
        self.palette_query.clear();
        self.palette_selected = 0;
        match command.label {
            "settings" => {
                self.settings_open = true;
                return;
            }
            "key reference" => {
                self.help_open = true;
                self.help_query.clear();
                return;
            }
            "filter files by path" => {
                self.app.enter_place(Place::Changes);
                let draft = self.app.filter.clone();
                self.filter_modal = Some((FilterTarget::Worktree, draft));
                return;
            }
            _ => {}
        }
        for token in command.keys {
            if let Some(key) = crate::term::input::key_from_token(token) {
                self.app.handle_key(key);
                let _ = self.app.tick();
            }
        }
    }

    fn apply_action(&mut self, action: UiAction, ctx: &egui::Context) {
        match action {
            UiAction::Key(code, modifiers) => self.send_key(code, modifiers),
            UiAction::Place(place) => {
                if place == Place::Merge
                    && self.app.resolver.is_none()
                    && self.app.operation.is_some()
                    && let Some(row) = self.app.rows.iter().position(|row| match row {
                        Row::Entry { index } => {
                            self.app.snapshot.entries.get(*index).is_some_and(|entry| {
                                entry.kind == crate::git::status::Kind::Unmerged
                            })
                        }
                        Row::Header { .. } => false,
                    })
                {
                    self.app.selected = row;
                    self.app.open_selected();
                }
                let already_open = place == Place::Merge
                    && self.app.place == Place::Merge
                    && self.app.resolver.is_some();
                if !already_open {
                    self.app.enter_place(place);
                }
                let _ = self.app.tick();
            }
            UiAction::SelectRow(row) => {
                self.app.selected = row;
                self.app.open_selected();
                self.app.focus = Focus::Diff;
            }
            UiAction::StageRow(row) => {
                self.app.selected = row;
                self.app.stage_selection();
            }
            UiAction::StageSection(row) => {
                self.app.selected = row;
                self.app.stage_section();
            }
            UiAction::StageAll => {
                for section in build_sections(&self.app) {
                    if section.group != Group::Staged && !section.files.is_empty() {
                        self.app.selected = section.header_row;
                        self.app.stage_section();
                    }
                }
            }
            UiAction::DiscardRow(row) => {
                self.app.selected = row;
                self.app.discard_selection();
            }
            UiAction::DiscardSection(row) => {
                self.app.selected = row;
                self.app.discard_section();
            }
            UiAction::ToggleMark => self.send_char('m'),
            UiAction::Refresh => {
                let place = self.app.place;
                if let Err(err) = self.app.refresh() {
                    self.app.notice = Some(crate::diagnostics::failure(
                        "refresh",
                        err,
                        crate::diagnostics::REFRESH_HINT,
                    ));
                }
                self.app.enter_place(place);
                let _ = self.app.tick();
            }
            UiAction::SyncFetch => self.app.sync_fetch(),
            UiAction::SyncPull => self.app.sync_pull(),
            UiAction::SyncPush => self.app.sync_push(),
            UiAction::CommitDraft {
                subject,
                body,
                signoff,
            } => {
                if subject.trim().is_empty() {
                    self.app.notice = Some("a commit needs a subject".to_owned());
                } else {
                    self.app.open_composer(false);
                    if let Some(Overlay::Composer(composer)) = self.app.overlay.as_mut() {
                        composer.subject = subject;
                        composer.body = body;
                        composer.signoff = signoff;
                    }
                    if matches!(self.app.overlay, Some(Overlay::Composer(_))) {
                        self.send_key(KeyCode::Enter, KeyModifiers::CONTROL);
                        if !matches!(self.app.overlay, Some(Overlay::Composer(_))) {
                            self.commit_subject.clear();
                            self.commit_body.clear();
                            self.commit_signoff = false;
                        }
                    }
                }
            }
            UiAction::OpenCommit(intent) => self.open_commit_modal(intent),
            UiAction::OpenSettings => self.settings_open = true,
            UiAction::CloseSettings => self.settings_open = false,
            UiAction::ChangeSetting(setting, forward) => {
                self.app.change_setting(setting, forward);
            }
            UiAction::DiffLayout(layout) => self.app.set_diff_layout(layout),
            UiAction::DiffRow(row) => {
                if let Some(diff) = self.app.active_diff_mut() {
                    let last = diff.model.len().saturating_sub(1);
                    diff.row = row.min(last);
                }
                self.app.focus = match self.app.place {
                    Place::Changes => Focus::Diff,
                    Place::History | Place::Graph | Place::Stash => Focus::Inspector,
                    _ => self.app.focus,
                };
            }
            UiAction::DiffStageHunk => {
                if self
                    .app
                    .diff
                    .as_ref()
                    .is_some_and(|diff| diff.visual.is_some())
                {
                    self.app.stage_visual();
                } else {
                    self.app.stage_hunk();
                }
            }
            UiAction::DiffDiscardVisual => self.app.discard_visual(),
            UiAction::DiffToggleVisual => self.app.toggle_visual(),
            UiAction::DiffCopyLine => self.app.copy_diff_line(),
            UiAction::DiffCopyPatch => self.app.copy_diff_patch(),
            UiAction::DiffToggleWhitespace => {
                self.app.focus = Focus::Diff;
                self.send_char('W');
            }
            UiAction::Copy(text) => {
                ctx.copy_text(text.clone());
                self.app.notice = Some(format!("copied {text}"));
            }
            UiAction::OpenEditor => self.open_editor(),
            UiAction::FilterOpen(target) => {
                let draft = self.current_filter_value(target);
                self.filter_modal = Some((target, draft));
            }
            UiAction::FilterApply(target, value) => self.apply_filter(target, value),
            UiAction::HistorySelect(row) => {
                self.app.history.selected = row;
                let height = self.app.history_height;
                self.app.history.ensure_visible(height);
                if row + 10 >= self.app.history.commits.len() {
                    let repo = self.app.repo.clone();
                    self.app.history.load_more(&repo);
                }
            }
            UiAction::HistoryLoadMore => {
                let repo = self.app.repo.clone();
                self.app.history.load_more(&repo);
            }
            UiAction::HistoryClearFilters => {
                let repo = self.app.repo.clone();
                self.app.history.clear_filters(&repo);
            }
            UiAction::InspectorSelectFile(row) => {
                if let Some(inspector) = self.app.history.inspector.as_mut() {
                    inspector.selected = row;
                }
                let repo = self.app.repo.clone();
                self.app.history.open_file(&repo, false);
                self.app.focus = Focus::Inspector;
            }
            UiAction::InspectorClose => {
                self.app.history.close_inspector();
                self.app.focus = Focus::Worktree;
            }
            UiAction::BranchSection(section) => self.app.branches.switch(section),
            UiAction::BranchSelect(row) => {
                self.app.branches.selected = row;
                let height = self.app.branches_height;
                self.app.branches.ensure_visible(height);
            }
            UiAction::StashSelect(row) => {
                self.app.stash.selected = row;
                let height = self.app.stash_height;
                self.app.stash.ensure_visible(height);
            }
            UiAction::PeekSelectFile(row) => {
                if let Some(peek) = self.app.stash.peek.as_mut() {
                    peek.selected = row;
                }
                let layout = self.app.diff_layout;
                self.app.stash.open_selected_file(layout);
                self.app.focus = Focus::Inspector;
            }
            UiAction::PeekClose => self.app.stash.close_peek(),
            UiAction::MergeSelectBlock(row) => {
                if let Some(resolver) = self.app.resolver.as_mut() {
                    resolver.selected = row;
                }
            }
            UiAction::MergeChoice(choice) => {
                if let Some(resolver) = self.app.resolver.as_mut() {
                    resolver.choose(choice);
                }
            }
            UiAction::PaletteOpen => {
                self.palette_open = true;
                self.palette_query.clear();
                self.palette_selected = 0;
            }
            UiAction::PaletteClose => {
                self.palette_open = false;
                self.palette_query.clear();
                self.palette_selected = 0;
            }
            UiAction::PaletteRun(index) => self.run_command(index),
            UiAction::HelpOpen => {
                self.help_open = true;
                self.help_query.clear();
            }
            UiAction::HelpClose => {
                self.help_open = false;
                self.help_query.clear();
            }
            UiAction::Zoom(scale) => {
                self.zoom = scale.clamp(0.75, 1.75);
                ctx.set_zoom_factor(self.zoom);
            }
            UiAction::DismissWelcome => {
                self.app.welcome = false;
                self.app.notice = None;
            }
            UiAction::RunInTerminal => {
                self.send_char('p');
                if let Some(request) = self.app.take_passthrough() {
                    let result = crate::git::sync::run_attached(&self.app.repo, &request);
                    self.app.after_passthrough(result);
                    let _ = self.app.tick();
                }
            }
            UiAction::DismissExternalNotice => {
                self.app.external_notice = None;
            }
        }
        ctx.request_repaint();
    }

    fn show_gitlab(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        egui::Panel::top("app_top")
            .exact_size(48.0)
            .frame(
                Frame::new()
                    .fill(pal().surface)
                    .inner_margin(Margin::symmetric(12, 0)),
            )
            .show(ui, |ui| draw_app_top(ui, &self.app, actions));

        egui::Panel::left("app_rail")
            .exact_size(76.0)
            .frame(
                Frame::new()
                    .fill(pal().subtle)
                    .inner_margin(Margin::same(0)),
            )
            .show(ui, |ui| draw_nav_rail(ui, &self.app, actions));

        if self.app.place == Place::Changes {
            egui::Panel::left("changes_files")
                .resizable(true)
                .default_size(340.0)
                .size_range(260.0..=460.0)
                .frame(
                    Frame::new()
                        .fill(pal().surface)
                        .inner_margin(Margin::same(0)),
                )
                .show(ui, |ui| {
                    draw_changes_sidebar(
                        ui,
                        &mut self.app,
                        &mut self.commit_subject,
                        &mut self.commit_body,
                        &mut self.commit_signoff,
                        actions,
                    );
                });
        }

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(pal().surface)
                    .inner_margin(Margin::same(0)),
            )
            .show(ui, |ui| match self.app.place {
                Place::Changes => draw_changes_diff(ui, &self.app, actions),
                _ => places::draw_place_workspace(ui, &self.app, actions),
            });
    }

    fn show_settings(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let accent = pal().accent;
        egui::Modal::new(egui::Id::new("git-diff-settings"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(740.0 - 44.0, 680.0 - 44.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Settings")
                            .size(22.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Done").size(11.5).color(on_accent()).strong(),
                                )
                                .fill(accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6))
                                .min_size(vec2(72.0, 28.0)),
                            )
                            .clicked()
                        {
                            actions.push(UiAction::CloseSettings);
                        }
                    });
                });
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Appearance").size(11.0).color(pal().muted));
                    ui.label(
                        RichText::new(Setting::Mode.value(&self.app.config))
                            .size(11.0)
                            .strong()
                            .color(pal().body),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Esc closes · Ctrl+, opens settings")
                                .size(10.0)
                                .color(pal().faint),
                        );
                    });
                });
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Application settings")
                            .size(12.5)
                            .strong()
                            .color(pal().body),
                    );
                    ui.label(
                        RichText::new("changes apply and save immediately")
                            .size(10.5)
                            .color(pal().muted),
                    );
                });
                ui.add_space(8.0);
                let list_h = ui.available_height().max(120.0);
                ScrollArea::vertical()
                    .id_salt("gui_settings_scroll")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        for setting in Setting::ALL {
                            let value = setting.value(&self.app.config);
                            Frame::new()
                                .fill(pal().subtle)
                                .stroke(Stroke::new(1.0, pal().line))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(setting.label())
                                                    .size(11.5)
                                                    .strong()
                                                    .color(pal().ink),
                                            );
                                            ui.label(
                                                RichText::new(setting.hint())
                                                    .size(9.5)
                                                    .color(pal().muted),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui.small_button(">").clicked() {
                                                    actions.push(UiAction::ChangeSetting(
                                                        setting, true,
                                                    ));
                                                }
                                                ui.label(
                                                    RichText::new(value)
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(pal().body),
                                                );
                                                if ui.small_button("<").clicked() {
                                                    actions.push(UiAction::ChangeSetting(
                                                        setting, false,
                                                    ));
                                                }
                                            },
                                        );
                                    });
                                });
                            ui.add_space(4.0);
                        }
                    });
            });
    }

    fn show_palette(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let accent = pal().accent;
        let mut chosen = None;
        let found = palette_results(&self.palette_query);
        if found.is_empty() {
            self.palette_selected = 0;
        } else {
            self.palette_selected = self.palette_selected.min(found.len() - 1);
        }
        let selected = self.palette_selected;
        egui::Modal::new(egui::Id::new("git-diff-palette"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(620.0 - 44.0, 480.0 - 44.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Command palette")
                            .size(21.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            actions.push(UiAction::PaletteClose);
                        }
                    });
                });
                ui.label(
                    RichText::new("Run any command by name.")
                        .size(11.0)
                        .color(pal().muted),
                );
                ui.add_space(10.0);
                Frame::new()
                    .fill(pal().subtle)
                    .stroke(Stroke::new(1.0, pal().line))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let response = ui.add(
                            TextEdit::singleline(&mut self.palette_query)
                                .hint_text("Type a command…")
                                .font(FontId::proportional(13.0))
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width()),
                        );
                        response.request_focus();
                    });
                ui.add_space(10.0);
                ScrollArea::vertical()
                    .id_salt("gui_palette_scroll")
                    .auto_shrink([false, false])
                    .max_height(310.0)
                    .show(ui, |ui| {
                        for (position, index) in found.iter().copied().enumerate() {
                            let command = &crate::ui::palette::COMMANDS[index];
                            let is_selected = position == selected;
                            let response = Frame::new()
                                .fill(if is_selected {
                                    pal().accent_soft
                                } else {
                                    pal().surface
                                })
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(command.label).size(12.0).strong().color(
                                                if is_selected { accent } else { pal().body },
                                            ),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(command.shown)
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(pal().muted),
                                                );
                                            },
                                        );
                                    });
                                })
                                .response
                                .interact(Sense::click());
                            if response.clicked() {
                                chosen = Some(index);
                            }
                        }
                    });
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Up/Down select · Enter runs · Esc closes")
                        .size(10.0)
                        .color(pal().faint),
                );
            });
        if let Some(index) = chosen {
            actions.push(UiAction::PaletteRun(index));
        }
    }

    fn show_help(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let text = format!(
            "gui\n  Ctrl+= / Ctrl+-  zoom text\n  Ctrl+0          reset zoom\n\n{}",
            crate::ui::help::plain_text(&self.app)
        );
        egui::Modal::new(egui::Id::new("git-diff-help"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(780.0 - 44.0, 650.0 - 44.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Key reference")
                            .size(21.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            actions.push(UiAction::HelpClose);
                        }
                    });
                });
                ui.add_space(8.0);
                Frame::new()
                    .fill(pal().subtle)
                    .stroke(Stroke::new(1.0, pal().line))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            TextEdit::singleline(&mut self.help_query)
                                .hint_text("Filter the reference…")
                                .font(FontId::proportional(12.5))
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width()),
                        );
                    });
                ui.add_space(10.0);
                let needle = self.help_query.trim().to_lowercase();
                let lines: Vec<String> = if needle.is_empty() {
                    text.lines().map(str::to_owned).collect()
                } else {
                    text.lines()
                        .filter(|line| line.to_lowercase().contains(&needle))
                        .map(str::to_owned)
                        .collect()
                };
                ScrollArea::vertical()
                    .id_salt("gui_help_scroll")
                    .auto_shrink([false, false])
                    .max_height(500.0)
                    .show(ui, |ui| {
                        for line in lines {
                            ui.label(RichText::new(line).monospace().size(11.0).color(pal().body));
                        }
                    });
            });
    }

    fn show_welcome(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        if !self.app.welcome {
            return;
        }
        egui::Modal::new(egui::Id::new("git-diff-welcome"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_width(520.0);
                ui.label(
                    RichText::new("Welcome to git-diff")
                        .size(22.0)
                        .strong()
                        .color(pal().ink),
                );
                ui.add_space(8.0);
                for line in [
                    "Review a diff — Enter opens the selected file",
                    "Stage a change — Space stages, x discards",
                    "Commit — c commits what is staged",
                    "Help — ? lists keys, F2 searches them",
                    "Command palette — Ctrl+P or the header box",
                ] {
                    ui.label(RichText::new(line).size(12.5).color(pal().body));
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Start reviewing").clicked() {
                        actions.push(UiAction::DismissWelcome);
                    }
                    ui.label(
                        RichText::new("Esc or Enter dismisses")
                            .size(10.5)
                            .color(pal().muted),
                    );
                });
            });
    }

    fn show_filter_modal(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let Some((target, draft)) = self.filter_modal.as_mut() else {
            return;
        };
        let accent = pal().accent;
        let (title, hint) = match target {
            FilterTarget::Worktree => {
                ("Filter files", "Match path words; empty clears the filter.")
            }
            FilterTarget::History(FilterKind::Message) => (
                "Filter history by message",
                "Commit subjects containing this text.",
            ),
            FilterTarget::History(FilterKind::Author) => {
                ("Filter history by author", "Author name or email.")
            }
            FilterTarget::History(FilterKind::Path) => {
                ("Filter history by path", "Only commits touching this path.")
            }
            FilterTarget::History(FilterKind::Pickaxe) => (
                "Search code in history",
                "Text added or removed by a commit (-S).",
            ),
            FilterTarget::Branches => ("Filter branches", "Case-insensitive name substring."),
            FilterTarget::Stash => ("Filter stashes", "Case-insensitive message substring."),
            FilterTarget::DiffSearch => ("Find in diff", "Search rows in the current patch."),
        };
        let mut submit = false;
        let mut cancel = false;
        let mut clear = false;
        egui::Modal::new(egui::Id::new("git-diff-filter"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(560.0 - 44.0, 215.0 - 44.0));
                ui.label(RichText::new(title).size(20.0).strong().color(pal().ink));
                ui.label(RichText::new(hint).size(11.0).color(pal().muted));
                ui.add_space(12.0);
                Frame::new()
                    .fill(pal().subtle)
                    .stroke(Stroke::new(1.0, pal().line))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let response = ui.add(
                            TextEdit::singleline(draft)
                                .hint_text("Type here…")
                                .font(FontId::monospace(12.5))
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width()),
                        );
                        response.request_focus();
                    });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Apply")
                                    .size(11.5)
                                    .color(on_accent())
                                    .strong(),
                            )
                            .fill(accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(vec2(78.0, 28.0)),
                        )
                        .clicked()
                    {
                        submit = true;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Clear").size(11.5).color(pal().body))
                                .fill(pal().surface)
                                .stroke(Stroke::new(1.0, pal().line))
                                .corner_radius(CornerRadius::same(6)),
                        )
                        .clicked()
                    {
                        clear = true;
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        let target_clone = *target;
        let is_clear = clear;
        if is_clear {
            self.filter_modal = None;
            actions.push(UiAction::FilterApply(target_clone, String::new()));
        } else if submit {
            let (target, value) = self.filter_modal.clone().expect("filter modal exists");
            self.filter_modal = None;
            actions.push(UiAction::FilterApply(target, value));
        } else if cancel {
            self.filter_modal = None;
        }
    }

    fn show_app_overlays(&mut self, ctx: &egui::Context, _actions: &mut Vec<UiAction>) {
        if self.app.overlay.is_none() {
            return;
        }
        let accent = pal().accent;

        if matches!(self.app.overlay, Some(Overlay::Prompt(_))) {
            let mut submit = false;
            let mut cancel = false;
            if let Some(Overlay::Prompt(prompt)) = self.app.overlay.as_mut() {
                egui::Modal::new(egui::Id::new("git-diff-prompt"))
                    .frame(modal_window_frame())
                    .show(ctx, |ui| {
                        ui.set_min_size(vec2(540.0 - 44.0, 200.0 - 44.0));
                        ui.label(
                            RichText::new(prompt.title)
                                .size(20.0)
                                .strong()
                                .color(pal().ink),
                        );
                        ui.label(
                            RichText::new(prompt.hint.trim())
                                .size(11.0)
                                .color(pal().muted),
                        );
                        ui.add_space(12.0);
                        Frame::new()
                            .fill(pal().subtle)
                            .stroke(Stroke::new(1.0, pal().line))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let response = ui.add(
                                    TextEdit::singleline(&mut prompt.value)
                                        .font(FontId::monospace(12.5))
                                        .frame(Frame::NONE)
                                        .desired_width(ui.available_width()),
                                );
                                response.request_focus();
                            });
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Apply")
                                            .size(11.5)
                                            .color(on_accent())
                                            .strong(),
                                    )
                                    .fill(accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6))
                                    .min_size(vec2(78.0, 28.0)),
                                )
                                .clicked()
                            {
                                submit = true;
                            }
                            if ui.small_button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    });
            }
            if submit {
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Confirm(_))) {
            let mut yes = false;
            let mut no = false;
            let mut typed_confirm = false;
            if let Some(Overlay::Confirm(confirm)) = self.app.overlay.as_mut() {
                egui::Modal::new(egui::Id::new("git-diff-confirm"))
                    .frame(modal_window_frame())
                    .show(ctx, |ui| {
                        ui.set_min_size(vec2(560.0 - 44.0, 220.0 - 44.0));
                        match confirm {
                            Confirm::YesNo { pending, hint } => {
                                ui.label(
                                    RichText::new("Confirm")
                                        .size(20.0)
                                        .strong()
                                        .color(pal().ink),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(pending.describe())
                                        .size(12.5)
                                        .color(pal().body),
                                );
                                ui.label(
                                    RichText::new(hint.as_str()).size(11.0).color(pal().muted),
                                );
                                ui.add_space(16.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Yes")
                                                    .size(11.5)
                                                    .color(on_accent())
                                                    .strong(),
                                            )
                                            .fill(accent)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(6))
                                            .min_size(vec2(70.0, 28.0)),
                                        )
                                        .clicked()
                                    {
                                        yes = true;
                                    }
                                    if ui.small_button("No").clicked() {
                                        no = true;
                                    }
                                });
                            }
                            Confirm::Typed {
                                pending,
                                expected,
                                typed,
                            } => {
                                typed_confirm = true;
                                ui.label(
                                    RichText::new("Type to confirm")
                                        .size(20.0)
                                        .strong()
                                        .color(pal().ink),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(pending.describe())
                                        .size(12.5)
                                        .color(pal().body),
                                );
                                ui.label(
                                    RichText::new(format!("Type {expected} to continue."))
                                        .size(11.0)
                                        .color(pal().muted),
                                );
                                ui.add_space(10.0);
                                Frame::new()
                                    .fill(pal().subtle)
                                    .stroke(Stroke::new(1.0, pal().line))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::symmetric(10, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        let response = ui.add(
                                            TextEdit::singleline(typed)
                                                .font(FontId::monospace(12.5))
                                                .frame(Frame::NONE)
                                                .desired_width(ui.available_width()),
                                        );
                                        response.request_focus();
                                    });
                                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    yes = true;
                                }
                                ui.add_space(10.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Confirm")
                                                    .size(11.5)
                                                    .color(on_accent())
                                                    .strong(),
                                            )
                                            .fill(accent)
                                            .stroke(Stroke::NONE)
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        yes = true;
                                    }
                                    if ui.small_button("Cancel").clicked() {
                                        no = true;
                                    }
                                });
                            }
                        }
                    });
            }
            if yes {
                if typed_confirm {
                    self.send_key(KeyCode::Enter, KeyModifiers::NONE);
                } else {
                    self.send_char('y');
                }
            } else if no {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Scope(_))) {
            let mut submit = false;
            let mut cancel = false;
            if let Some(Overlay::Scope(menu)) = self.app.overlay.as_mut() {
                egui::Modal::new(egui::Id::new("git-diff-scope"))
                    .frame(modal_window_frame())
                    .show(ctx, |ui| {
                        ui.set_min_size(vec2(460.0 - 44.0, 260.0 - 44.0));
                        ui.label(
                            RichText::new("Stash changes")
                                .size(20.0)
                                .strong()
                                .color(pal().ink),
                        );
                        ui.label(
                            RichText::new("Choose what the new stash captures.")
                                .size(11.0)
                                .color(pal().muted),
                        );
                        ui.add_space(12.0);
                        ui.selectable_value(&mut menu.scope, Scope::Staged, "Staged changes only");
                        ui.selectable_value(&mut menu.scope, Scope::Tracked, "Tracked changes");
                        ui.selectable_value(
                            &mut menu.scope,
                            Scope::Untracked,
                            "Tracked + untracked",
                        );
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Create stash")
                                            .size(11.5)
                                            .color(on_accent())
                                            .strong(),
                                    )
                                    .fill(accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                            {
                                submit = true;
                            }
                            if ui.small_button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                    });
            }
            if submit {
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Reset(_))) {
            let mut chosen: Option<char> = None;
            let oid = match &self.app.overlay {
                Some(Overlay::Reset(menu)) => menu.oid.clone(),
                _ => String::new(),
            };
            egui::Modal::new(egui::Id::new("git-diff-reset"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(460.0 - 44.0, 260.0 - 44.0));
                    ui.label(
                        RichText::new("Reset repository")
                            .size(20.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.label(
                        RichText::new(format!("Reset to {}", crate::history::short(&oid)))
                            .monospace()
                            .size(11.0)
                            .color(pal().muted),
                    );
                    ui.add_space(12.0);
                    if ui.button("Soft reset — keep changes staged").clicked() {
                        chosen = Some('s');
                    }
                    if ui.button("Mixed reset — keep changes unstaged").clicked() {
                        chosen = Some('m');
                    }
                    if ui.button("Hard reset — discard all changes").clicked() {
                        chosen = Some('h');
                    }
                    ui.add_space(12.0);
                    if ui.small_button("Cancel").clicked() {
                        chosen = Some('\u{1b}');
                    }
                });
            if let Some(ch) = chosen {
                if ch == '\u{1b}' {
                    self.send_key(KeyCode::Esc, KeyModifiers::NONE);
                } else {
                    self.send_char(ch);
                }
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::CommitMenu { .. })) {
            let current = match self.app.overlay {
                Some(Overlay::CommitMenu { selected }) => selected,
                _ => 0,
            };
            let mut pick = None;
            let mut cancel = false;
            let mut enter = false;
            egui::Modal::new(egui::Id::new("git-diff-commit-menu"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(340.0 - 44.0, 220.0 - 44.0));
                    ui.label(RichText::new("Commit").size(20.0).strong().color(pal().ink));
                    ui.add_space(10.0);
                    for (index, label) in App::COMMIT_MENU_ITEMS.iter().enumerate() {
                        let selected = index == current;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(*label).size(12.0).color(if selected {
                                        on_accent()
                                    } else {
                                        pal().body
                                    }),
                                )
                                .fill(if selected { accent } else { pal().subtle })
                                .stroke(Stroke::new(1.0, pal().line))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(vec2(288.0, 30.0)),
                            )
                            .clicked()
                        {
                            pick = Some(index);
                        }
                    }
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        enter = true;
                    }
                    ui.add_space(8.0);
                    if ui.small_button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            if let Some(index) = pick {
                self.app.overlay = Some(Overlay::CommitMenu { selected: index });
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if enter {
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Hidden { .. })) {
            let entries: Vec<(String, bool)> = self
                .app
                .hidden
                .as_ref()
                .map(|list| {
                    list.entries
                        .iter()
                        .map(|entry| (entry.path.clone(), entry.skip))
                        .collect()
                })
                .unwrap_or_default();
            let mut selected = match self.app.overlay {
                Some(Overlay::Hidden { selected }) => selected,
                _ => 0,
            };
            let mut pick = None;
            let mut activate = false;
            let mut cancel = false;
            egui::Modal::new(egui::Id::new("git-diff-hidden"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(560.0 - 44.0, 420.0 - 44.0));
                    ui.label(
                        RichText::new("Hidden from status")
                            .size(20.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.label(
                        RichText::new("Select a file, then show it again so git stops hiding it.")
                            .size(11.0)
                            .color(pal().muted),
                    );
                    ui.add_space(10.0);
                    ScrollArea::vertical()
                        .id_salt("gui_hidden_scroll")
                        .auto_shrink([false, false])
                        .max_height(270.0)
                        .show(ui, |ui| {
                            if entries.is_empty() {
                                ui.label(
                                    RichText::new("Nothing is hidden.")
                                        .size(12.0)
                                        .color(pal().muted),
                                );
                            }
                            for (index, (path, skip)) in entries.iter().enumerate() {
                                let active = index == selected;
                                let response = Frame::new()
                                    .fill(if active {
                                        pal().accent_soft
                                    } else {
                                        pal().surface
                                    })
                                    .stroke(Stroke::new(1.0, pal().line))
                                    .corner_radius(CornerRadius::same(5))
                                    .inner_margin(Margin::symmetric(9, 7))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(if *skip { "S" } else { "H" })
                                                    .monospace()
                                                    .size(10.5)
                                                    .color(accent),
                                            );
                                            ui.label(
                                                RichText::new(path)
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(pal().body),
                                            );
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(if *skip {
                                                            "skip-worktree"
                                                        } else {
                                                            "assume-unchanged"
                                                        })
                                                        .size(10.0)
                                                        .color(pal().muted),
                                                    );
                                                },
                                            );
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());
                                if response.clicked() {
                                    selected = index;
                                    pick = Some(index);
                                }
                            }
                        });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !entries.is_empty(),
                                egui::Button::new(
                                    RichText::new("Show again")
                                        .size(11.5)
                                        .color(on_accent())
                                        .strong(),
                                )
                                .fill(accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            activate = true;
                        }
                        if ui.small_button("Close").clicked() {
                            cancel = true;
                        }
                    });
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        activate = true;
                    }
                });
            if let Some(index) = pick {
                self.app.overlay = Some(Overlay::Hidden { selected: index });
                if let Some(hidden) = self.app.hidden.as_mut() {
                    hidden.selected = index;
                }
            }
            if activate {
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Blame { .. })) {
            let lines = self.app.blame.clone().unwrap_or_default();
            let path = self.app.blame_path.clone();
            let mut close = false;
            egui::Modal::new(egui::Id::new("git-diff-blame"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(980.0 - 44.0, 650.0 - 44.0));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("Blame · {path}"))
                                .size(19.0)
                                .strong()
                                .color(pal().ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ScrollArea::vertical()
                        .id_salt("gui_blame_scroll")
                        .auto_shrink([false, false])
                        .max_height(540.0)
                        .show(ui, |ui| {
                            for line in lines {
                                ui.horizontal(|ui| {
                                    let short: String = line.oid.chars().take(7).collect();
                                    ui.label(
                                        RichText::new(short).monospace().size(10.0).color(accent),
                                    );
                                    ui.label(
                                        RichText::new(line.author).size(10.0).color(pal().muted),
                                    );
                                    ui.label(
                                        RichText::new(line.line.to_string())
                                            .monospace()
                                            .size(10.0)
                                            .color(pal().faint),
                                    );
                                    ui.label(
                                        RichText::new(line.text)
                                            .monospace()
                                            .size(11.0)
                                            .color(pal().body),
                                    );
                                });
                            }
                        });
                });
            if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Jobs)) {
            let mut close = false;
            let mut cancel_jobs = false;
            egui::Modal::new(egui::Id::new("git-diff-jobs"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(680.0 - 44.0, 480.0 - 44.0));
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Job log")
                                .size(20.0)
                                .strong()
                                .color(pal().ink),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                close = true;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ScrollArea::vertical()
                        .id_salt("gui_jobs_scroll")
                        .auto_shrink([false, false])
                        .max_height(350.0)
                        .show(ui, |ui| {
                            let log = self.app.jobs.log();
                            if log.is_empty() {
                                ui.label(
                                    RichText::new("Nothing has been written yet.")
                                        .size(12.0)
                                        .color(pal().muted),
                                );
                            }
                            for job in log {
                                let state = match job.state {
                                    crate::git::jobs::JobState::Queued => "queued",
                                    crate::git::jobs::JobState::Running => "running",
                                    crate::git::jobs::JobState::Done { ok: true } => "done",
                                    crate::git::jobs::JobState::Done { ok: false } => "failed",
                                    crate::git::jobs::JobState::Cancelled => "cancelled",
                                };
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(state).monospace().size(10.0).color(accent),
                                    );
                                    ui.label(
                                        RichText::new(&job.label).size(11.5).color(pal().body),
                                    );
                                    if !job.detail.is_empty() {
                                        ui.label(
                                            RichText::new(&job.detail)
                                                .size(10.5)
                                                .color(pal().muted),
                                        );
                                    }
                                });
                            }
                        });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                self.app.jobs.busy(),
                                egui::Button::new(RichText::new("Cancel queued jobs").size(11.0)),
                            )
                            .clicked()
                        {
                            cancel_jobs = true;
                        }
                    });
                });
            if cancel_jobs {
                self.send_ctrl('k');
            } else if close || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Repos { .. })) {
            let repos: Vec<(String, Option<String>)> = self
                .app
                .recent_repos
                .iter()
                .map(|path| {
                    (
                        path.to_string_lossy().into_owned(),
                        repo_status_label(path),
                    )
                })
                .collect();
            let mut pick = None;
            let mut cancel = false;
            egui::Modal::new(egui::Id::new("git-diff-repos"))
                .frame(modal_window_frame())
                .show(ctx, |ui| {
                    ui.set_min_size(vec2(620.0 - 44.0, 420.0 - 44.0));
                    ui.label(
                        RichText::new("Recent repositories")
                            .size(20.0)
                            .strong()
                            .color(pal().ink),
                    );
                    ui.add_space(10.0);
                    ScrollArea::vertical()
                        .id_salt("gui_repos_scroll")
                        .auto_shrink([false, false])
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for (index, (repo, status)) in repos.iter().enumerate() {
                                let label = match status {
                                    Some(status) => format!("{repo}  ·  {status}"),
                                    None => repo.clone(),
                                };
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(label)
                                                .monospace()
                                                .size(11.0)
                                                .color(pal().body),
                                        )
                                        .fill(pal().subtle)
                                        .stroke(Stroke::new(1.0, pal().line))
                                        .corner_radius(CornerRadius::same(5))
                                        .min_size(vec2(560.0, 28.0)),
                                    )
                                    .clicked()
                                {
                                    pick = Some(index);
                                }
                            }
                        });
                    ui.add_space(8.0);
                    if ui.small_button("Cancel").clicked() {
                        cancel = true;
                    }
                });
            if let Some(index) = pick {
                self.app.overlay = Some(Overlay::Repos { selected: index });
                self.send_key(KeyCode::Enter, KeyModifiers::NONE);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
            return;
        }

        if matches!(self.app.overlay, Some(Overlay::Composer(_))) {
            let mut submit = false;
            let mut cancel = false;
            let focus_subject = self.composer_focus_pending;
            self.composer_focus_pending = false;
            if let Some(Overlay::Composer(composer)) = self.app.overlay.as_mut() {
                egui::Modal::new(egui::Id::new("git-diff-composer"))
                    .frame(modal_window_frame())
                    .show(ctx, |ui| {
                        ui.set_min_size(vec2(620.0 - 44.0, 360.0 - 44.0));
                        ui.label(
                            RichText::new(if composer.amend {
                                "Amend commit"
                            } else {
                                "Commit changes"
                            })
                            .size(20.0)
                            .strong()
                            .color(pal().ink),
                        );
                        ui.add_space(10.0);
                        Frame::new()
                            .fill(pal().subtle)
                            .stroke(Stroke::new(1.0, pal().line))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                let subject_response = ui.add(
                                    TextEdit::singleline(&mut composer.subject)
                                        .hint_text("Subject")
                                        .font(FontId::proportional(12.5))
                                        .frame(Frame::NONE)
                                        .desired_width(ui.available_width()),
                                );
                                if focus_subject {
                                    subject_response.request_focus();
                                }
                                ui.add(
                                    TextEdit::multiline(&mut composer.body)
                                        .hint_text("Optional body")
                                        .font(FontId::proportional(11.5))
                                        .frame(Frame::NONE)
                                        .desired_width(ui.available_width())
                                        .desired_rows(4),
                                );
                            });
                        ui.add_space(8.0);
                        ui.checkbox(&mut composer.signoff, "Add sign-off");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Commit")
                                            .size(11.5)
                                            .color(on_accent())
                                            .strong(),
                                    )
                                    .fill(accent)
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(6)),
                                )
                                .clicked()
                            {
                                submit = true;
                            }
                            if ui.small_button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                        if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter)) {
                            submit = true;
                        }
                    });
            }
            if submit {
                self.send_key(KeyCode::Enter, KeyModifiers::CONTROL);
            } else if cancel {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            }
        }
    }

    fn show_notice(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        if let Some(request) = self.app.auth.as_ref() {
            let label = format!(
                "{} needs a credential — run it in the terminal",
                request.label()
            );
            egui::Area::new(egui::Id::new("git-diff-auth-banner"))
                .order(egui::Order::Foreground)
                .anchor(Align2::CENTER_TOP, vec2(0.0, 58.0))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal().red_soft)
                        .stroke(Stroke::new(1.0, pal().red))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(label).size(11.0).color(pal().ink));
                                if ui
                                    .button(RichText::new("Run in terminal").size(11.0))
                                    .clicked()
                                {
                                    actions.push(UiAction::RunInTerminal);
                                }
                            });
                        });
                });
        }
        if let Some(notice) = self.app.external_notice.clone() {
            egui::Area::new(egui::Id::new("git-diff-external-notice"))
                .order(egui::Order::Foreground)
                .anchor(Align2::RIGHT_TOP, vec2(-18.0, 58.0))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal().accent_soft)
                        .stroke(Stroke::new(1.0, pal().pill_stroke))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(notice).size(11.0).color(pal().ink));
                                if ui.small_button("Refresh").clicked() {
                                    actions.push(UiAction::Refresh);
                                }
                                if ui.small_button("×").clicked() {
                                    actions.push(UiAction::DismissExternalNotice);
                                }
                            });
                        });
                });
        }
        let sync_label = self
            .app
            .sync
            .as_ref()
            .map(|sync| sync.label().to_owned());
        if self.app.notice.is_none() && sync_label.is_none() {
            return;
        }
        let notice = self.app.notice.clone();
        egui::Area::new(egui::Id::new("git-diff-notice"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -42.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(pal().ink)
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(12, 8))
                    .shadow(Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_rgba_premultiplied(0, 0, 0, 35),
                    })
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            if let Some(sync) = &sync_label {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sync).size(11.0).color(on_accent()),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                            if let Some(notice) = &notice {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(notice).size(11.0).color(on_accent()),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                        });
                    });
            });
    }
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        sync_theme_palette(&ctx, &self.app.config);
        if self.app.tick() {
            ctx.request_repaint();
        }
        let now = Instant::now();
        if self.app.notice != self.last_notice {
            self.last_notice = self.app.notice.clone();
            let sticky = self.app.auth.is_some()
                || self.app.notice.as_deref().is_some_and(|notice| {
                    let lower = notice.to_lowercase();
                    ["fail", "error", "cannot", "could not", "refused", "blocked"]
                        .iter()
                        .any(|word| lower.contains(word))
                });
            self.notice_deadline = self.app.notice.as_ref().and_then(|_| {
                if sticky {
                    None
                } else {
                    Some(now + Duration::from_secs(4))
                }
            });
        }
        if self.app.auth.is_some() {
            self.notice_deadline = None;
        }
        if self.notice_deadline.is_some_and(|deadline| now >= deadline) {
            self.app.notice = None;
            self.last_notice = None;
            self.notice_deadline = None;
        }

        let modal_open = self.app.welcome
            || self.settings_open
            || self.palette_open
            || self.help_open
            || self.filter_modal.is_some()
            || self.app.overlay.is_some();

        // Escape closes only the topmost layer: an app overlay first, then
        // the GUI modals one at a time.
        if self.app.welcome {
            if ctx.input(|i| {
                i.key_pressed(egui::Key::Escape)
                    || i.key_pressed(egui::Key::Enter)
                    || i.key_pressed(egui::Key::Space)
            }) {
                self.app.welcome = false;
                self.app.notice = None;
            }
        } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.app.overlay.is_some() {
                self.send_key(KeyCode::Esc, KeyModifiers::NONE);
            } else if self.filter_modal.is_some() {
                self.filter_modal = None;
            } else if self.palette_open {
                self.palette_open = false;
            } else if self.help_open {
                self.help_open = false;
            } else if self.settings_open {
                self.settings_open = false;
            }
        }
        if self.palette_open && self.app.overlay.is_none() && self.filter_modal.is_none() {
            let (up, down, enter) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Enter),
                )
            });
            let found = palette_results(&self.palette_query);
            if up && !found.is_empty() {
                self.palette_selected = self.palette_selected.saturating_sub(1);
            }
            if down && !found.is_empty() {
                self.palette_selected = (self.palette_selected + 1).min(found.len() - 1);
            }
            if enter {
                if self.palette_query != self.last_palette_query {
                    self.palette_selected = 0;
                }
                if let Some(index) = found.get(self.palette_selected).copied() {
                    self.run_command(index);
                }
            }
            self.last_palette_query = self.palette_query.clone();
        }
        if !modal_open {
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma)) {
                self.settings_open = true;
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::P)) {
                self.palette_open = true;
                self.palette_query.clear();
                self.palette_selected = 0;
                self.last_palette_query.clear();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
                self.settings_open = true;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F2)) {
                self.help_open = true;
                self.help_query.clear();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::F3)) {
                self.send_key(KeyCode::F(3), KeyModifiers::NONE);
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::O)) {
                self.send_ctrl('o');
            }
            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::R)) {
                self.send_ctrl('r');
            }
        }
        let mut actions = Vec::new();
        if ctx.input(|i| {
            i.modifiers.command
                && (i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus))
        }) {
            actions.push(UiAction::Zoom(self.zoom + 0.1));
        } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Minus)) {
            actions.push(UiAction::Zoom(self.zoom - 0.1));
        } else if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Num0)) {
            actions.push(UiAction::Zoom(1.0));
        }
        if !modal_open && !ctx.text_edit_focused() {
            let place_key = ctx.input(|i| {
                if i.key_pressed(egui::Key::Num1) {
                    Some(Place::Changes)
                } else if i.key_pressed(egui::Key::Num2) {
                    Some(Place::History)
                } else if i.key_pressed(egui::Key::Num3) {
                    Some(Place::Branches)
                } else if i.key_pressed(egui::Key::Num4) {
                    Some(Place::Stash)
                } else if i.key_pressed(egui::Key::Num5) {
                    Some(Place::Merge)
                } else if i.key_pressed(egui::Key::Num6) {
                    Some(Place::Graph)
                } else {
                    None
                }
            });
            if let Some(place) = place_key {
                actions.push(UiAction::Place(place));
            }
        }
        if !modal_open && !ctx.text_edit_focused() {
            self.handle_keyboard(&ctx);
        }

        self.show_gitlab(ui, &mut actions);
        self.show_welcome(&ctx, &mut actions);
        if self.settings_open {
            self.show_settings(&ctx, &mut actions);
        }
        if self.palette_open {
            self.show_palette(&ctx, &mut actions);
        }
        if self.help_open {
            self.show_help(&ctx, &mut actions);
        }
        if self.filter_modal.is_some() {
            self.show_filter_modal(&ctx, &mut actions);
        }
        self.show_app_overlays(&ctx, &mut actions);
        self.show_notice(&ctx, &mut actions);
        for action in actions {
            self.apply_action(action, &ctx);
        }

        // Keep pending preview/refresh/background reads alive without
        // burning a core.
        if self.app.has_pending_work() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.notice_deadline.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

// ---- shared painting helpers ----------------------------------------------

fn paint_stats_right(
    painter: &egui::Painter,
    right: f32,
    center_y: f32,
    added: u64,
    removed: u64,
    binary: bool,
    colors: (Color32, Color32),
    font_size: f32,
    gap: f32,
) {
    let (add_color, del_color) = colors;
    let font = FontId::monospace(font_size);
    if binary {
        painter.text(
            egui::pos2(right, center_y),
            Align2::RIGHT_CENTER,
            "bin",
            font,
            del_color,
        );
        return;
    }
    let add = format!("+{added}");
    let del = format!("−{removed}");
    let add_w = painter
        .layout_no_wrap(add.clone(), font.clone(), add_color)
        .size()
        .x;
    let del_w = painter
        .layout_no_wrap(del.clone(), font.clone(), del_color)
        .size()
        .x;
    let x = right - add_w - del_w - gap;
    painter.text(
        egui::pos2(x, center_y),
        Align2::LEFT_CENTER,
        add,
        font.clone(),
        add_color,
    );
    painter.text(
        egui::pos2(x + add_w + gap, center_y),
        Align2::LEFT_CENTER,
        del,
        font,
        del_color,
    );
}

fn egui_key_event(
    key: egui::Key,
    modifiers: egui::Modifiers,
) -> Option<crossterm::event::KeyEvent> {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut mods = KeyModifiers::NONE;
    if modifiers.ctrl || modifiers.command {
        mods |= KeyModifiers::CONTROL;
    }
    if modifiers.shift {
        mods |= KeyModifiers::SHIFT;
    }
    if modifiers.alt {
        mods |= KeyModifiers::ALT;
    }
    let name = format!("{key:?}");
    let code = if name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic() {
        let c = (name.as_bytes()[0] as char).to_ascii_lowercase();
        KeyCode::Char(if modifiers.shift {
            c.to_ascii_uppercase()
        } else {
            c
        })
    } else if let Some(digit) = name.strip_prefix("Num")
        && digit.len() == 1
    {
        KeyCode::Char(digit.chars().next()?)
    } else {
        match key {
            egui::Key::ArrowUp => KeyCode::Up,
            egui::Key::ArrowDown => KeyCode::Down,
            egui::Key::ArrowLeft => KeyCode::Left,
            egui::Key::ArrowRight => KeyCode::Right,
            egui::Key::Escape => KeyCode::Esc,
            egui::Key::Tab => KeyCode::Tab,
            egui::Key::Backspace => KeyCode::Backspace,
            egui::Key::Enter => KeyCode::Enter,
            egui::Key::Space => KeyCode::Char(' '),
            egui::Key::Delete => KeyCode::Delete,
            egui::Key::Home => KeyCode::Home,
            egui::Key::End => KeyCode::End,
            egui::Key::PageUp => KeyCode::PageUp,
            egui::Key::PageDown => KeyCode::PageDown,
            egui::Key::Colon => KeyCode::Char(':'),
            egui::Key::Comma => KeyCode::Char(','),
            egui::Key::Backslash => KeyCode::Char('\\'),
            egui::Key::Slash => KeyCode::Char('/'),
            egui::Key::Pipe => KeyCode::Char('|'),
            egui::Key::Questionmark => KeyCode::Char('?'),
            egui::Key::Exclamationmark => KeyCode::Char('!'),
            egui::Key::OpenBracket => KeyCode::Char('['),
            egui::Key::CloseBracket => KeyCode::Char(']'),
            egui::Key::OpenCurlyBracket => KeyCode::Char('{'),
            egui::Key::CloseCurlyBracket => KeyCode::Char('}'),
            egui::Key::Backtick => KeyCode::Char('`'),
            egui::Key::Minus => KeyCode::Char('-'),
            egui::Key::Period => KeyCode::Char('.'),
            egui::Key::Plus => KeyCode::Char('+'),
            egui::Key::Equals => KeyCode::Char('='),
            egui::Key::Semicolon => KeyCode::Char(';'),
            egui::Key::Quote => KeyCode::Char('\''),
            _ => return None,
        }
    };
    Some(KeyEvent::new(code, mods))
}

fn modal_window_frame() -> Frame {
    Frame::new()
        .fill(pal().surface)
        .stroke(Stroke::new(1.0, pal().modal_stroke))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(22))
        .shadow(Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_rgba_premultiplied(0, 0, 0, 45),
        })
}

fn paint_pill(ui: &mut Ui, text: &str, fill: Color32, stroke: Color32, color: Color32) {
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5).color(color));
        });
}

// ---- App chrome ------------------------------------------------------------

fn flat_button(ui: &mut Ui, label: &str, tooltip: &str, active: bool) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).color(if active {
            pal().accent_dark
        } else {
            pal().body
        }))
        .fill(if active {
            pal().accent_soft
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if active {
            Stroke::new(1.0, pal().pill_stroke)
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(7))
        .min_size(vec2(0.0, 28.0)),
    )
    .on_hover_text(tooltip)
    .clicked()
}

fn link_button(ui: &mut Ui, label: &str, color: Color32) -> bool {
    ui.add(
        egui::Button::new(RichText::new(label).size(10.5).color(color))
            .frame(false)
            .min_size(vec2(0.0, 20.0)),
    )
    .clicked()
}

fn draw_place_icon(painter: &egui::Painter, center: egui::Pos2, place: Place, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    match place {
        Place::Changes => {
            for y in [-4.0, 0.0, 4.0] {
                painter.line_segment(
                    [
                        egui::pos2(center.x - 5.0, center.y + y),
                        egui::pos2(center.x + 1.0, center.y + y),
                    ],
                    stroke,
                );
            }
            painter.line_segment(
                [
                    egui::pos2(center.x + 4.0, center.y - 2.0),
                    egui::pos2(center.x + 4.0, center.y + 2.0),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(center.x + 2.0, center.y),
                    egui::pos2(center.x + 6.0, center.y),
                ],
                stroke,
            );
        }
        Place::History => {
            painter.circle_stroke(center, 5.5, stroke);
            painter.line_segment([center, egui::pos2(center.x, center.y - 3.0)], stroke);
            painter.line_segment([center, egui::pos2(center.x + 2.5, center.y + 1.5)], stroke);
        }
        Place::Branches => {
            painter.line_segment(
                [
                    egui::pos2(center.x - 4.0, center.y - 4.0),
                    egui::pos2(center.x - 4.0, center.y + 4.0),
                ],
                stroke,
            );
            painter.circle_filled(egui::pos2(center.x - 4.0, center.y - 4.0), 2.0, color);
            painter.circle_filled(egui::pos2(center.x - 4.0, center.y + 4.0), 2.0, color);
            painter.line_segment(
                [
                    egui::pos2(center.x - 4.0, center.y),
                    egui::pos2(center.x + 4.0, center.y - 3.0),
                ],
                stroke,
            );
            painter.circle_filled(egui::pos2(center.x + 4.0, center.y - 3.0), 2.0, color);
        }
        Place::Stash => {
            let outer = egui::Rect::from_center_size(center, vec2(14.0, 12.0));
            painter.rect_stroke(outer, CornerRadius::same(2), stroke, StrokeKind::Inside);
            painter.hline((center.x - 4.0)..=(center.x + 4.0), center.y, stroke);
            painter.line_segment(
                [
                    egui::pos2(center.x - 2.0, center.y - 3.5),
                    egui::pos2(center.x + 2.0, center.y - 3.5),
                ],
                stroke,
            );
        }
        Place::Merge => {
            let left_top = egui::pos2(center.x - 5.0, center.y - 5.0);
            let left_bottom = egui::pos2(center.x - 5.0, center.y + 5.0);
            let mid = egui::pos2(center.x - 1.0, center.y);
            let right = egui::pos2(center.x + 5.0, center.y);
            painter.line_segment([left_top, mid], stroke);
            painter.line_segment([left_bottom, mid], stroke);
            painter.line_segment([mid, right], stroke);
            for point in [left_top, left_bottom, right] {
                painter.circle_filled(point, 2.0, color);
            }
        }
        Place::Graph => {
            painter.line_segment(
                [
                    egui::pos2(center.x - 4.0, center.y - 5.0),
                    egui::pos2(center.x - 4.0, center.y + 5.0),
                ],
                stroke,
            );
            painter.circle_filled(egui::pos2(center.x - 4.0, center.y - 5.0), 2.2, color);
            painter.circle_filled(egui::pos2(center.x - 4.0, center.y), 2.2, color);
            painter.circle_filled(egui::pos2(center.x - 4.0, center.y + 5.0), 2.2, color);
            painter.line_segment(
                [
                    egui::pos2(center.x - 4.0, center.y),
                    egui::pos2(center.x + 3.0, center.y + 5.0),
                ],
                stroke,
            );
            painter.circle_filled(egui::pos2(center.x + 3.0, center.y + 5.0), 2.2, color);
        }
    }
}

fn draw_app_top(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let rect = ui.max_rect();
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, pal().line));
    ui.horizontal_centered(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(mark, CornerRadius::same(7), pal().accent);
        p.text(
            mark.center(),
            Align2::CENTER_CENTER,
            "gd",
            FontId::monospace(10.0),
            on_accent(),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new("git-diff")
                .size(14.0)
                .strong()
                .color(pal().ink),
        );
        ui.add_space(14.0);

        let repo = ui
            .add(
                egui::Button::new(
                    RichText::new(&app.repo_name)
                        .size(12.5)
                        .strong()
                        .color(pal().body),
                )
                .frame(false)
                .min_size(vec2(0.0, 28.0)),
            )
            .on_hover_text("Switch repository (Ctrl+O)");
        if repo.clicked() {
            actions.push(UiAction::Key(KeyCode::Char('o'), KeyModifiers::CONTROL));
        }
        ui.add_space(2.0);

        let mut branch = format!("Branch: {}", app.snapshot.head);
        if app.snapshot.ahead > 0 {
            branch.push_str(&format!(" · {} ahead", app.snapshot.ahead));
        }
        if app.snapshot.behind > 0 {
            branch.push_str(&format!(" · {} behind", app.snapshot.behind));
        }
        paint_pill(ui, &branch, pal().subtle, pal().line, pal().body);

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if flat_button(ui, "⚙", "Settings (Ctrl+,)", false) {
                actions.push(UiAction::OpenSettings);
            }
            if flat_button(ui, "?", "Key reference (F2)", false) {
                actions.push(UiAction::HelpOpen);
            }
            if flat_button(ui, "Log", "Job log (F3)", false) {
                actions.push(UiAction::Key(KeyCode::F(3), KeyModifiers::NONE));
            }
            let search = Frame::new()
                .fill(pal().subtle)
                .stroke(Stroke::new(1.0, pal().line))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        vec2(210.0, 22.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(
                                RichText::new("Search or go to…")
                                    .size(11.5)
                                    .color(pal().faint),
                            );
                            ui.add_space(12.0);
                            ui.label(RichText::new("Ctrl+P").size(10.0).color(pal().faint));
                        },
                    );
                })
                .response
                .interact(Sense::click());
            if search.on_hover_text("Command palette (Ctrl+P)").clicked() {
                actions.push(UiAction::PaletteOpen);
            }

            ui.add_space(4.0);
            let syncing = app.sync.is_some();
            if ui
                .add_enabled(
                    !syncing,
                    egui::Button::new(RichText::new("Push").size(12.0).color(pal().body))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(vec2(0.0, 28.0)),
                )
                .on_hover_text("Push current branch")
                .clicked()
            {
                actions.push(UiAction::SyncPush);
            }
            if ui
                .add_enabled(
                    !syncing,
                    egui::Button::new(RichText::new("Pull").size(12.0).color(pal().body))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(vec2(0.0, 28.0)),
                )
                .on_hover_text("Pull current branch")
                .clicked()
            {
                actions.push(UiAction::SyncPull);
            }
            if ui
                .add_enabled(
                    !syncing,
                    egui::Button::new(RichText::new("Fetch").size(12.0).color(pal().body))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .min_size(vec2(0.0, 28.0)),
                )
                .on_hover_text("Fetch remotes")
                .clicked()
            {
                actions.push(UiAction::SyncFetch);
            }
            if flat_button(ui, "↻", "Refresh", false) {
                actions.push(UiAction::Refresh);
            }
            ui.add_space(2.0);
        });
    });
}

fn draw_nav_rail(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let rect = ui.max_rect();
    ui.painter()
        .vline(rect.right(), rect.y_range(), Stroke::new(1.0, pal().line));
    ui.add_space(10.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
        let tabs = [
            ("Changes", Place::Changes, app.snapshot.entries.len(), "1"),
            ("History", Place::History, app.history.commits.len(), "2"),
            (
                "Branches",
                Place::Branches,
                app.branches.refs.branches.len()
                    + app.branches.refs.remotes.len()
                    + app.branches.refs.tags.len(),
                "3",
            ),
            ("Stash", Place::Stash, app.stash.entries.len(), "4"),
            ("Merge", Place::Merge, app.counts.conflicts, "5"),
            ("Graph", Place::Graph, 0, "6"),
        ];
        for (label, place, badge, shortcut) in tabs {
            let active = app.place == place;
            let (r, response) = ui.allocate_exact_size(vec2(64.0, 58.0), Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    format!("{label} ({shortcut})"),
                )
            });
            let p = ui.painter();
            if active {
                p.rect_filled(r, CornerRadius::same(10), pal().accent_soft);
                p.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(r.left(), r.top() + 10.0),
                        egui::pos2(r.left() + 3.0, r.bottom() - 10.0),
                    ),
                    CornerRadius::same(2),
                    pal().accent,
                );
            } else if response.hovered() {
                p.rect_filled(r, CornerRadius::same(10), pal().hover);
            }
            let color = if active {
                pal().accent_dark
            } else {
                pal().muted
            };
            draw_place_icon(
                p,
                egui::pos2(r.center().x, r.center().y - 7.0),
                place,
                color,
            );
            p.text(
                egui::pos2(r.center().x, r.center().y + 14.0),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.0),
                if active {
                    pal().accent_dark
                } else {
                    pal().muted
                },
            );
            if badge > 0 {
                let text = if badge > 99 {
                    "99+".to_owned()
                } else {
                    badge.to_string()
                };
                let w = if badge > 9 { 22.0 } else { 16.0 };
                let br = egui::Rect::from_min_size(
                    egui::pos2(r.right() - w + 1.0, r.top() + 2.0),
                    vec2(w, 13.0),
                );
                p.rect_filled(
                    br,
                    CornerRadius::same(6),
                    if place == Place::Merge && badge > 0 {
                        pal().red
                    } else {
                        pal().accent
                    },
                );
                p.text(
                    br.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(8.0),
                    on_accent(),
                );
            }
            if response
                .on_hover_text(format!("{label} ({shortcut})"))
                .clicked()
            {
                actions.push(UiAction::Place(place));
            }
        }
    });
}

// ---- Changes ---------------------------------------------------------------

fn draw_changes_sidebar(
    ui: &mut Ui,
    app: &mut App,
    commit_subject: &mut String,
    commit_body: &mut String,
    commit_signoff: &mut bool,
    actions: &mut Vec<UiAction>,
) {
    let width = ui.available_width();
    let rect = ui.max_rect();
    ui.painter()
        .vline(rect.right(), rect.y_range(), Stroke::new(1.0, pal().line));

    ui.allocate_ui_with_layout(
        vec2(width, 40.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(12.0);
            ui.label(
                RichText::new("Changes")
                    .size(13.0)
                    .strong()
                    .color(pal().ink),
            );
            ui.label(
                RichText::new(app.snapshot.entries.len().to_string())
                    .size(10.5)
                    .color(pal().muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                if flat_button(ui, "↻", "Refresh", false) {
                    actions.push(UiAction::Refresh);
                }
                if flat_button(ui, "Hidden", "Hidden files", false) {
                    actions.push(UiAction::Key(KeyCode::F(4), KeyModifiers::NONE));
                }
                if flat_button(ui, "Stage all", "Stage every unstaged change", false) {
                    actions.push(UiAction::StageAll);
                }
            });
        },
    );

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        let field_w = (width - 20.0).max(80.0);
        Frame::new()
            .fill(pal().subtle)
            .stroke(Stroke::new(1.0, pal().line))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_width((field_w - 18.0).max(40.0));
                let mut filter = app.filter.clone();
                let response = ui.add(
                    TextEdit::singleline(&mut filter)
                        .hint_text("Filter files")
                        .font(FontId::proportional(11.5))
                        .frame(Frame::NONE)
                        .desired_width(f32::INFINITY),
                );
                if response.changed() {
                    app.set_filter_text(&filter);
                }
            });
    });
    ui.add_space(6.0);

    let composer_h = 172.0;
    let list_h = (ui.available_height() - composer_h).max(80.0);
    let sections = build_sections(app);
    ui.allocate_ui_with_layout(vec2(width, list_h), Layout::top_down(Align::Min), |ui| {
        ScrollArea::vertical()
            .id_salt("changes_files_scroll")
            .auto_shrink([false, false])
            .max_height(list_h)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if sections.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        let text = crate::diagnostics::empty_worktree(
                            !app.filter.trim().is_empty(),
                        );
                        ui.label(RichText::new(text).size(12.0).color(pal().muted));
                    });
                }
                for section in &sections {
                    draw_section_header(ui, section, actions);
                    for file in &section.files {
                        draw_file_row(ui, file, actions);
                    }
                }
            });
    });

    let divider_y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        divider_y,
        Stroke::new(1.0, pal().line),
    );
    ui.add_space(9.0);
    let (files, added, removed) = staged_totals(app);
    let has_head = app.repo.head_exists().unwrap_or(false);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new("Commit").size(11.5).strong().color(pal().ink));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            if files == 0 {
                ui.label(
                    RichText::new("No staged files")
                        .size(10.0)
                        .color(pal().faint),
                );
            } else {
                ui.label(
                    RichText::new(format!("{files} staged  +{added} −{removed}"))
                        .size(10.0)
                        .color(pal().muted),
                );
            }
        });
    });
    ui.add_space(6.0);
    let inner_w = (width - 24.0).max(100.0);
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.allocate_ui_with_layout(vec2(inner_w, 0.0), Layout::top_down(Align::Min), |ui| {
            Frame::new()
                .fill(pal().surface)
                .stroke(Stroke::new(1.0, pal().line))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 16.0).max(40.0));
                    ui.add(
                        TextEdit::singleline(commit_subject)
                            .hint_text("Summary")
                            .font(FontId::proportional(12.0))
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY),
                    );
                });
            ui.add_space(4.0);
            Frame::new()
                .fill(pal().surface)
                .stroke(Stroke::new(1.0, pal().line))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 16.0).max(40.0));
                    ui.add(
                        TextEdit::multiline(commit_body)
                            .hint_text("Description (optional)")
                            .font(FontId::proportional(11.5))
                            .frame(Frame::NONE)
                            .desired_width(f32::INFINITY)
                            .desired_rows(2),
                    );
                });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.checkbox(
                    commit_signoff,
                    RichText::new("Sign-off").size(10.0).color(pal().muted),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_commit = files > 0 && !commit_subject.trim().is_empty();
                    if ui
                        .add_enabled(
                            can_commit,
                            egui::Button::new(
                                RichText::new("Commit")
                                    .size(11.5)
                                    .strong()
                                    .color(on_accent()),
                            )
                            .fill(pal().accent)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(vec2(78.0, 26.0)),
                        )
                        .on_hover_text(if files == 0 {
                            "Stage a change first"
                        } else {
                            "Commit staged changes (Ctrl+Enter)"
                        })
                        .clicked()
                    {
                        actions.push(UiAction::CommitDraft {
                            subject: commit_subject.clone(),
                            body: commit_body.clone(),
                            signoff: *commit_signoff,
                        });
                    }
                    if ui
                        .add_enabled(
                            has_head,
                            egui::Button::new(RichText::new("Amend").size(10.5).color(pal().body))
                                .fill(pal().surface)
                                .stroke(Stroke::new(1.0, pal().line))
                                .corner_radius(CornerRadius::same(5))
                                .min_size(vec2(0.0, 26.0)),
                        )
                        .on_hover_text("Amend the last commit")
                        .clicked()
                    {
                        actions.push(UiAction::OpenCommit(CommitIntent::Amend));
                    }
                    if ui
                        .add_enabled(
                            has_head,
                            egui::Button::new(RichText::new("Undo").size(10.5).color(pal().muted))
                                .frame(false)
                                .min_size(vec2(0.0, 24.0)),
                        )
                        .on_hover_text("Undo last commit")
                        .clicked()
                    {
                        actions.push(UiAction::Key(KeyCode::Char('z'), KeyModifiers::CONTROL));
                    }
                });
            });
        });
    });
}

fn draw_section_header(ui: &mut Ui, section: &SectionView, actions: &mut Vec<UiAction>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, 30.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(12.0);
            let title = match section.group {
                Group::Staged => "Staged",
                Group::Changes => "Changes",
                Group::Conflicts => "Conflicts",
                Group::Untracked => "Untracked",
            };
            ui.label(
                RichText::new(title.to_uppercase())
                    .size(10.5)
                    .strong()
                    .color(pal().muted),
            );
            ui.label(
                RichText::new(section.count.to_string())
                    .size(10.5)
                    .color(pal().faint),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let action = if section.group == Group::Staged {
                    "Unstage all"
                } else {
                    "Stage all"
                };
                if link_button(ui, action, pal().accent) {
                    actions.push(UiAction::StageSection(section.header_row));
                }
                if section.group != Group::Staged && link_button(ui, "Discard", pal().red) {
                    actions.push(UiAction::DiscardSection(section.header_row));
                }
            });
        },
    );
    ui.add_space(2.0);
}

fn draw_file_row(ui: &mut Ui, file: &FileView, actions: &mut Vec<UiAction>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Button,
            true,
            format!("{} {} +{} -{}", file.indicator, file.path, file.added, file.removed),
        )
    });
    let p = ui.painter();
    if file.selected {
        p.rect_filled(rect, CornerRadius::ZERO, pal().blue_soft);
        p.rect_filled(
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + 2.0, rect.bottom())),
            CornerRadius::ZERO,
            pal().accent,
        );
    } else if response.hovered() {
        p.rect_filled(rect, CornerRadius::ZERO, pal().hover);
    }

    let badge = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 18.0, rect.center().y),
        vec2(16.0, 16.0),
    );
    p.rect_filled(
        badge,
        CornerRadius::same(3),
        if file.selected {
            pal().selected_bg
        } else {
            pal().subtle
        },
    );
    p.rect_stroke(
        badge,
        CornerRadius::same(3),
        Stroke::new(1.0, pal().line),
        StrokeKind::Inside,
    );
    p.text(
        badge.center(),
        Align2::CENTER_CENTER,
        file.indicator.to_string(),
        FontId::monospace(9.0),
        match file.group {
            Group::Untracked => pal().green,
            Group::Conflicts => pal().red,
            _ => pal().muted,
        },
    );

    let text_clip = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 32.0, rect.top()),
        egui::pos2(rect.right() - 100.0, rect.bottom()),
    );
    let clipped = p.with_clip_rect(text_clip);
    clipped.text(
        egui::pos2(rect.left() + 32.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        &file.file_name,
        FontId::proportional(13.0),
        if file.selected {
            pal().selected_text
        } else {
            pal().ink
        },
    );
    clipped.text(
        egui::pos2(rect.left() + 32.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        &file.parent,
        FontId::proportional(10.0),
        pal().faint,
    );

    paint_stats_right(
        p,
        rect.right() - 50.0,
        rect.center().y,
        file.added,
        file.removed,
        file.binary,
        (pal().green, pal().red),
        9.5,
        4.0,
    );
    let action = if file.group == Group::Staged {
        "−"
    } else {
        "+"
    };
    p.text(
        egui::pos2(rect.right() - 31.0, rect.center().y),
        Align2::CENTER_CENTER,
        action,
        FontId::monospace(12.0),
        if file.selected || response.hovered() {
            pal().accent_dark
        } else {
            pal().muted
        },
    );
    p.text(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        Align2::CENTER_CENTER,
        "×",
        FontId::proportional(12.0),
        if response.hovered() {
            pal().red
        } else {
            pal().faint
        },
    );

    let response = response.on_hover_text(&file.path);
    response.context_menu(|ui| {
        let stage_label = if file.group == Group::Staged {
            "Unstage file"
        } else {
            "Stage file"
        };
        if ui.button(stage_label).clicked() {
            actions.push(UiAction::StageRow(file.row_index));
            ui.close();
        }
        if file.group != Group::Staged && ui.button("Discard changes").clicked() {
            actions.push(UiAction::DiscardRow(file.row_index));
            ui.close();
        }
        ui.separator();
        if ui.button("Open in editor").clicked() {
            actions.push(UiAction::SelectRow(file.row_index));
            actions.push(UiAction::OpenEditor);
            ui.close();
        }
        if ui.button("Mark").clicked() {
            actions.push(UiAction::SelectRow(file.row_index));
            actions.push(UiAction::ToggleMark);
            ui.close();
        }
        if ui.button("Copy path").clicked() {
            actions.push(UiAction::Copy(file.path.clone()));
            ui.close();
        }
        ui.separator();
        if ui.button("Rename").clicked() {
            actions.push(UiAction::SelectRow(file.row_index));
            actions.push(UiAction::Key(KeyCode::Char('R'), KeyModifiers::NONE));
            ui.close();
        }
        if ui.button("Delete").clicked() {
            actions.push(UiAction::SelectRow(file.row_index));
            actions.push(UiAction::Key(KeyCode::Char('D'), KeyModifiers::NONE));
            ui.close();
        }
        if ui.button("Ignore").clicked() {
            actions.push(UiAction::SelectRow(file.row_index));
            actions.push(UiAction::Key(KeyCode::Char('i'), KeyModifiers::NONE));
            ui.close();
        }
    });

    if response.clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        if pos.x >= rect.right() - 22.0 {
            actions.push(UiAction::DiscardRow(file.row_index));
        } else if pos.x >= rect.right() - 42.0 {
            actions.push(UiAction::StageRow(file.row_index));
        } else {
            actions.push(UiAction::SelectRow(file.row_index));
        }
    }
}

fn draw_changes_diff(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let width = ui.available_width().max(200.0);
    if let Some(entry) = app
        .selected_entry()
        .filter(|entry| entry.kind == crate::git::status::Kind::Unmerged)
    {
        let path = entry.path.clone();
        ui.vertical_centered(|ui| {
            ui.add_space(110.0);
            ui.label(
                RichText::new("Merge conflict")
                    .size(15.0)
                    .strong()
                    .color(pal().ink),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("{path} has unresolved conflicts."))
                    .size(11.5)
                    .color(pal().muted),
            );
            ui.add_space(12.0);
            if ui
                .add(
                    egui::Button::new(
                        RichText::new("Resolve conflict")
                            .size(11.5)
                            .strong()
                            .color(on_accent()),
                    )
                    .fill(pal().accent)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(6))
                    .min_size(vec2(132.0, 28.0)),
                )
                .clicked()
            {
                actions.push(UiAction::SelectRow(app.selected));
            }
        });
        return;
    }
    let Some(diff) = app.diff.as_ref() else {
        ui.vertical_centered(|ui| {
            ui.add_space(120.0);
            ui.label(
                RichText::new("No file selected")
                    .size(14.0)
                    .strong()
                    .color(pal().body),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Pick a changed file on the left to inspect its patch.")
                    .size(11.5)
                    .color(pal().muted),
            );
        });
        return;
    };

    let status = app
        .snapshot
        .entries
        .iter()
        .find(|entry| entry.path == diff.path)
        .map(|entry| {
            if diff.staged && entry.xy.0 != '.' {
                entry.xy.0
            } else {
                entry.indicator()
            }
        })
        .unwrap_or_else(|| {
            if diff.added > 0 && diff.deleted > 0 {
                'M'
            } else if diff.added > 0 {
                'A'
            } else if diff.deleted > 0 {
                'D'
            } else {
                '·'
            }
        });

    ui.allocate_ui_with_layout(
        vec2(width, 46.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(14.0);
            let (badge, badge_response) =
                ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            badge_response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Label,
                    true,
                    format!("File status {status}"),
                )
            });
            let p = ui.painter();
            p.rect_filled(badge, CornerRadius::same(4), pal().subtle);
            p.rect_stroke(
                badge,
                CornerRadius::same(4),
                Stroke::new(1.0, pal().line),
                StrokeKind::Inside,
            );
            p.text(
                badge.center(),
                Align2::CENTER_CENTER,
                status.to_string(),
                FontId::monospace(10.0),
                pal().muted,
            );
            ui.add_space(6.0);
            let (raw_name, raw_parent) = display_parts(&diff.path);
            let name = clip_text(&raw_name, if width < 560.0 { 16 } else { 26 });
            ui.label(RichText::new(name).size(13.0).strong().color(pal().ink));
            if !raw_parent.is_empty() && raw_parent != "project root" {
                let parent = clip_text(&raw_parent, if width < 560.0 { 10 } else { 18 });
                ui.label(
                    RichText::new(format!("/ {parent}"))
                        .size(11.0)
                        .color(pal().muted),
                );
            }
            paint_pill(
                ui,
                if diff.staged {
                    "Staged"
                } else {
                    "Working tree"
                },
                pal().blue_soft,
                pal().pill_stroke,
                pal().blue,
            );
            ui.label(
                RichText::new(format!("+{}", diff.added))
                    .monospace()
                    .size(10.5)
                    .color(pal().green),
            );
            ui.label(
                RichText::new(format!("−{}", diff.deleted))
                    .monospace()
                    .size(10.5)
                    .color(pal().red),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                for layout in [DiffLayout::Split, DiffLayout::Inline] {
                    let active = diff.model.layout == layout;
                    if ui
                        .add(
                            egui::Button::new(RichText::new(layout.label()).size(10.5).color(
                                if active {
                                    pal().accent_dark
                                } else {
                                    pal().muted
                                },
                            ))
                            .fill(if active {
                                pal().accent_soft
                            } else {
                                pal().surface
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if active {
                                    pal().pill_stroke
                                } else {
                                    pal().line
                                },
                            ))
                            .corner_radius(CornerRadius::same(5))
                            .min_size(vec2(48.0, 24.0)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::DiffLayout(layout));
                    }
                }
            });
        },
    );

    let divider_y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        divider_y,
        Stroke::new(1.0, pal().line_soft),
    );

    ui.allocate_ui_with_layout(
        vec2(width, 34.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(12.0);
            let hunks = diff.model.hunks.len().max(1);
            let current = diff
                .model
                .hunks
                .iter()
                .take_while(|&&hunk| hunk <= diff.row)
                .count()
                .max(1);
            ui.label(
                RichText::new(format!("Hunk {current}/{hunks}"))
                    .size(10.5)
                    .color(pal().hunk_text),
            );
            ui.label(
                RichText::new(format!("· line {}", diff.cursor_line().unwrap_or(1)))
                    .size(10.5)
                    .color(pal().muted),
            );
            if let Some(query) = &diff.query
                && !query.is_empty()
            {
                let label = if query.chars().count() > 18 {
                    format!("find: {}…", query.chars().take(17).collect::<String>())
                } else {
                    format!("find: {query}")
                };
                paint_pill(
                    ui,
                    &label,
                    pal().accent_soft,
                    pal().warn_stroke,
                    pal().accent_dark,
                );
            }
            if diff.ignore_whitespace {
                paint_pill(
                    ui,
                    "whitespace ignored",
                    pal().accent_soft,
                    pal().warn_stroke,
                    pal().accent_dark,
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing = vec2(3.0, 4.0);
                let stage_label = if diff.visual.is_some() {
                    if diff.staged {
                        "Unstage lines"
                    } else {
                        "Stage lines"
                    }
                } else if diff.staged {
                    "Unstage hunk"
                } else {
                    "Stage hunk"
                };
                if flat_button(ui, stage_label, "Apply to the hunk or selection", false) {
                    actions.push(UiAction::DiffStageHunk);
                }
                if flat_button(
                    ui,
                    "Select",
                    "Toggle line selection (v)",
                    diff.visual.is_some(),
                ) {
                    actions.push(UiAction::DiffToggleVisual);
                }
                if flat_button(
                    ui,
                    "Discard",
                    "Discard selected lines",
                    diff.visual.is_some(),
                ) {
                    actions.push(UiAction::DiffDiscardVisual);
                }
                ui.menu_button(RichText::new("More…").size(10.5), |ui| {
                    let query_label = if diff.context_folded {
                        "Unfold context"
                    } else {
                        "Fold context"
                    };
                    if ui.button(RichText::new(query_label).size(11.0)).clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('f'), KeyModifiers::NONE));
                        ui.close();
                    }
                    let wrap_label = if diff.wrap_lines {
                        "Disable line wrap"
                    } else {
                        "Wrap long lines"
                    };
                    if ui.button(RichText::new(wrap_label).size(11.0)).clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('T'), KeyModifiers::NONE));
                        ui.close();
                    }
                    if ui
                        .button(RichText::new("Find in diff").size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::FilterOpen(FilterTarget::DiffSearch));
                        ui.close();
                    }
                    let whitespace_label = if diff.ignore_whitespace {
                        "Show whitespace changes"
                    } else {
                        "Ignore whitespace"
                    };
                    if ui
                        .button(RichText::new(whitespace_label).size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::DiffToggleWhitespace);
                        ui.close();
                    }
                    let minimap_label = if app.config.minimap {
                        "Hide minimap"
                    } else {
                        "Show minimap"
                    };
                    if ui
                        .button(RichText::new(minimap_label).size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::ChangeSetting(Setting::Minimap, true));
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(RichText::new("Copy line").size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::DiffCopyLine);
                        ui.close();
                    }
                    if ui
                        .button(RichText::new("Copy patch").size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::DiffCopyPatch);
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(RichText::new("Reload patch").size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE));
                        ui.close();
                    }
                    if ui
                        .button(RichText::new("Open in editor").size(11.0))
                        .clicked()
                    {
                        actions.push(UiAction::OpenEditor);
                        ui.close();
                    }
                    if ui.button(RichText::new("Copy path").size(11.0)).clicked() {
                        actions.push(UiAction::Copy(diff.path.clone()));
                        ui.close();
                    }
                });
                if flat_button(ui, ">", "Next hunk (n)", false) {
                    actions.push(UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE));
                }
                if flat_button(ui, "<", "Previous hunk (p)", false) {
                    actions.push(UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE));
                }
            });
        },
    );

    let divider_y = ui.cursor().top();
    ui.painter().hline(
        ui.max_rect().x_range(),
        divider_y,
        Stroke::new(1.0, pal().line),
    );

    let patch_top = ui.cursor().top();
    let patch_right = ui.max_rect().right();
    let patch_h = ui.available_height().max(40.0);
    let clicked = if diff.model.layout == DiffLayout::Split {
        draw_diff_split(ui, diff, width, patch_h)
    } else {
        let mut clicked = None;
        ScrollArea::vertical()
            .id_salt(("changes_patch_scroll", diff.path.as_str()))
            .auto_shrink([false, false])
            .max_height(patch_h)
            .show(ui, |ui| {
                clicked = draw_diff_inline(ui, diff, ui.available_width());
            });
        clicked
    };
    if app.config.minimap {
        let rect = egui::Rect::from_min_size(
            egui::pos2(patch_right - 9.0, patch_top + 3.0),
            vec2(6.0, (patch_h - 6.0).max(10.0)),
        );
        paint_diff_minimap(ui, diff, rect);
    }
    if let Some(row) = clicked {
        actions.push(UiAction::DiffRow(row));
    }
}

// ---- diff rendering --------------------------------------------------------



fn paint_diff_minimap(ui: &Ui, diff: &crate::app::DiffState, rect: egui::Rect) {
    let total = diff.model.len().max(1);
    let scale = rect.height() / total as f32;
    let painter = ui.painter();
    for (index, row) in diff.model.rows.iter().enumerate() {
        let Some(side) = row.side() else {
            continue;
        };
        let color = match side.kind {
            LineKind::Add => pal().green,
            LineKind::Del => pal().red,
            LineKind::Context | LineKind::NoNewline => continue,
        };
        let y = rect.top() + index as f32 * scale;
        let height = scale.max(1.0).min(rect.bottom() - y).max(1.0);
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(rect.left(), y), vec2(rect.width(), height)),
            0.0,
            color,
        );
    }
    let cursor_y = rect.top() + (diff.row.min(total - 1) as f32 * scale).min(rect.height() - 2.0);
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(rect.left() - 1.0, cursor_y), vec2(rect.width() + 2.0, 2.0)),
        0.0,
        pal().accent,
    );
}

fn syntax_segment<'a>(segments: &'a [Segment], offset: usize) -> Option<&'a Segment> {
    segments
        .iter()
        .find(|segment| segment.start <= offset && offset < segment.end)
}

fn word_add_bg() -> Color32 {
    if DARK.load(Ordering::Relaxed) {
        Color32::from_rgb(34, 84, 58)
    } else {
        Color32::from_rgb(172, 238, 187)
    }
}

fn word_del_bg() -> Color32 {
    if DARK.load(Ordering::Relaxed) {
        Color32::from_rgb(112, 42, 48)
    } else {
        Color32::from_rgb(255, 206, 203)
    }
}

fn paint_side_syntax(
    painter: &egui::Painter,
    rect: egui::Rect,
    x: f32,
    side: &Side,
    old_side: bool,
    diff: &crate::app::DiffState,
    font_size: f32,
    base_color: Color32,
) {
    let source = match side.kind {
        LineKind::Add => Source::New,
        LineKind::Del => Source::Old,
        _ if old_side => Source::Old,
        _ => Source::New,
    };
    let segments = diff.styles.line(source, side.source.0, side.source.1);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut run = String::new();
    let mut run_color = base_color;
    let mut run_bg = Color32::TRANSPARENT;
    let flush = |job: &mut LayoutJob, run: &mut String, color: Color32, background: Color32| {
        if run.is_empty() {
            return;
        }
        let format = TextFormat {
            font_id: FontId::monospace(font_size),
            color,
            background,
            ..Default::default()
        };
        job.append(run, 0.0, format);
        run.clear();
    };
    for (offset, ch) in side.text.char_indices() {
        let mut color = base_color;
        if let Some(segment) = syntax_segment(&segments, offset)
            && let Some(rgb) = segment.color
        {
            color = Color32::from_rgb(rgb.r, rgb.g, rgb.b);
        }
        let emphasized = side.emphasis.iter().any(|range| range.contains(&offset));
        let background = if emphasized {
            match side.kind {
                LineKind::Add => word_add_bg(),
                LineKind::Del => word_del_bg(),
                _ => Color32::TRANSPARENT,
            }
        } else {
            Color32::TRANSPARENT
        };
        if color != run_color || background != run_bg {
            flush(&mut job, &mut run, run_color, run_bg);
            run_color = color;
            run_bg = background;
        }
        if ch == '\t' {
            run.push_str("    ");
        } else {
            run.push(ch);
        }
    }
    flush(&mut job, &mut run, run_color, run_bg);
    let galley = painter.layout_job(job);
    let pos = egui::pos2(x, rect.center().y - galley.size().y * 0.5);
    painter.galley(pos, galley, base_color);
}

fn diff_row_accessible_label(row: &DiffRow) -> String {
    fn side_label(prefix: &str, side: &Side) -> String {
        let kind = match side.kind {
            LineKind::Add => "added",
            LineKind::Del => "removed",
            LineKind::Context => "context",
            LineKind::NoNewline => "no newline",
        };
        let number = side
            .no
            .map(|no| format!(" line {no}"))
            .unwrap_or_default();
        let mut text: String = side.text.chars().take(120).collect();
        if side.text.chars().count() > 120 {
            text.push('…');
        }
        if text.trim().is_empty() {
            format!("{prefix}{kind}{number}")
        } else {
            format!("{prefix}{kind}{number}: {text}")
        }
    }
    match row {
        DiffRow::Note(text) => format!("Diff note: {text}"),
        DiffRow::Line { left, right } => match (left, right) {
            (Some(left), Some(right))
                if left.text == right.text && left.kind == right.kind =>
            {
                side_label("", left)
            }
            (Some(left), Some(right)) => format!(
                "{}; {}",
                side_label("old ", left),
                side_label("new ", right)
            ),
            (Some(side), None) | (None, Some(side)) => side_label("", side),
            (None, None) => "Diff line".to_owned(),
        },
    }
}

fn draw_diff_inline(ui: &mut Ui, diff: &crate::app::DiffState, width: f32) -> Option<usize> {
    let row_h = 23.0;
    let mut clicked = None;
    for (index, row) in diff.model.rows.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                diff_row_accessible_label(row),
            )
        });
        let p = ui.painter();
        match row {
            DiffRow::Line { left, right } => {
                let side = right.as_ref().or(left.as_ref());
                let kind = side.map(|side| side.kind).unwrap_or(LineKind::Context);
                let fill = match kind {
                    LineKind::Add => pal().green_soft,
                    LineKind::Del => pal().red_soft,
                    LineKind::Context | LineKind::NoNewline => pal().surface,
                };
                p.rect_filled(rect, CornerRadius::ZERO, fill);
                let clipped = p.with_clip_rect(rect);
                if let Some(side) = side {
                    if let Some(no) = side.no {
                        clipped.text(
                            egui::pos2(rect.left() + 34.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            no.to_string(),
                            FontId::monospace(9.5),
                            pal().faint_text,
                        );
                    }
                    let (sign, sign_color) = match kind {
                        LineKind::Add => ("+", pal().green),
                        LineKind::Del => ("−", pal().red),
                        _ => ("", pal().faint),
                    };
                    clipped.text(
                        egui::pos2(rect.left() + 50.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        sign,
                        FontId::monospace(10.5),
                        sign_color,
                    );
                    let text_color = match kind {
                        LineKind::Add => pal().green_text,
                        LineKind::Del => pal().red_text,
                        _ => pal().body,
                    };
                    paint_side_syntax(
                        &clipped,
                        rect,
                        rect.left() + 60.0,
                        side,
                        right.is_none(),
                        diff,
                        11.0,
                        text_color,
                    );
                }
            }
            DiffRow::Note(text) => {
                p.rect_filled(rect, CornerRadius::ZERO, pal().subtle);
                p.text(
                    egui::pos2(rect.left() + 60.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(10.5),
                    pal().muted,
                );
            }
        }
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

fn draw_diff_split(
    ui: &mut Ui,
    diff: &crate::app::DiffState,
    width: f32,
    height: f32,
) -> Option<usize> {
    let pane_h = 27.0;
    let (head, _) = ui.allocate_exact_size(vec2(width, pane_h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(head, CornerRadius::ZERO, pal().subtle);
    p.rect_filled(
        egui::Rect::from_min_max(egui::pos2(head.center().x, head.top()), head.max),
        CornerRadius::ZERO,
        on_accent(),
    );
    p.hline(head.x_range(), head.bottom(), Stroke::new(1.0, pal().line));
    p.vline(
        head.center().x,
        head.y_range(),
        Stroke::new(1.0, pal().line),
    );
    let (name, _) = display_parts(&diff.path);
    p.with_clip_rect(egui::Rect::from_min_max(
        head.min,
        egui::pos2(head.center().x - 4.0, head.bottom()),
    ))
    .text(
        egui::pos2(head.left() + 10.0, head.center().y),
        Align2::LEFT_CENTER,
        format!("{name} · Index"),
        FontId::proportional(10.5),
        pal().line_no,
    );
    p.with_clip_rect(egui::Rect::from_min_max(
        egui::pos2(head.center().x + 4.0, head.top()),
        head.max,
    ))
    .text(
        egui::pos2(head.center().x + 10.0, head.center().y),
        Align2::LEFT_CENTER,
        format!("{name} · Working Tree"),
        FontId::proportional(10.5),
        pal().line_no,
    );

    let remaining = (height - pane_h).max(40.0);
    let mut clicked = None;
    ScrollArea::vertical()
        .id_salt(("vscode_diff_scroll", diff.path.as_str()))
        .auto_shrink([false, false])
        .max_height(remaining)
        .show(ui, |ui| {
            let row_w = ui.available_width();
            let hunks = &diff.model.hunks;
            let hunk_rows: std::collections::HashSet<usize> = hunks.iter().copied().collect();
            for (index, row) in diff.model.rows.iter().enumerate() {
                if hunk_rows.contains(&index) {
                    let (hunk_rect, hunk_response) =
                        ui.allocate_exact_size(vec2(row_w, 25.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(hunk_rect, CornerRadius::ZERO, pal().subtle);
                    p.hline(
                        hunk_rect.x_range(),
                        hunk_rect.bottom(),
                        Stroke::new(1.0, pal().line_soft),
                    );
                    let hunk_no = hunks.iter().position(|start| *start == index).unwrap_or(0) + 1;
                    let start_line = diff
                        .model
                        .rows
                        .get(index)
                        .and_then(|row| row.side())
                        .and_then(|side| side.no)
                        .unwrap_or(1);
                    hunk_response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Label,
                            true,
                            format!("Hunk {hunk_no} · line {start_line}"),
                        )
                    });
                    p.text(
                        egui::pos2(hunk_rect.left() + 8.0, hunk_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("Hunk {hunk_no} · line {start_line}"),
                        FontId::monospace(9.5),
                        pal().hunk_text,
                    );
                }
                let (rect, response) = ui.allocate_exact_size(vec2(row_w, 23.0), Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        diff_row_accessible_label(row),
                    )
                });
                let p = ui.painter();
                match row {
                    DiffRow::Line { left, right } => {
                        let left_rect = egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2(rect.center().x, rect.bottom()),
                        );
                        let right_rect = egui::Rect::from_min_max(
                            egui::pos2(rect.center().x, rect.top()),
                            rect.max,
                        );
                        paint_split_side(p, left_rect, left.as_ref(), diff, true);
                        paint_split_side(p, right_rect, right.as_ref(), diff, false);
                        p.vline(
                            rect.center().x,
                            rect.y_range(),
                            Stroke::new(1.0, pal().line),
                        );
                    }
                    DiffRow::Note(text) => {
                        p.rect_filled(rect, CornerRadius::ZERO, pal().subtle);
                        p.text(
                            egui::pos2(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(10.5),
                            pal().muted,
                        );
                    }
                }
                if response.clicked() {
                    clicked = Some(index);
                }
            }
        });
    clicked
}

fn paint_split_side(
    painter: &egui::Painter,
    rect: egui::Rect,
    side: Option<&Side>,
    diff: &crate::app::DiffState,
    old_side: bool,
) {
    let Some(side) = side else {
        painter.rect_filled(rect, CornerRadius::ZERO, pal().empty_bg);
        return;
    };
    let fill = match side.kind {
        LineKind::Add => pal().green_soft,
        LineKind::Del => pal().red_soft,
        LineKind::Context | LineKind::NoNewline => pal().surface,
    };
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    let clipped = painter.with_clip_rect(rect);
    if let Some(no) = side.no {
        clipped.text(
            egui::pos2(rect.left() + 34.0, rect.center().y),
            Align2::RIGHT_CENTER,
            no.to_string(),
            FontId::monospace(9.5),
            pal().gutter_no,
        );
    }
    let (sign, sign_color) = match side.kind {
        LineKind::Add => ("+", pal().green),
        LineKind::Del => ("−", pal().red),
        _ => ("", pal().faint),
    };
    clipped.text(
        egui::pos2(rect.left() + 44.0, rect.center().y),
        Align2::CENTER_CENTER,
        sign,
        FontId::monospace(10.5),
        sign_color,
    );
    let text_color = match side.kind {
        LineKind::Add => pal().green_text,
        LineKind::Del => pal().red_text,
        _ => pal().diff_text,
    };
    paint_side_syntax(
        &clipped,
        rect,
        rect.left() + 54.0,
        side,
        old_side,
        diff,
        10.5,
        text_color,
    );
}

// ---- launcher --------------------------------------------------------------

fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut proportional = Vec::new();
    for (name, path) in [
        ("NotoSans", "/usr/share/fonts/noto/NotoSans-Regular.ttf"),
        (
            "NotoSansMedium",
            "/usr/share/fonts/noto/NotoSans-Medium.ttf",
        ),
        ("NotoSansBold", "/usr/share/fonts/noto/NotoSans-Bold.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            proportional.push(name.to_owned());
        }
    }
    let mut monospace = Vec::new();
    for (name, path) in [
        (
            "NotoSansMono",
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
        ),
        (
            "NotoSansMonoMedium",
            "/usr/share/fonts/noto/NotoSansMono-Medium.ttf",
        ),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(
                name.to_owned(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            monospace.push(name.to_owned());
        }
    }
    if !proportional.is_empty() {
        let family = fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default();
        proportional.append(family);
        *family = proportional;
    }
    if !monospace.is_empty() {
        let family = fonts
            .families
            .entry(egui::FontFamily::Monospace)
            .or_default();
        monospace.append(family);
        *family = monospace;
    }
    ctx.set_fonts(fonts);
}
fn theme_visuals(dark: bool) -> egui::Visuals {
    let p = if dark { DARK_THEME } else { LIGHT };
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let soft_shadow = Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_rgba_premultiplied(0, 0, 0, if dark { 90 } else { 35 }),
    };
    v.override_text_color = Some(p.body);
    v.panel_fill = p.surface;
    v.window_fill = p.surface;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(12);
    v.window_shadow = soft_shadow;
    v.popup_shadow = soft_shadow;
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = p.subtle;
    v.faint_bg_color = p.subtle;
    v.code_bg_color = p.subtle;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.accent_dark;
    v.error_fg_color = p.red;
    v.selection.bg_fill = p.selected_bg;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.striped = false;
    v.indent_has_left_vline = false;
    let widgets = &mut v.widgets;
    widgets.noninteractive.bg_fill = p.surface;
    widgets.noninteractive.weak_bg_fill = p.surface;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.body);
    widgets.inactive.bg_fill = p.surface;
    widgets.inactive.weak_bg_fill = p.subtle;
    widgets.inactive.bg_stroke = Stroke::new(1.0, p.line);
    widgets.inactive.fg_stroke = Stroke::new(1.0, p.body);
    widgets.hovered.bg_fill = p.hover;
    widgets.hovered.weak_bg_fill = p.hover;
    widgets.hovered.bg_stroke = Stroke::new(1.0, p.pill_stroke);
    widgets.hovered.fg_stroke = Stroke::new(1.0, p.ink);
    widgets.active.bg_fill = p.accent_soft;
    widgets.active.weak_bg_fill = p.accent_soft;
    widgets.active.bg_stroke = Stroke::new(1.0, p.accent);
    widgets.active.fg_stroke = Stroke::new(1.0, p.accent_dark);
    widgets.open.bg_fill = p.hover;
    widgets.open.weak_bg_fill = p.hover;
    widgets.open.bg_stroke = Stroke::new(1.0, p.pill_stroke);
    widgets.open.fg_stroke = Stroke::new(1.0, p.ink);
    v
}

fn setup_egui(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::ThemePreference::System);
    for (theme, dark) in [(egui::Theme::Light, false), (egui::Theme::Dark, true)] {
        ctx.set_style_of(theme, {
            let mut style = egui::Style::default();
            style.visuals = theme_visuals(dark);
            style.text_styles = [
                (egui::TextStyle::Small, FontId::proportional(11.0)),
                (egui::TextStyle::Body, FontId::proportional(13.0)),
                (egui::TextStyle::Button, FontId::proportional(12.5)),
                (egui::TextStyle::Heading, FontId::proportional(17.0)),
                (egui::TextStyle::Monospace, FontId::monospace(12.0)),
            ]
            .into();
            style.spacing.item_spacing = vec2(8.0, 6.0);
            style.spacing.button_padding = vec2(10.0, 6.0);
            style.spacing.interact_size = vec2(40.0, 28.0);
            style.spacing.scroll.bar_width = 10.0;
            style.spacing.scroll.floating = false;
            style
        });
    }
}

fn expand_user_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME").filter(|home| !home.is_empty())
    {
        return PathBuf::from(home).join(rest);
    }
    path
}

fn repo_status_label(path: &std::path::Path) -> Option<String> {
    Repo::discover(path)
        .ok()
        .and_then(|repo| repo.status().ok())
        .map(|snapshot| {
            if snapshot.entries.is_empty() {
                "clean".to_owned()
            } else {
                format!("{} changes", snapshot.entries.len())
            }
        })
}

struct RepoPicker {
    path_input: String,
    error: Option<String>,
    recent: Vec<PathBuf>,
}

impl RepoPicker {
    fn new(initial: PathBuf, error: String) -> Self {
        let initial = expand_user_path(initial);
        let text = if initial.as_path() == std::path::Path::new(".") {
            String::new()
        } else {
            initial.to_string_lossy().into_owned()
        };
        Self {
            path_input: text,
            error: Some(error),
            recent: crate::session::load_recent(None),
        }
    }

    fn ui(&mut self, ui: &mut Ui) -> Option<PathBuf> {
        let mut open = None;
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(pal().canvas)
                    .inner_margin(Margin::symmetric(24, 24)),
            )
            .show(ui, |ui| {
                ui.add_space(72.0);
                ui.vertical_centered(|ui| {
                    ui.allocate_ui_with_layout(
                        vec2(620.0, 420.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            Frame::new()
                                .fill(pal().surface)
                                .stroke(Stroke::new(1.0, pal().line))
                                .corner_radius(CornerRadius::same(12))
                                .inner_margin(Margin::same(24))
                                .shadow(Shadow {
                                    offset: [0, 8],
                                    blur: 28,
                                    spread: 0,
                                    color: Color32::from_rgba_premultiplied(0, 0, 0, 35),
                                })
                                .show(ui, |ui| {
                                    ui.set_width(572.0);
                                    ui.label(
                                        RichText::new("git-diff")
                                            .size(25.0)
                                            .strong()
                                            .color(pal().ink),
                                    );
                                    ui.label(
                                        RichText::new("Open a Git repository")
                                            .size(13.0)
                                            .color(pal().muted),
                                    );
                                    ui.add_space(16.0);
                                    ui.label(
                                        RichText::new("Repository path")
                                            .size(11.0)
                                            .strong()
                                            .color(pal().body),
                                    );
                                    ui.add_space(5.0);
                                    Frame::new()
                                        .fill(pal().subtle)
                                        .stroke(Stroke::new(1.0, pal().line))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            let response = ui.add(
                                                TextEdit::singleline(&mut self.path_input)
                                                    .hint_text("/path/to/repository")
                                                    .font(FontId::monospace(12.5))
                                                    .frame(Frame::NONE)
                                                    .desired_width(ui.available_width()),
                                            );
                                            response.request_focus();
                                        });
                                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                        let path = self.path_input.trim();
                                        if !path.is_empty() {
                                            open = Some(PathBuf::from(path));
                                        }
                                    }
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("Open repository")
                                                        .size(11.5)
                                                        .strong()
                                                        .color(on_accent()),
                                                )
                                                .fill(pal().accent)
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(6))
                                                .min_size(vec2(150.0, 30.0)),
                                            )
                                            .clicked()
                                        {
                                            let path = self.path_input.trim();
                                            if !path.is_empty() {
                                                open = Some(PathBuf::from(path));
                                            }
                                        }
                                        if let Some(home) = std::env::var_os("HOME")
                                            && ui.small_button("Home folder").clicked()
                                        {
                                            self.path_input =
                                                PathBuf::from(home).to_string_lossy().into_owned();
                                        }
                                    });
                                    if let Some(error) = &self.error {
                                        ui.add_space(10.0);
                                        ui.label(
                                            RichText::new(error).size(10.5).color(pal().accent_dark),
                                        );
                                    }
                                    ui.add_space(16.0);
                                    ui.separator();
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Recent repositories")
                                            .size(11.0)
                                            .strong()
                                            .color(pal().muted),
                                    );
                                    ui.add_space(6.0);
                                    if self.recent.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No recent repositories yet. Paste a path above, or use Open With in your file manager on a repository folder.",
                                            )
                                            .size(10.5)
                                            .color(pal().faint),
                                        );
                                    } else {
                                        ScrollArea::vertical()
                                            .id_salt("gui_repo_picker_recent")
                                            .auto_shrink([false, false])
                                            .max_height(150.0)
                                            .show(ui, |ui| {
                                                for repo in &self.recent {
                                                    let label = repo.to_string_lossy();
                                                    let text = match repo_status_label(repo) {
                                                        Some(status) => {
                                                            format!("{label}  ·  {status}")
                                                        }
                                                        None => label.into_owned(),
                                                    };
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(text)
                                                                    .monospace()
                                                                    .size(10.5)
                                                                    .color(pal().body),
                                                            )
                                                            .fill(pal().subtle)
                                                            .stroke(Stroke::new(1.0, pal().line))
                                                            .corner_radius(CornerRadius::same(5))
                                                            .min_size(vec2(556.0, 28.0)),
                                                        )
                                                        .clicked()
                                                    {
                                                        open = Some(repo.clone());
                                                    }
                                                }
                                            });
                                    }
                                });
                        },
                    );
                });
            });
        open
    }
}

enum RootApp {
    Main(Box<GuiApp>),
    Picker(RepoPicker),
}

impl RootApp {
    fn new(cc: &eframe::CreationContext<'_>, path: PathBuf) -> Self {
        setup_egui(&cc.egui_ctx);
        match GuiApp::from_path(path.clone()) {
            Ok(gui) => Self::Main(Box::new(gui)),
            Err(err) => Self::Picker(RepoPicker::new(path, err)),
        }
    }
}

impl eframe::App for RootApp {
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        set_palette_dark(ui.ctx().theme() == egui::Theme::Dark);
        match self {
            Self::Main(gui) => eframe::App::ui(gui.as_mut(), ui, frame),
            Self::Picker(picker) => {
                let chosen = picker.ui(ui);
                if let Some(path) = chosen {
                    match GuiApp::from_path(path.clone()) {
                        Ok(gui) => *self = Self::Main(Box::new(gui)),
                        Err(err) => {
                            if let Self::Picker(picker) = self {
                                picker.error = Some(err);
                                picker.path_input = path.to_string_lossy().into_owned();
                            }
                        }
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

pub fn run_gui(path: PathBuf) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("git-diff")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([800.0, 600.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "git-diff",
        options,
        Box::new(move |cc| Ok(Box::new(RootApp::new(cc, path.clone())) as Box<dyn eframe::App>)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn side(no: u32, kind: LineKind, text: &str) -> Side {
        Side {
            no: Some(no),
            text: Arc::from(text),
            kind,
            emphasis: Vec::new(),
            source: (0, 0),
        }
    }

    #[test]
    fn diff_row_labels_describe_line_content() {
        let added = DiffRow::Line {
            left: None,
            right: Some(side(4, LineKind::Add, "let x = 1;")),
        };
        assert_eq!(
            diff_row_accessible_label(&added),
            "added line 4: let x = 1;"
        );
        let removed = DiffRow::Line {
            left: Some(side(9, LineKind::Del, "old")),
            right: None,
        };
        assert_eq!(diff_row_accessible_label(&removed), "removed line 9: old");
        let note = DiffRow::Note("binary file".to_owned());
        assert_eq!(
            diff_row_accessible_label(&note),
            "Diff note: binary file"
        );
    }

    #[test]
    fn diff_row_labels_truncate_long_lines_and_describe_split_rows() {
        let long = "x".repeat(130);
        let split = DiffRow::Line {
            left: Some(side(1, LineKind::Del, &long)),
            right: Some(side(1, LineKind::Add, "short")),
        };
        let label = diff_row_accessible_label(&split);
        assert!(label.starts_with("old removed line 1: "), "{label}");
        assert!(label.contains('…'), "{label}");
        assert!(label.ends_with("; new added line 1: short"), "{label}");
        let context = DiffRow::Line {
            left: Some(side(2, LineKind::Context, "same")),
            right: Some(side(2, LineKind::Context, "same")),
        };
        assert_eq!(
            diff_row_accessible_label(&context),
            "context line 2: same"
        );
    }
}
