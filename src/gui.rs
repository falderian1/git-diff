//! Native desktop GUI shell for git-diff (optional `gui` feature).
//!
//! GitLab-style project/working-tree layout with an inline diff.

mod places;

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use eframe::egui;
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

// ---- palettes --------------------------------------------------------------

const GL_CANVAS: Color32 = Color32::from_rgb(245, 245, 247);
const GL_SURFACE: Color32 = Color32::from_rgb(255, 255, 255);
const GL_SUBTLE: Color32 = Color32::from_rgb(251, 250, 253);
const GL_INK: Color32 = Color32::from_rgb(40, 39, 45);
const GL_BODY: Color32 = Color32::from_rgb(51, 50, 56);
const GL_MUTED: Color32 = Color32::from_rgb(115, 114, 120);
const GL_FAINT: Color32 = Color32::from_rgb(164, 163, 168);
const GL_LINE: Color32 = Color32::from_rgb(220, 220, 222);
const GL_LINE_SOFT: Color32 = Color32::from_rgb(236, 236, 239);
const GL_ORANGE: Color32 = Color32::from_rgb(252, 109, 38);
const GL_ORANGE_DARK: Color32 = Color32::from_rgb(226, 67, 41);
const GL_ORANGE_SOFT: Color32 = Color32::from_rgb(253, 240, 232);
const GL_PURPLE: Color32 = Color32::from_rgb(110, 73, 203);
const GL_BLUE: Color32 = Color32::from_rgb(31, 117, 203);
const GL_BLUE_SOFT: Color32 = Color32::from_rgb(234, 243, 251);
const GL_GREEN: Color32 = Color32::from_rgb(16, 133, 72);
const GL_GREEN_SOFT: Color32 = Color32::from_rgb(236, 247, 239);
const GL_GREEN_TEXT: Color32 = Color32::from_rgb(18, 93, 67);
const GL_RED: Color32 = Color32::from_rgb(221, 43, 14);
const GL_RED_SOFT: Color32 = Color32::from_rgb(252, 241, 239);
const GL_RED_TEXT: Color32 = Color32::from_rgb(139, 43, 54);
const GL_SELECTED_BG: Color32 = Color32::from_rgb(216, 234, 252);
const GL_SELECTED_TEXT: Color32 = Color32::from_rgb(18, 61, 104);
const GL_PILL_STROKE: Color32 = Color32::from_rgb(185, 215, 244);
const GL_WARN_STROKE: Color32 = Color32::from_rgb(242, 213, 192);
const GL_MODAL_STROKE: Color32 = Color32::from_rgb(208, 208, 212);
const GL_LINE_NO: Color32 = Color32::from_rgb(102, 102, 102);
const GL_FAINT_TEXT: Color32 = Color32::from_rgb(154, 154, 160);
const GL_HUNK_TEXT: Color32 = Color32::from_rgb(86, 114, 141);
const GL_EMPTY_BG: Color32 = Color32::from_rgb(252, 252, 252);
const GL_GUTTER_NO: Color32 = Color32::from_rgb(110, 118, 129);
const GL_DIFF_TEXT: Color32 = Color32::from_rgb(36, 41, 46);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitIntent {
    Commit,
    Amend,
    Push,
}

// ---- data views ------------------------------------------------------------

struct FileView {
    row_index: usize,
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
    OpenCommit(CommitIntent),
    OpenSettings,
    CloseSettings,
    ChangeSetting(Setting, bool),
    DiffLayout(DiffLayout),
    DiffRow(usize),
    DiffStageHunk,
    DiffDiscardVisual,
    DiffToggleVisual,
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
        };
        let mut app = App::new(repo, &cli).map_err(|err| err.to_string())?;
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

    fn open_commit_modal(&mut self, intent: CommitIntent) {
        self.app.push_after_commit = matches!(intent, CommitIntent::Push);
        self.app
            .open_composer(matches!(intent, CommitIntent::Amend));
        self.composer_focus_pending = matches!(self.app.overlay, Some(Overlay::Composer(_)));
        if self.app.push_after_commit && !matches!(self.app.overlay, Some(Overlay::Composer(_))) {
            self.app.push_after_commit = false;
        }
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
                self.app.enter_place(place);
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
                    self.app.notice = Some(format!("refresh failed: {err}"));
                }
                self.app.enter_place(place);
                let _ = self.app.tick();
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
        }
        ctx.request_repaint();
    }

    fn show_gitlab(&mut self, ui: &mut Ui, actions: &mut Vec<UiAction>) {
        egui::Panel::top("gitlab_top")
            .exact_size(84.0)
            .frame(
                Frame::new()
                    .fill(GL_SURFACE)
                    .stroke(Stroke::new(1.0, GL_LINE)),
            )
            .show(ui, |ui| draw_gitlab_top(ui, &self.app, actions));

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(GL_CANVAS)
                    .inner_margin(Margin::symmetric(24, 16)),
            )
            .show(ui, |ui| match self.app.place {
                Place::Changes => draw_gitlab_content(ui, &self.app, actions),
                _ => places::draw_place_workspace(ui, &self.app, actions),
            });
    }

    fn show_settings(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let accent = GL_ORANGE;
        egui::Modal::new(egui::Id::new("git-diff-settings"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(740.0 - 44.0, 680.0 - 44.0));
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Settings").size(22.0).strong().color(GL_INK));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Done")
                                        .size(11.5)
                                        .color(Color32::WHITE)
                                        .strong(),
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
                    ui.label(RichText::new("Appearance").size(11.0).color(GL_MUTED));
                    ui.label(
                        RichText::new(Setting::Mode.value(&self.app.config))
                            .size(11.0)
                            .strong()
                            .color(GL_BODY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new("Esc closes · Ctrl+, opens settings")
                                .size(10.0)
                                .color(GL_FAINT),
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
                            .color(GL_BODY),
                    );
                    ui.label(
                        RichText::new("changes apply and save immediately")
                            .size(10.5)
                            .color(GL_MUTED),
                    );
                });
                ui.add_space(8.0);
                let list_h = ui.available_height().max(120.0);
                ScrollArea::vertical()
                    .id_salt("gui_settings_scroll")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        for setting in [Setting::DiffLayout, Setting::Syntax, Setting::Watch] {
                            let value = setting.value(&self.app.config);
                            Frame::new()
                                .fill(GL_SUBTLE)
                                .stroke(Stroke::new(1.0, GL_LINE))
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
                                                    .color(GL_INK),
                                            );
                                            ui.label(
                                                RichText::new(setting.hint())
                                                    .size(9.5)
                                                    .color(GL_MUTED),
                                            );
                                        });
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui.small_button("›").clicked() {
                                                    actions.push(UiAction::ChangeSetting(
                                                        setting, true,
                                                    ));
                                                }
                                                ui.label(
                                                    RichText::new(value)
                                                        .monospace()
                                                        .size(10.5)
                                                        .color(GL_BODY),
                                                );
                                                if ui.small_button("‹").clicked() {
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
        let accent = GL_ORANGE;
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
                            .color(GL_INK),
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
                        .color(GL_MUTED),
                );
                ui.add_space(10.0);
                Frame::new()
                    .fill(GL_SUBTLE)
                    .stroke(Stroke::new(1.0, GL_LINE))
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
                                    GL_ORANGE_SOFT
                                } else {
                                    GL_SURFACE
                                })
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(command.label)
                                                .size(12.0)
                                                .strong()
                                                .color(if is_selected { accent } else { GL_BODY }),
                                        );
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(command.shown)
                                                        .monospace()
                                                        .size(10.0)
                                                        .color(GL_MUTED),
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
                    RichText::new("↑↓ select · Enter runs · Esc closes")
                        .size(10.0)
                        .color(GL_FAINT),
                );
            });
        if let Some(index) = chosen {
            actions.push(UiAction::PaletteRun(index));
        }
    }

    fn show_help(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let text = crate::ui::help::plain_text(&self.app);
        egui::Modal::new(egui::Id::new("git-diff-help"))
            .frame(modal_window_frame())
            .show(ctx, |ui| {
                ui.set_min_size(vec2(780.0 - 44.0, 650.0 - 44.0));
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Key reference")
                            .size(21.0)
                            .strong()
                            .color(GL_INK),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            actions.push(UiAction::HelpClose);
                        }
                    });
                });
                ui.add_space(8.0);
                Frame::new()
                    .fill(GL_SUBTLE)
                    .stroke(Stroke::new(1.0, GL_LINE))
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
                            ui.label(RichText::new(line).monospace().size(11.0).color(GL_BODY));
                        }
                    });
            });
    }

    fn show_filter_modal(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let Some((target, draft)) = self.filter_modal.as_mut() else {
            return;
        };
        let accent = GL_ORANGE;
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
                ui.label(RichText::new(title).size(20.0).strong().color(GL_INK));
                ui.label(RichText::new(hint).size(11.0).color(GL_MUTED));
                ui.add_space(12.0);
                Frame::new()
                    .fill(GL_SUBTLE)
                    .stroke(Stroke::new(1.0, GL_LINE))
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
                                    .color(Color32::WHITE)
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
                            egui::Button::new(RichText::new("Clear").size(11.5).color(GL_BODY))
                                .fill(GL_SURFACE)
                                .stroke(Stroke::new(1.0, GL_LINE))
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
        let accent = GL_ORANGE;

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
                                .color(GL_INK),
                        );
                        ui.label(RichText::new(prompt.hint.trim()).size(11.0).color(GL_MUTED));
                        ui.add_space(12.0);
                        Frame::new()
                            .fill(GL_SUBTLE)
                            .stroke(Stroke::new(1.0, GL_LINE))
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
                                            .color(Color32::WHITE)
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
                                    RichText::new("Confirm").size(20.0).strong().color(GL_INK),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(pending.describe()).size(12.5).color(GL_BODY),
                                );
                                ui.label(RichText::new(hint.as_str()).size(11.0).color(GL_MUTED));
                                ui.add_space(16.0);
                                ui.horizontal(|ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Yes")
                                                    .size(11.5)
                                                    .color(Color32::WHITE)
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
                                        .color(GL_INK),
                                );
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(pending.describe()).size(12.5).color(GL_BODY),
                                );
                                ui.label(
                                    RichText::new(format!("Type {expected} to continue."))
                                        .size(11.0)
                                        .color(GL_MUTED),
                                );
                                ui.add_space(10.0);
                                Frame::new()
                                    .fill(GL_SUBTLE)
                                    .stroke(Stroke::new(1.0, GL_LINE))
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
                                                    .color(Color32::WHITE)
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
                                .color(GL_INK),
                        );
                        ui.label(
                            RichText::new("Choose what the new stash captures.")
                                .size(11.0)
                                .color(GL_MUTED),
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
                                            .color(Color32::WHITE)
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
                            .color(GL_INK),
                    );
                    ui.label(
                        RichText::new(format!("Reset to {}", crate::history::short(&oid)))
                            .monospace()
                            .size(11.0)
                            .color(GL_MUTED),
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
                    ui.label(RichText::new("Commit").size(20.0).strong().color(GL_INK));
                    ui.add_space(10.0);
                    for (index, label) in App::COMMIT_MENU_ITEMS.iter().enumerate() {
                        let selected = index == current;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(*label).size(12.0).color(if selected {
                                        Color32::WHITE
                                    } else {
                                        GL_BODY
                                    }),
                                )
                                .fill(if selected { accent } else { GL_SUBTLE })
                                .stroke(Stroke::new(1.0, GL_LINE))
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
                            .color(GL_INK),
                    );
                    ui.label(
                        RichText::new("Select a file, then show it again so git stops hiding it.")
                            .size(11.0)
                            .color(GL_MUTED),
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
                                        .color(GL_MUTED),
                                );
                            }
                            for (index, (path, skip)) in entries.iter().enumerate() {
                                let active = index == selected;
                                let response = Frame::new()
                                    .fill(if active { GL_ORANGE_SOFT } else { GL_SURFACE })
                                    .stroke(Stroke::new(1.0, GL_LINE))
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
                                                    .color(GL_BODY),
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
                                                        .color(GL_MUTED),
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
                                        .color(Color32::WHITE)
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
                                .color(GL_INK),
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
                                    ui.label(RichText::new(line.author).size(10.0).color(GL_MUTED));
                                    ui.label(
                                        RichText::new(line.line.to_string())
                                            .monospace()
                                            .size(10.0)
                                            .color(GL_FAINT),
                                    );
                                    ui.label(
                                        RichText::new(line.text)
                                            .monospace()
                                            .size(11.0)
                                            .color(GL_BODY),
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
                        ui.label(RichText::new("Job log").size(20.0).strong().color(GL_INK));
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
                                        .color(GL_MUTED),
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
                                    ui.label(RichText::new(&job.label).size(11.5).color(GL_BODY));
                                    if !job.detail.is_empty() {
                                        ui.label(
                                            RichText::new(&job.detail).size(10.5).color(GL_MUTED),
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
            let repos: Vec<String> = self
                .app
                .recent_repos
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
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
                            .color(GL_INK),
                    );
                    ui.add_space(10.0);
                    ScrollArea::vertical()
                        .id_salt("gui_repos_scroll")
                        .auto_shrink([false, false])
                        .max_height(280.0)
                        .show(ui, |ui| {
                            for (index, repo) in repos.iter().enumerate() {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new(repo)
                                                .monospace()
                                                .size(11.0)
                                                .color(GL_BODY),
                                        )
                                        .fill(GL_SUBTLE)
                                        .stroke(Stroke::new(1.0, GL_LINE))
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
                            .color(GL_INK),
                        );
                        ui.add_space(10.0);
                        Frame::new()
                            .fill(GL_SUBTLE)
                            .stroke(Stroke::new(1.0, GL_LINE))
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
                                            .color(Color32::WHITE)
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

    fn show_notice(&self, ctx: &egui::Context) {
        let Some(notice) = &self.app.notice else {
            return;
        };
        egui::Area::new(egui::Id::new("git-diff-notice"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-18.0, -42.0))
            .interactable(false)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(GL_INK)
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(12, 8))
                    .shadow(Shadow {
                        offset: [0, 4],
                        blur: 14,
                        spread: 0,
                        color: Color32::from_rgba_premultiplied(0, 0, 0, 35),
                    })
                    .show(ui, |ui| {
                        ui.label(RichText::new(notice).size(11.0).color(Color32::WHITE));
                    });
            });
    }
}

impl eframe::App for GuiApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.app.tick() {
            ctx.request_repaint();
        }

        let modal_open = self.settings_open
            || self.palette_open
            || self.help_open
            || self.filter_modal.is_some()
            || self.app.overlay.is_some();

        // Escape closes only the topmost layer: an app overlay first, then
        // the GUI modals one at a time.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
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
        }

        let mut actions = Vec::new();
        self.show_gitlab(ui, &mut actions);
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
        for action in actions {
            self.apply_action(action, &ctx);
        }
        self.show_notice(&ctx);

        // Keep pending preview/refresh/background reads alive without
        // burning a core.
        if self.app.has_pending_work() {
            ctx.request_repaint_after(Duration::from_millis(100));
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

fn modal_window_frame() -> Frame {
    Frame::new()
        .fill(GL_SURFACE)
        .stroke(Stroke::new(1.0, GL_MODAL_STROKE))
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
        .corner_radius(CornerRadius::same(9))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(9.5).color(color));
        });
}

// ---- GitLab-style ----------------------------------------------------------

fn draw_gitlab_top(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    ui.add_space(6.0);
    ui.horizontal_centered(|ui| {
        ui.add_space(16.0);
        let (mark, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(mark, CornerRadius::same(7), GL_ORANGE);
        p.rect_filled(
            egui::Rect::from_min_max(egui::pos2(mark.center().x, mark.top()), mark.max),
            CornerRadius {
                nw: 0,
                ne: 7,
                sw: 0,
                se: 7,
            },
            GL_ORANGE_DARK,
        );
        p.text(
            mark.center(),
            Align2::CENTER_CENTER,
            "gd",
            FontId::monospace(10.5),
            Color32::WHITE,
        );
        ui.add_space(8.0);
        ui.label(RichText::new("git-diff").size(14.5).strong().color(GL_INK));
        ui.add_space(16.0);
        ui.label(RichText::new("Repository").size(12.0).color(GL_MUTED));
        ui.label(RichText::new("/").size(12.0).color(GL_FAINT));
        ui.label(
            RichText::new(&app.repo_name)
                .size(12.0)
                .strong()
                .color(GL_INK),
        );
        paint_pill(
            ui,
            &format!(
                "⎇ {}  ↑{} ↓{}",
                app.snapshot.head, app.snapshot.ahead, app.snapshot.behind
            ),
            GL_SUBTLE,
            GL_LINE,
            GL_MUTED,
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(16.0);
            if ui
                .add(
                    egui::Button::new(RichText::new("⚙").size(16.0).color(GL_MUTED))
                        .frame(false)
                        .min_size(vec2(26.0, 26.0)),
                )
                .on_hover_text("Settings")
                .clicked()
            {
                actions.push(UiAction::OpenSettings);
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("?").size(15.0).color(GL_MUTED))
                        .frame(false)
                        .min_size(vec2(26.0, 26.0)),
                )
                .on_hover_text("Key reference")
                .clicked()
            {
                actions.push(UiAction::HelpOpen);
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("≡").size(15.0).color(GL_MUTED))
                        .frame(false)
                        .min_size(vec2(26.0, 26.0)),
                )
                .on_hover_text("Job log")
                .clicked()
            {
                actions.push(UiAction::Key(KeyCode::F(3), KeyModifiers::NONE));
            }
            let search = Frame::new()
                .fill(GL_SUBTLE)
                .stroke(Stroke::new(1.0, GL_LINE))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Search or go to…").size(11.5).color(GL_FAINT));
                        ui.add_space(26.0);
                        ui.label(RichText::new("⌘P").size(9.5).color(GL_FAINT));
                    });
                })
                .response
                .interact(Sense::click());
            if search.clicked() {
                actions.push(UiAction::PaletteOpen);
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "{} staged · {} changes",
                    app.counts.staged, app.counts.changes
                ))
                .size(10.5)
                .color(GL_MUTED),
            );
        });
    });
    ui.add_space(4.0);
    ui.horizontal_centered(|ui| {
        ui.add_space(12.0);
        draw_gitlab_places(ui, app, actions);
    });
}

fn draw_gitlab_places(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let tabs = [
        ("±", "Changes", Place::Changes, app.snapshot.entries.len()),
        ("↺", "History", Place::History, app.history.commits.len()),
        ("⑂", "Branches", Place::Branches, {
            app.branches.refs.branches.len()
                + app.branches.refs.remotes.len()
                + app.branches.refs.tags.len()
        }),
        ("▤", "Stash", Place::Stash, app.stash.entries.len()),
        ("⇄", "Merge", Place::Merge, app.counts.conflicts),
        ("◉", "Graph", Place::Graph, 0),
    ];
    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
    for (icon, label, place, badge) in tabs {
        let active = app.place == place;
        let text = if badge > 0 {
            format!("{icon} {label} {badge}")
        } else {
            format!("{icon} {label}")
        };
        let response = Frame::new()
            .fill(if active {
                GL_ORANGE_SOFT
            } else {
                Color32::TRANSPARENT
            })
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.label(RichText::new(text).size(11.5).strong().color(if active {
                    GL_ORANGE_DARK
                } else {
                    GL_BODY
                }));
            })
            .response
            .interact(Sense::click());
        if response.clicked() {
            actions.push(UiAction::Place(place));
        }
    }
}

fn draw_gitlab_content(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    if let Some(notice) = &app.notice {
        Frame::new()
            .fill(GL_ORANGE_SOFT)
            .stroke(Stroke::new(1.0, GL_WARN_STROKE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(notice).size(11.0).color(GL_ORANGE_DARK));
            });
        ui.add_space(10.0);
    }

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Working tree")
                    .size(23.0)
                    .strong()
                    .color(GL_INK),
            );
            ui.label(
                RichText::new("Review and stage your changes before committing.")
                    .size(11.5)
                    .color(GL_MUTED),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if ui
                .add(
                    egui::Button::new(RichText::new("Refresh").size(11.5).color(GL_BODY))
                        .fill(GL_SURFACE)
                        .stroke(Stroke::new(1.0, GL_LINE))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(70.0, 28.0)),
                )
                .clicked()
            {
                actions.push(UiAction::Refresh);
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("Hidden").size(11.5).color(GL_BODY))
                        .fill(GL_SURFACE)
                        .stroke(Stroke::new(1.0, GL_LINE))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(70.0, 28.0)),
                )
                .clicked()
            {
                actions.push(UiAction::Key(KeyCode::F(4), KeyModifiers::NONE));
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("Filter").size(11.5).color(GL_BODY))
                        .fill(GL_SURFACE)
                        .stroke(Stroke::new(1.0, GL_LINE))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(68.0, 28.0)),
                )
                .clicked()
            {
                actions.push(UiAction::FilterOpen(FilterTarget::Worktree));
            }
            if ui
                .add(
                    egui::Button::new(RichText::new("Stage all").size(11.5).color(GL_BODY))
                        .fill(GL_SURFACE)
                        .stroke(Stroke::new(1.0, GL_LINE))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(vec2(82.0, 28.0)),
                )
                .clicked()
            {
                actions.push(UiAction::StageAll);
            }
        });
    });
    ui.add_space(14.0);

    let body_h = ui.available_height().max(200.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(252.0, body_h), Layout::top_down(Align::Min), |ui| {
            draw_gitlab_files(ui, app, body_h, actions);
        });
        ui.add_space(16.0);
        let diff_w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(diff_w, body_h), Layout::top_down(Align::Min), |ui| {
            draw_gitlab_commit(ui, app, actions);
            ui.add_space(14.0);
            draw_gitlab_diff(ui, app, actions);
        });
    });
}

fn draw_gitlab_files(ui: &mut Ui, app: &App, height: f32, actions: &mut Vec<UiAction>) {
    let sections = build_sections(app);
    Frame::new()
        .fill(GL_SURFACE)
        .stroke(Stroke::new(1.0, GL_LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_width(252.0);
            ui.set_min_height(height);
            ui.allocate_ui_with_layout(
                vec2(252.0, 44.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("Changed files")
                            .size(12.5)
                            .strong()
                            .color(GL_INK),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!(
                                "{} shown",
                                app.rows
                                    .iter()
                                    .filter(|row| matches!(row, Row::Entry { .. }))
                                    .count()
                            ))
                            .size(10.0)
                            .color(GL_MUTED),
                        );
                    });
                },
            );
            let filter_text = if app.filter.is_empty() {
                "Filter files…".to_owned()
            } else {
                format!("/ {}", app.filter)
            };
            let filter_response = Frame::new()
                .fill(GL_SUBTLE)
                .stroke(Stroke::new(1.0, GL_LINE))
                .corner_radius(CornerRadius::same(5))
                .inner_margin(Margin::symmetric(9, 5))
                .show(ui, |ui| {
                    ui.set_width(226.0);
                    ui.label(RichText::new(filter_text).size(10.5).color(
                        if app.filter.is_empty() {
                            GL_FAINT
                        } else {
                            GL_BLUE
                        },
                    ));
                })
                .response
                .interact(Sense::click());
            if filter_response.clicked() {
                actions.push(UiAction::FilterOpen(FilterTarget::Worktree));
            }
            ui.add_space(7.0);
            let footer_h = 34.0;
            let actions_h = 54.0;
            let list_h = (ui.available_height() - footer_h - actions_h - 6.0).max(40.0);
            ScrollArea::vertical()
                .id_salt("gitlab_files_scroll")
                .auto_shrink([false, false])
                .max_height(list_h)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for section in &sections {
                        draw_gitlab_section_header(ui, section, actions);
                        for file in &section.files {
                            draw_gitlab_file_row(ui, file, actions);
                        }
                    }
                });
            let selected_path = app.selected_entry().map(|entry| entry.path.clone());
            ui.horizontal_wrapped(|ui| {
                ui.add_space(10.0);
                if ui.small_button("Mark").clicked() {
                    actions.push(UiAction::ToggleMark);
                }
                if ui.small_button("Rename").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('R'), KeyModifiers::NONE));
                }
                if ui.small_button("Delete").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('D'), KeyModifiers::NONE));
                }
                if ui.small_button("Ignore").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('i'), KeyModifiers::NONE));
                }
                if ui.small_button("Blame").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('B'), KeyModifiers::NONE));
                }
                if let Some(path) = selected_path
                    && ui.small_button("Copy path").clicked()
                {
                    actions.push(UiAction::Copy(path));
                }
                if ui.small_button("Undo discard").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('u'), KeyModifiers::NONE));
                }
            });
            let (files, added, removed) = staged_totals(app);
            ui.allocate_ui_with_layout(
                vec2(252.0, footer_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new(format!("{files} staged · +{added} −{removed} included"))
                            .size(10.0)
                            .color(GL_MUTED),
                    );
                },
            );
        });
}

fn draw_gitlab_section_header(ui: &mut Ui, section: &SectionView, actions: &mut Vec<UiAction>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
    let p = ui.painter();
    let title = match section.group {
        Group::Staged => "Staged",
        Group::Changes => "Changes",
        Group::Conflicts => "Conflicts",
        Group::Untracked => "Untracked",
    };
    let action = if section.group == Group::Staged {
        "unstage all"
    } else {
        "stage all"
    };
    p.text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("{title} · {}", section.count),
        FontId::proportional(10.0),
        GL_MUTED,
    );
    let can_discard = section.group != Group::Staged;
    let action_x = rect.right() - 12.0;
    if can_discard {
        p.text(
            egui::pos2(rect.right() - 88.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "discard",
            FontId::proportional(10.0),
            GL_RED,
        );
    }
    p.text(
        egui::pos2(action_x, rect.center().y),
        Align2::RIGHT_CENTER,
        action,
        FontId::proportional(10.0),
        GL_BLUE,
    );
    if response.clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        if pos.x >= rect.right() - 78.0 {
            actions.push(UiAction::StageSection(section.header_row));
        } else if can_discard && pos.x >= rect.right() - 145.0 {
            actions.push(UiAction::DiscardSection(section.header_row));
        }
    }
}

fn draw_gitlab_file_row(ui: &mut Ui, file: &FileView, actions: &mut Vec<UiAction>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 40.0), Sense::click());
    let p = ui.painter();
    if file.selected {
        p.rect_filled(
            rect.shrink2(vec2(6.0, 1.0)),
            CornerRadius::same(5),
            GL_BLUE_SOFT,
        );
    } else if response.hovered() {
        p.rect_filled(
            rect.shrink2(vec2(6.0, 1.0)),
            CornerRadius::same(5),
            GL_SUBTLE,
        );
    }

    let badge = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 21.0, rect.center().y),
        vec2(18.0, 18.0),
    );
    p.rect_filled(
        badge,
        CornerRadius::same(4),
        if file.selected {
            GL_SELECTED_BG
        } else {
            GL_SUBTLE
        },
    );
    p.rect_stroke(
        badge,
        CornerRadius::same(4),
        Stroke::new(1.0, GL_LINE),
        StrokeKind::Inside,
    );
    p.text(
        badge.center(),
        Align2::CENTER_CENTER,
        file.indicator.to_string(),
        FontId::monospace(9.5),
        if file.group == Group::Untracked {
            GL_GREEN
        } else {
            GL_MUTED
        },
    );

    let text_clip = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 36.0, rect.top()),
        egui::pos2(rect.right() - 112.0, rect.bottom()),
    );
    let clipped = p.with_clip_rect(text_clip);
    clipped.text(
        egui::pos2(rect.left() + 36.0, rect.center().y - 7.0),
        Align2::LEFT_CENTER,
        &file.file_name,
        FontId::monospace(11.0),
        if file.selected {
            GL_SELECTED_TEXT
        } else {
            GL_BODY
        },
    );
    clipped.text(
        egui::pos2(rect.left() + 36.0, rect.center().y + 8.0),
        Align2::LEFT_CENTER,
        &file.parent,
        FontId::proportional(9.0),
        GL_FAINT,
    );

    paint_stats_right(
        p,
        rect.right() - 58.0,
        rect.center().y,
        file.added,
        file.removed,
        file.binary,
        (GL_GREEN, GL_RED),
        10.0,
        4.0,
    );
    let action = if file.group == Group::Staged {
        "−"
    } else {
        "+"
    };
    p.text(
        egui::pos2(rect.right() - 38.0, rect.center().y),
        Align2::CENTER_CENTER,
        action,
        FontId::monospace(12.0),
        if file.selected || response.hovered() {
            GL_BLUE
        } else {
            GL_FAINT
        },
    );
    p.text(
        egui::pos2(rect.right() - 16.0, rect.center().y),
        Align2::CENTER_CENTER,
        "×",
        FontId::proportional(12.0),
        if response.hovered() { GL_RED } else { GL_FAINT },
    );

    if response.clicked()
        && let Some(pos) = response.interact_pointer_pos()
    {
        if pos.x >= rect.right() - 26.0 {
            actions.push(UiAction::DiscardRow(file.row_index));
        } else if pos.x >= rect.right() - 52.0 {
            actions.push(UiAction::StageRow(file.row_index));
        } else {
            actions.push(UiAction::SelectRow(file.row_index));
        }
    }
}

fn draw_gitlab_commit(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let (files, added, removed) = staged_totals(app);
    let can_commit = files > 0;
    let has_head = app.repo.head_exists().unwrap_or(false);
    Frame::new()
        .fill(GL_SURFACE)
        .stroke(Stroke::new(1.0, GL_LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(15, 12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Commit staged changes")
                            .size(12.5)
                            .strong()
                            .color(GL_INK),
                    );
                    ui.label(
                        RichText::new(if files == 0 {
                            "Stage a change first, then open the commit dialog.".to_owned()
                        } else {
                            format!("{files} files staged · +{added} −{removed}")
                        })
                        .size(10.5)
                        .color(GL_MUTED),
                    );
                    ui.label(
                        RichText::new("Title and optional description open in a dialog.")
                            .size(9.5)
                            .color(GL_FAINT),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    if ui
                        .add_enabled(
                            can_commit,
                            egui::Button::new(
                                RichText::new("Commit…")
                                    .size(11.5)
                                    .strong()
                                    .color(Color32::WHITE),
                            )
                            .fill(GL_ORANGE)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(6))
                            .min_size(vec2(86.0, 30.0)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::OpenCommit(CommitIntent::Commit));
                    }
                    if ui
                        .add_enabled(
                            can_commit,
                            egui::Button::new("Push…")
                                .fill(GL_SURFACE)
                                .stroke(Stroke::new(1.0, GL_LINE))
                                .corner_radius(CornerRadius::same(5)),
                        )
                        .on_hover_text("Commit and push")
                        .clicked()
                    {
                        actions.push(UiAction::OpenCommit(CommitIntent::Push));
                    }
                    if ui
                        .add_enabled(
                            has_head,
                            egui::Button::new("Amend…")
                                .fill(GL_SURFACE)
                                .stroke(Stroke::new(1.0, GL_LINE))
                                .corner_radius(CornerRadius::same(5)),
                        )
                        .clicked()
                    {
                        actions.push(UiAction::OpenCommit(CommitIntent::Amend));
                    }
                    if ui
                        .add_enabled(
                            has_head,
                            egui::Button::new("Undo")
                                .fill(GL_SURFACE)
                                .stroke(Stroke::new(1.0, GL_LINE))
                                .corner_radius(CornerRadius::same(5)),
                        )
                        .on_hover_text("Undo last commit")
                        .clicked()
                    {
                        actions.push(UiAction::Key(KeyCode::Char('z'), KeyModifiers::CONTROL));
                    }
                });
            });
        });
}

fn draw_gitlab_diff(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let height = ui.available_height().max(160.0);
    Frame::new()
        .fill(GL_SURFACE)
        .stroke(Stroke::new(1.0, GL_LINE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            let width = ui.available_width().max(200.0);
            ui.set_width(width);
            ui.set_min_height(height);
            let Some(diff) = app.diff.as_ref() else {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Select a file to inspect its patch.")
                            .size(12.0)
                            .color(GL_MUTED),
                    );
                });
                return;
            };
            let p = ui.painter().clone();
            let path = &diff.path;
            let (name, _) = display_parts(path);
            ui.allocate_ui_with_layout(
                vec2(width, 42.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(12.0);
                    let badge = egui::Rect::from_center_size(
                        egui::pos2(ui.cursor().left() + 10.0, ui.cursor().top() + 21.0),
                        vec2(18.0, 18.0),
                    );
                    p.rect_filled(badge, CornerRadius::same(4), GL_SUBTLE);
                    p.rect_stroke(
                        badge,
                        CornerRadius::same(4),
                        Stroke::new(1.0, GL_LINE),
                        StrokeKind::Inside,
                    );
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
                    p.text(
                        badge.center(),
                        Align2::CENTER_CENTER,
                        status.to_string(),
                        FontId::monospace(9.5),
                        GL_MUTED,
                    );
                    ui.add_space(24.0);
                    ui.label(
                        RichText::new(name)
                            .monospace()
                            .size(11.5)
                            .strong()
                            .color(GL_INK),
                    );
                    paint_pill(
                        ui,
                        if diff.staged { "Staged" } else { "Changes" },
                        GL_BLUE_SOFT,
                        GL_PILL_STROKE,
                        GL_BLUE,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(10.0);
                        paint_pill(
                            ui,
                            diff.model.layout.label(),
                            GL_BLUE_SOFT,
                            GL_PILL_STROKE,
                            GL_BLUE,
                        );
                        ui.label(
                            RichText::new(format!("+{} −{}", diff.added, diff.deleted))
                                .monospace()
                                .size(10.0)
                                .color(GL_MUTED),
                        );
                    });
                },
            );
            ui.allocate_ui_with_layout(
                vec2(width, 28.0),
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
                        RichText::new(format!("Hunk {current} of {hunks}"))
                            .monospace()
                            .size(10.0)
                            .color(GL_BLUE),
                    );
                    ui.label(
                        RichText::new(format!("· line {}", diff.cursor_line().unwrap_or(1)))
                            .monospace()
                            .size(10.0)
                            .color(GL_MUTED),
                    );
                    if let Some(query) = &diff.query
                        && !query.is_empty()
                    {
                        paint_pill(
                            ui,
                            &format!("find: {query}"),
                            GL_ORANGE_SOFT,
                            GL_WARN_STROKE,
                            GL_ORANGE_DARK,
                        );
                    }
                    if diff.context_folded || diff.wrap_lines || diff.visual.is_some() {
                        let mut tags = Vec::new();
                        if diff.context_folded {
                            tags.push("folded");
                        }
                        if diff.wrap_lines {
                            tags.push("wrap");
                        }
                        if diff.visual.is_some() {
                            tags.push("visual");
                        }
                        ui.label(RichText::new(tags.join(" · ")).size(9.5).color(GL_FAINT));
                    }
                },
            );
            ui.allocate_ui_with_layout(
                vec2(width, 34.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(8.0);
                    ui.spacing_mut().button_padding = vec2(6.0, 3.0);
                    let layout_target = if diff.model.layout == DiffLayout::Inline {
                        DiffLayout::Split
                    } else {
                        DiffLayout::Inline
                    };
                    if ui
                        .small_button(format!("Layout: {}", layout_target.label()))
                        .clicked()
                    {
                        actions.push(UiAction::DiffLayout(layout_target));
                    }
                    if ui.small_button("Fold").clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('f'), KeyModifiers::NONE));
                    }
                    if ui.small_button("Wrap").clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('T'), KeyModifiers::NONE));
                    }
                    if ui.small_button("‹ Hunk").clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE));
                    }
                    if ui.small_button("Hunk ›").clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE));
                    }
                    if ui.small_button("Visual").clicked() {
                        actions.push(UiAction::DiffToggleVisual);
                    }
                    if ui.small_button("Stage").clicked() {
                        actions.push(UiAction::DiffStageHunk);
                    }
                    if ui.small_button("Discard").clicked() {
                        actions.push(UiAction::DiffDiscardVisual);
                    }
                    if ui.small_button("Find").clicked() {
                        actions.push(UiAction::FilterOpen(FilterTarget::DiffSearch));
                    }
                    if ui.small_button("Reload").clicked() {
                        actions.push(UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE));
                    }
                    if ui.small_button("Editor").clicked() {
                        actions.push(UiAction::OpenEditor);
                    }
                    if ui.small_button("Copy path").clicked() {
                        actions.push(UiAction::Copy(diff.path.clone()));
                    }
                },
            );
            let patch_h = (height - 108.0).max(50.0);
            let clicked = if diff.model.layout == DiffLayout::Split {
                draw_diff_split(ui, diff, width.max(ui.available_width()), patch_h)
            } else {
                let mut clicked = None;
                ScrollArea::vertical()
                    .id_salt(("gitlab_patch_scroll", diff.path.as_str()))
                    .auto_shrink([false, false])
                    .max_height(patch_h)
                    .show(ui, |ui| {
                        clicked = draw_diff_inline(ui, diff, width.max(ui.available_width()));
                    });
                clicked
            };
            if let Some(row) = clicked {
                actions.push(UiAction::DiffRow(row));
            }
        });
}

// ---- diff rendering --------------------------------------------------------

const WORD_ADD_BG: Color32 = Color32::from_rgb(172, 238, 187);
const WORD_DEL_BG: Color32 = Color32::from_rgb(255, 206, 203);

fn syntax_segment<'a>(segments: &'a [Segment], offset: usize) -> Option<&'a Segment> {
    segments
        .iter()
        .find(|segment| segment.start <= offset && offset < segment.end)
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
                LineKind::Add => WORD_ADD_BG,
                LineKind::Del => WORD_DEL_BG,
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

fn draw_diff_inline(ui: &mut Ui, diff: &crate::app::DiffState, width: f32) -> Option<usize> {
    let row_h = 23.0;
    let mut clicked = None;
    for (index, row) in diff.model.rows.iter().enumerate() {
        let (rect, response) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
        let p = ui.painter();
        match row {
            DiffRow::Line { left, right } => {
                let side = right.as_ref().or(left.as_ref());
                let kind = side.map(|side| side.kind).unwrap_or(LineKind::Context);
                let fill = match kind {
                    LineKind::Add => GL_GREEN_SOFT,
                    LineKind::Del => GL_RED_SOFT,
                    _ => GL_SURFACE,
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
                            GL_FAINT_TEXT,
                        );
                    }
                    let (sign, sign_color) = match kind {
                        LineKind::Add => ("+", GL_GREEN),
                        LineKind::Del => ("−", GL_RED),
                        _ => ("", GL_FAINT),
                    };
                    clipped.text(
                        egui::pos2(rect.left() + 50.0, rect.center().y),
                        Align2::CENTER_CENTER,
                        sign,
                        FontId::monospace(10.5),
                        sign_color,
                    );
                    let text_color = match kind {
                        LineKind::Add => GL_GREEN_TEXT,
                        LineKind::Del => GL_RED_TEXT,
                        _ => GL_BODY,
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
                p.rect_filled(rect, CornerRadius::ZERO, GL_SUBTLE);
                p.text(
                    egui::pos2(rect.left() + 60.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    FontId::proportional(10.5),
                    GL_MUTED,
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
    p.rect_filled(head, CornerRadius::ZERO, GL_SUBTLE);
    p.rect_filled(
        egui::Rect::from_min_max(egui::pos2(head.center().x, head.top()), head.max),
        CornerRadius::ZERO,
        Color32::WHITE,
    );
    p.hline(head.x_range(), head.bottom(), Stroke::new(1.0, GL_LINE));
    p.vline(head.center().x, head.y_range(), Stroke::new(1.0, GL_LINE));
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
        GL_LINE_NO,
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
        GL_LINE_NO,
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
                    let (hunk_rect, _) = ui.allocate_exact_size(vec2(row_w, 25.0), Sense::hover());
                    let p = ui.painter();
                    p.rect_filled(hunk_rect, CornerRadius::ZERO, GL_SUBTLE);
                    p.hline(
                        hunk_rect.x_range(),
                        hunk_rect.bottom(),
                        Stroke::new(1.0, GL_LINE_SOFT),
                    );
                    let hunk_no = hunks.iter().position(|start| *start == index).unwrap_or(0) + 1;
                    let start_line = diff
                        .model
                        .rows
                        .get(index)
                        .and_then(|row| row.side())
                        .and_then(|side| side.no)
                        .unwrap_or(1);
                    p.text(
                        egui::pos2(hunk_rect.left() + 8.0, hunk_rect.center().y),
                        Align2::LEFT_CENTER,
                        format!("Hunk {hunk_no} · line {start_line}"),
                        FontId::monospace(9.5),
                        GL_HUNK_TEXT,
                    );
                }
                let (rect, response) = ui.allocate_exact_size(vec2(row_w, 23.0), Sense::click());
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
                        p.vline(rect.center().x, rect.y_range(), Stroke::new(1.0, GL_LINE));
                    }
                    DiffRow::Note(text) => {
                        p.rect_filled(rect, CornerRadius::ZERO, GL_SUBTLE);
                        p.text(
                            egui::pos2(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(10.5),
                            GL_MUTED,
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
        painter.rect_filled(rect, CornerRadius::ZERO, GL_EMPTY_BG);
        return;
    };
    let fill = match side.kind {
        LineKind::Add => GL_GREEN_SOFT,
        LineKind::Del => GL_RED_SOFT,
        _ => GL_SURFACE,
    };
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    let clipped = painter.with_clip_rect(rect);
    if let Some(no) = side.no {
        clipped.text(
            egui::pos2(rect.left() + 34.0, rect.center().y),
            Align2::RIGHT_CENTER,
            no.to_string(),
            FontId::monospace(9.5),
            GL_GUTTER_NO,
        );
    }
    let (sign, sign_color) = match side.kind {
        LineKind::Add => ("+", GL_GREEN),
        LineKind::Del => ("−", GL_RED),
        _ => ("", GL_FAINT),
    };
    clipped.text(
        egui::pos2(rect.left() + 44.0, rect.center().y),
        Align2::CENTER_CENTER,
        sign,
        FontId::monospace(10.5),
        sign_color,
    );
    let text_color = match side.kind {
        LineKind::Add => GL_GREEN_TEXT,
        LineKind::Del => GL_RED_TEXT,
        _ => GL_DIFF_TEXT,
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

fn setup_egui(ctx: &egui::Context) {
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals(egui::Visuals::light());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 6.0);
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = false;
    });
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
                    .fill(GL_CANVAS)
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
                                .fill(GL_SURFACE)
                                .stroke(Stroke::new(1.0, GL_LINE))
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
                                            .color(GL_INK),
                                    );
                                    ui.label(
                                        RichText::new("Open a Git repository")
                                            .size(13.0)
                                            .color(GL_MUTED),
                                    );
                                    ui.add_space(16.0);
                                    ui.label(
                                        RichText::new("Repository path")
                                            .size(11.0)
                                            .strong()
                                            .color(GL_BODY),
                                    );
                                    ui.add_space(5.0);
                                    Frame::new()
                                        .fill(GL_SUBTLE)
                                        .stroke(Stroke::new(1.0, GL_LINE))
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
                                                        .color(Color32::WHITE),
                                                )
                                                .fill(GL_ORANGE)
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
                                            RichText::new(error).size(10.5).color(GL_ORANGE_DARK),
                                        );
                                    }
                                    ui.add_space(16.0);
                                    ui.separator();
                                    ui.add_space(10.0);
                                    ui.label(
                                        RichText::new("Recent repositories")
                                            .size(11.0)
                                            .strong()
                                            .color(GL_MUTED),
                                    );
                                    ui.add_space(6.0);
                                    if self.recent.is_empty() {
                                        ui.label(
                                            RichText::new(
                                                "No recent repositories yet. Paste a path above, or use Open With in your file manager on a repository folder.",
                                            )
                                            .size(10.5)
                                            .color(GL_FAINT),
                                        );
                                    } else {
                                        ScrollArea::vertical()
                                            .id_salt("gui_repo_picker_recent")
                                            .auto_shrink([false, false])
                                            .max_height(150.0)
                                            .show(ui, |ui| {
                                                for repo in &self.recent {
                                                    let label = repo.to_string_lossy();
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new(label.as_ref())
                                                                    .monospace()
                                                                    .size(10.5)
                                                                    .color(GL_BODY),
                                                            )
                                                            .fill(GL_SUBTLE)
                                                            .stroke(Stroke::new(1.0, GL_LINE))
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
            .with_min_inner_size([1040.0, 640.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "git-diff",
        options,
        Box::new(move |cc| Ok(Box::new(RootApp::new(cc, path.clone())) as Box<dyn eframe::App>)),
    )
}
