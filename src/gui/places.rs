//! Full-workspace views for the non-Changes places in the desktop GUI.

use super::*;

#[derive(Clone, Copy)]
struct PlaceStyle {
    surface: Color32,
    subtle: Color32,
    ink: Color32,
    body: Color32,
    muted: Color32,
    faint: Color32,
    line: Color32,
    line_soft: Color32,
    accent: Color32,
    accent_soft: Color32,
    accent_text: Color32,
    selected: Color32,
    selected_text: Color32,
    green: Color32,
    green_soft: Color32,
    red: Color32,
    red_soft: Color32,
    purple: Color32,
    small_radius: CornerRadius,
}

fn style() -> PlaceStyle {
    PlaceStyle {
        surface: GL_SURFACE,
        subtle: GL_SUBTLE,
        ink: GL_INK,
        body: GL_BODY,
        muted: GL_MUTED,
        faint: GL_FAINT,
        line: GL_LINE,
        line_soft: GL_LINE_SOFT,
        accent: GL_ORANGE,
        accent_soft: GL_ORANGE_SOFT,
        accent_text: GL_ORANGE_DARK,
        selected: GL_BLUE_SOFT,
        selected_text: GL_SELECTED_TEXT,
        green: GL_GREEN,
        green_soft: GL_GREEN_SOFT,
        red: GL_RED,
        red_soft: GL_RED_SOFT,
        purple: GL_PURPLE,
        small_radius: CornerRadius::same(5),
    }
}

fn paint_stats(
    p: &egui::Painter,
    right: f32,
    center_y: f32,
    added: u64,
    removed: u64,
    font_size: f32,
    gap: f32,
    style: PlaceStyle,
) {
    super::paint_stats_right(
        p,
        right,
        center_y,
        added,
        removed,
        false,
        (style.green, style.red),
        font_size,
        gap,
    );
}

fn draw_peek_file_row(
    ui: &mut Ui,
    path: &str,
    insertion: u64,
    deletion: u64,
    binary: bool,
    selected: bool,
    style: PlaceStyle,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::ZERO, style.selected);
    } else if response.hovered() {
        p.rect_filled(rect, CornerRadius::ZERO, style.subtle);
    }
    let clip = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right() - 70.0, rect.bottom()));
    p.with_clip_rect(clip).text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        path,
        FontId::monospace(10.5),
        if selected {
            style.selected_text
        } else {
            style.body
        },
    );
    if binary {
        p.text(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "bin",
            FontId::monospace(9.5),
            style.muted,
        );
    } else {
        paint_stats(
            p,
            rect.right() - 12.0,
            rect.center().y,
            insertion,
            deletion,
            9.5,
            4.0,
            style,
        );
    }
    response
}

fn card_frame(_style: PlaceStyle) -> Frame {
    Frame::new().inner_margin(Margin::same(0))
}

fn action_button(ui: &mut Ui, style: PlaceStyle, label: &str, primary: bool) -> bool {
    let (fill, stroke, text) = if primary {
        (style.accent, Stroke::NONE, Color32::WHITE)
    } else {
        (style.surface, Stroke::new(1.0, style.line), style.body)
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(10.5).color(text))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(style.small_radius)
            .min_size(vec2(0.0, 24.0)),
    )
    .clicked()
}

fn place_header(
    ui: &mut Ui,
    style: PlaceStyle,
    title: &str,
    subtitle: &str,
    buttons: &[(&str, UiAction, bool)],
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(RichText::new(title).size(13.0).strong().color(style.ink));
        ui.label(RichText::new(subtitle).size(10.5).color(style.muted));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            ui.horizontal_wrapped(|ui| {
                let primary = buttons.iter().find(|(_, _, primary)| *primary);
                if let Some((label, action, _)) = primary
                    && action_button(ui, style, label, true)
                {
                    actions.push(action.clone());
                }
                let others: Vec<&(&str, UiAction, bool)> = buttons
                    .iter()
                    .filter(|(_, _, primary)| !*primary)
                    .collect();
                for (label, action, _) in others.iter().take(4) {
                    if action_button(ui, style, label, false) {
                        actions.push(action.clone());
                    }
                }
                if others.len() > 4 {
                    ui.menu_button(RichText::new("More…").size(10.5), |ui| {
                        for (label, action, _) in others.iter().skip(4) {
                            if ui.button(RichText::new(*label).size(11.0)).clicked() {
                                actions.push(action.clone());
                                ui.close();
                            }
                        }
                    });
                }
            });
        });
    });
    ui.add_space(6.0);
    let y = ui.cursor().top();
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, style.line));
    ui.add_space(8.0);
}

pub(super) fn draw_place_workspace(ui: &mut Ui, app: &App, actions: &mut Vec<UiAction>) {
    let style = style();
    Frame::new()
        .fill(style.surface)
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            match app.place {
                Place::History | Place::Graph => {
                    draw_history(ui, app, style, actions);
                }
                Place::Branches => draw_branches(ui, app, style, actions),
                Place::Stash => draw_stash(ui, app, style, actions),
                Place::Merge => draw_merge(ui, app, style, actions),
                Place::Changes => {}
            }
        });
}

// ---- History / Graph -------------------------------------------------------

fn draw_history(ui: &mut Ui, app: &App, style: PlaceStyle, actions: &mut Vec<UiAction>) {
    let history = &app.history;
    let title = if app.place == Place::Graph {
        "Graph"
    } else {
        "History"
    };
    let filtered = history.filtered();
    let subtitle = if filtered {
        format!("{} commits · filtered", history.commits.len())
    } else {
        format!("{} commits", history.commits.len())
    };
    let selected_oid = history.selected_commit().map(|commit| commit.oid.clone());
    let has_inspector = history.inspector.is_some();
    let mut buttons: Vec<(&str, UiAction, bool)> = vec![(
        "Refresh",
        UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE),
        false,
    )];
    if has_inspector {
        buttons.push(("Back to history", UiAction::InspectorClose, true));
        buttons.push((
            "vs worktree",
            UiAction::Key(KeyCode::Char('w'), KeyModifiers::NONE),
            false,
        ));
    } else {
        buttons.extend([
            (
                "Message",
                UiAction::FilterOpen(FilterTarget::History(FilterKind::Message)),
                false,
            ),
            (
                "Author",
                UiAction::FilterOpen(FilterTarget::History(FilterKind::Author)),
                false,
            ),
            (
                "Path",
                UiAction::FilterOpen(FilterTarget::History(FilterKind::Path)),
                false,
            ),
            (
                "Code",
                UiAction::FilterOpen(FilterTarget::History(FilterKind::Pickaxe)),
                false,
            ),
            (
                "Inspect",
                UiAction::Key(KeyCode::Enter, KeyModifiers::NONE),
                true,
            ),
            (
                "New branch",
                UiAction::Key(KeyCode::Char('b'), KeyModifiers::NONE),
                false,
            ),
            (
                "New tag",
                UiAction::Key(KeyCode::Char('t'), KeyModifiers::NONE),
                false,
            ),
            (
                "Checkout",
                UiAction::Key(KeyCode::Char('o'), KeyModifiers::NONE),
                false,
            ),
            (
                "Cherry-pick",
                UiAction::Key(KeyCode::Char('c'), KeyModifiers::NONE),
                false,
            ),
            (
                "Revert",
                UiAction::Key(KeyCode::Char('v'), KeyModifiers::NONE),
                false,
            ),
            (
                "Reset",
                UiAction::Key(KeyCode::Char('x'), KeyModifiers::NONE),
                false,
            ),
        ]);
        if filtered {
            buttons.push(("Clear filters", UiAction::HistoryClearFilters, false));
        }
    }
    if let Some(oid) = selected_oid {
        buttons.push(("Copy SHA", UiAction::Copy(oid), false));
    }
    place_header(ui, style, title, &subtitle, &buttons, actions);

    let height = ui.available_height().max(180.0);
    if let Some(inspector) = &history.inspector {
        draw_history_inspector(ui, app, inspector, style, height, actions);
        return;
    }

    card_frame(style).show(ui, |ui| {
        let width = ui.available_width().max(200.0);
        ui.set_width(width);
        ui.set_min_height(height);
        if let Some(error) = &history.error {
            ui.add_space(16.0);
            ui.label(RichText::new(error).size(12.0).color(style.red));
            return;
        }
        let filtered_summary = history_filter_summary(&history.filter);
        if !filtered_summary.is_empty() {
            Frame::new()
                .fill(style.accent_soft)
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.label(
                        RichText::new(filtered_summary)
                            .size(10.5)
                            .color(style.accent_text),
                    );
                });
        }
        if history.commits.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(if history.loading {
                        "Loading commits…"
                    } else {
                        "No commits to show."
                    })
                    .size(12.0)
                    .color(style.muted),
                );
            });
            return;
        }
        let row_h = 44.0;
        let footer_h = if !history.exhausted { 38.0 } else { 0.0 };
        let list_h = (height - footer_h - 6.0).max(60.0);
        ScrollArea::vertical()
            .id_salt("gui_history_scroll")
            .auto_shrink([false, false])
            .max_height(list_h)
            .show(ui, |ui| {
                let row_w = ui.available_width();
                for (index, commit) in history.commits.iter().enumerate() {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(row_w, row_h), Sense::click());
                    let p = ui.painter();
                    let selected = index == history.selected;
                    if selected {
                        p.rect_filled(rect, CornerRadius::ZERO, style.selected);
                    } else if response.hovered() {
                        p.rect_filled(rect, CornerRadius::ZERO, style.subtle);
                    }
                    let mut x = rect.left() + 10.0;
                    if app.place == Place::Graph {
                        let graph_w = history
                            .graph
                            .rows
                            .get(index)
                            .map(|row| row.node_column() + 2)
                            .unwrap_or(0) as f32
                            * 7.0;
                        let cells = history
                            .graph
                            .rows
                            .get(index)
                            .map(|row| row.cells.iter().collect::<String>())
                            .unwrap_or_default();
                        p.text(
                            egui::pos2(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            cells,
                            FontId::monospace(11.0),
                            style.accent,
                        );
                        x += graph_w.max(14.0) + 6.0;
                    }
                    p.text(
                        egui::pos2(x, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        commit.short(),
                        FontId::monospace(10.5),
                        style.accent_text,
                    );
                    let sha_w = p
                        .layout_no_wrap(
                            commit.short().to_owned(),
                            FontId::monospace(10.5),
                            style.accent_text,
                        )
                        .size()
                        .x;
                    let subject_x = x + sha_w + 9.0;
                    let right_reserved = 190.0;
                    let text_clip = egui::Rect::from_min_max(
                        egui::pos2(subject_x, rect.top()),
                        egui::pos2(rect.right() - right_reserved, rect.bottom()),
                    );
                    let clipped = p.with_clip_rect(text_clip);
                    clipped.text(
                        egui::pos2(subject_x, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        &commit.subject,
                        FontId::proportional(12.0),
                        if selected {
                            style.selected_text
                        } else {
                            style.ink
                        },
                    );
                    let refs = commit.refs.join(" · ");
                    let second = if refs.is_empty() {
                        format!("{}  ·  {}", commit.author, format_time(commit.time))
                    } else {
                        format!("{}  ·  {}", refs, commit.author)
                    };
                    clipped.text(
                        egui::pos2(x, rect.center().y + 8.0),
                        Align2::LEFT_CENTER,
                        second,
                        FontId::proportional(10.0),
                        if refs.is_empty() {
                            style.muted
                        } else {
                            style.purple
                        },
                    );
                    let (added, removed) = history.stats.get(index).copied().unwrap_or((0, 0));
                    paint_stats(
                        p,
                        rect.right() - 12.0,
                        rect.center().y,
                        added,
                        removed,
                        10.0,
                        5.0,
                        style,
                    );
                    p.hline(
                        rect.x_range(),
                        rect.bottom(),
                        Stroke::new(1.0, style.line_soft),
                    );
                    if response.double_clicked() {
                        actions.push(UiAction::HistorySelect(index));
                        actions.push(UiAction::Key(KeyCode::Enter, KeyModifiers::NONE));
                    } else if response.clicked() {
                        actions.push(UiAction::HistorySelect(index));
                    }
                }
            });
        if !history.exhausted {
            ui.allocate_ui_with_layout(
                vec2(width, footer_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add_space(12.0);
                    if ui.small_button("Load more commits").clicked() {
                        actions.push(UiAction::HistoryLoadMore);
                    }
                    if history.loading {
                        ui.label(RichText::new("loading…").size(10.0).color(style.muted));
                    }
                },
            );
        }
    });
}

fn history_filter_summary(filter: &crate::git::log::LogFilter) -> String {
    let mut parts = Vec::new();
    if let Some(message) = &filter.grep {
        parts.push(format!("message: {message}"));
    }
    if let Some(author) = &filter.author {
        parts.push(format!("author: {author}"));
    }
    if let Some(path) = &filter.path {
        parts.push(format!("path: {path}"));
    }
    if let Some(code) = &filter.pickaxe {
        parts.push(format!("code: {code}"));
    }
    parts.join("  ·  ")
}

fn format_time(seconds: i64) -> String {
    let now = crate::history::now();
    crate::history::relative(seconds, now)
}

fn draw_history_inspector(
    ui: &mut Ui,
    app: &App,
    inspector: &crate::history::Inspector,
    style: PlaceStyle,
    height: f32,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(300.0, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                ui.set_width(300.0);
                ui.set_min_height(height);
                ui.allocate_ui_with_layout(
                    vec2(300.0, 48.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add_space(12.0);
                        if ui.small_button("Back").clicked() {
                            actions.push(UiAction::InspectorClose);
                        }
                        if let Some(commit) = app.history.selected_commit() {
                            ui.label(
                                RichText::new(commit.short())
                                    .monospace()
                                    .size(10.5)
                                    .color(style.accent_text),
                            );
                        }
                    },
                );
                let Some(detail) = &inspector.detail else {
                    ui.add_space(20.0);
                    if let Some(error) = &inspector.error {
                        ui.label(RichText::new(error).size(11.0).color(style.red));
                    } else {
                        ui.label(
                            RichText::new("Loading commit…")
                                .size(11.0)
                                .color(style.muted),
                        );
                    }
                    return;
                };
                Frame::new()
                    .fill(style.subtle)
                    .stroke(Stroke::new(1.0, style.line))
                    .inner_margin(Margin::symmetric(10, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&detail.commit.subject)
                                .size(12.5)
                                .strong()
                                .color(style.ink),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{}  ·  {}",
                                detail.commit.author,
                                format_time(detail.commit.time)
                            ))
                            .size(10.0)
                            .color(style.muted),
                        );
                        let mut meta = format!(
                            "{} files  ·  +{} −{}",
                            detail.files.len(),
                            detail.insertions,
                            detail.deletions
                        );
                        if !detail.commit.refs.is_empty() {
                            meta.push_str("  ·  ");
                            meta.push_str(&detail.commit.refs.join(" · "));
                        }
                        ui.label(RichText::new(meta).size(10.0).color(style.muted));
                        if !detail.commit.body.trim().is_empty() {
                            ui.label(
                                RichText::new(detail.commit.body.trim())
                                    .size(10.5)
                                    .color(style.body),
                            );
                        }
                    });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new(format!("Files · {}", detail.files.len()))
                            .size(10.5)
                            .strong()
                            .color(style.muted),
                    );
                });
                let list_h = (ui.available_height() - 34.0).max(60.0);
                ScrollArea::vertical()
                    .id_salt("gui_inspector_files")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        for (index, file) in detail.files.iter().enumerate() {
                            let response = draw_peek_file_row(
                                ui,
                                &file.path,
                                file.insertions,
                                file.deletions,
                                false,
                                index == inspector.selected,
                                style,
                            );
                            if response.clicked() {
                                actions.push(UiAction::InspectorSelectFile(index));
                            }
                        }
                    });
            });
        });
        ui.add_space(14.0);
        let diff_w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(diff_w, height), Layout::top_down(Align::Min), |ui| {
            draw_readonly_diff(
                ui,
                inspector.patch.as_ref(),
                style,
                diff_w,
                height,
                "No patch for this file.",
                actions,
            );
        });
    });
}

// ---- Branches --------------------------------------------------------------

fn draw_branches(ui: &mut Ui, app: &App, style: PlaceStyle, actions: &mut Vec<UiAction>) {
    let refs = &app.branches;
    let subtitle = format!(
        "{} local · {} remotes · {} tags",
        refs.refs.branches.len(),
        refs.refs.remotes.len(),
        refs.refs.tags.len()
    );
    let mut buttons: Vec<(&str, UiAction, bool)> = vec![
        (
            "Refresh",
            UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE),
            false,
        ),
        (
            "Filter",
            UiAction::FilterOpen(FilterTarget::Branches),
            false,
        ),
        (
            "Undo delete",
            UiAction::Key(KeyCode::Char('u'), KeyModifiers::NONE),
            false,
        ),
        (
            "Fetch",
            UiAction::Key(KeyCode::Char('f'), KeyModifiers::NONE),
            false,
        ),
    ];
    match refs.section {
        crate::branches::Section::Local => {
            buttons.push((
                "Checkout",
                UiAction::Key(KeyCode::Enter, KeyModifiers::NONE),
                true,
            ));
            buttons.push((
                "New branch",
                UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Rename",
                UiAction::Key(KeyCode::Char('R'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Delete",
                UiAction::Key(KeyCode::Char('d'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Upstream",
                UiAction::Key(KeyCode::Char('U'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Push",
                UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Pull",
                UiAction::Key(KeyCode::Char('l'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Merge",
                UiAction::Key(KeyCode::Char('m'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Rebase",
                UiAction::Key(KeyCode::Char('b'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Force push",
                UiAction::Key(KeyCode::Char('P'), KeyModifiers::NONE),
                false,
            ));
        }
        crate::branches::Section::Remotes => {
            buttons.push((
                "New from remote",
                UiAction::Key(KeyCode::Enter, KeyModifiers::NONE),
                true,
            ));
            buttons.push((
                "Add remote",
                UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Rename",
                UiAction::Key(KeyCode::Char('R'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Delete remote",
                UiAction::Key(KeyCode::Char('d'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "URL",
                UiAction::Key(KeyCode::Char('U'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Push",
                UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Prune",
                UiAction::Key(KeyCode::Char('P'), KeyModifiers::NONE),
                false,
            ));
        }
        crate::branches::Section::Tags => {
            buttons.push((
                "New tag",
                UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE),
                true,
            ));
            buttons.push((
                "Delete tag",
                UiAction::Key(KeyCode::Char('d'), KeyModifiers::NONE),
                false,
            ));
            buttons.push((
                "Push tag",
                UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE),
                false,
            ));
        }
    }
    place_header(ui, style, "Branches", &subtitle, &buttons, actions);

    let height = ui.available_height().max(180.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(380.0, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                let width = 380.0;
                ui.set_width(width);
                ui.set_min_height(height);
                let tabs = [
                    (crate::branches::Section::Local, "Local"),
                    (crate::branches::Section::Remotes, "Remotes"),
                    (crate::branches::Section::Tags, "Tags"),
                ];
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    for (section, label) in tabs {
                        let active = refs.section == section;
                        let count = match section {
                            crate::branches::Section::Local => refs.refs.branches.len(),
                            crate::branches::Section::Remotes => refs.refs.remotes.len(),
                            crate::branches::Section::Tags => refs.refs.tags.len(),
                        };
                        if ui
                            .selectable_label(active, format!("{label} ({count})"))
                            .clicked()
                        {
                            actions.push(UiAction::BranchSection(section));
                        }
                    }
                });
                if !refs.filter.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!("Filter: {}", refs.filter))
                                .size(10.0)
                                .color(style.accent_text),
                        );
                    });
                }
                if let Some(error) = &refs.error {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new(error).size(11.0).color(style.red));
                    });
                }
                if refs.is_empty() {
                    ui.add_space(26.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Nothing in this section.")
                                .size(12.0)
                                .color(style.muted),
                        );
                    });
                    return;
                }
                let list_h = (ui.available_height() - 8.0).max(80.0);
                ScrollArea::vertical()
                    .id_salt("gui_branches_scroll")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        let row_w = ui.available_width();
                        for view in 0..refs.len() {
                            let raw = refs.raw_index(view).unwrap_or(view);
                            let (title, sub, badge) = branch_row_text(refs, raw);
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(row_w, 34.0), Sense::click());
                            let p = ui.painter();
                            let selected = view == refs.selected;
                            if selected {
                                p.rect_filled(rect, CornerRadius::ZERO, style.selected);
                            } else if response.hovered() {
                                p.rect_filled(rect, CornerRadius::ZERO, style.subtle);
                            }
                            let clip = egui::Rect::from_min_max(
                                rect.min,
                                egui::pos2(rect.right() - 10.0, rect.bottom()),
                            );
                            p.with_clip_rect(clip).text(
                                egui::pos2(rect.left() + 14.0, rect.center().y - 7.0),
                                Align2::LEFT_CENTER,
                                title,
                                FontId::monospace(11.0),
                                if selected {
                                    style.selected_text
                                } else {
                                    style.ink
                                },
                            );
                            p.with_clip_rect(clip).text(
                                egui::pos2(rect.left() + 14.0, rect.center().y + 7.0),
                                Align2::LEFT_CENTER,
                                sub,
                                FontId::proportional(9.5),
                                style.muted,
                            );
                            if let Some(badge) = badge {
                                p.with_clip_rect(clip).text(
                                    egui::pos2(rect.right() - 16.0, rect.center().y),
                                    Align2::RIGHT_CENTER,
                                    badge,
                                    FontId::monospace(9.5),
                                    style.accent_text,
                                );
                            }
                            if response.double_clicked() {
                                actions.push(UiAction::BranchSelect(view));
                                actions.push(UiAction::Key(KeyCode::Enter, KeyModifiers::NONE));
                            } else if response.clicked() {
                                actions.push(UiAction::BranchSelect(view));
                            }
                        }
                    });
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let detail_w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(detail_w, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                let width = detail_w;
                ui.set_width(width);
                ui.set_min_height(height);
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        let title = refs
                            .selected_name()
                            .map(str::to_owned)
                            .unwrap_or_else(|| "No ref selected".to_owned());
                        ui.label(RichText::new(title).size(15.0).strong().color(style.ink));
                        ui.label(
                            RichText::new(branch_detail_line(refs))
                                .size(11.0)
                                .color(style.muted),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(16.0);
                        if let Some(oid) = refs.selected_oid()
                            && action_button(ui, style, "Copy SHA", false)
                        {
                            actions.push(UiAction::Copy(oid.to_owned()));
                        }
                    });
                });
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.label(
                        RichText::new(branch_explainer(refs))
                            .size(11.5)
                            .color(style.body),
                    );
                });
                if let Some(oid) = refs.selected_oid() {
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(format!("tip commit: {}", crate::history::short(oid)))
                                .monospace()
                                .size(11.0)
                                .color(style.accent_text),
                        );
                    });
                }
            });
        });
    });
}

fn branch_row_text(
    branches: &crate::branches::Branches,
    raw: usize,
) -> (String, String, Option<String>) {
    match branches.section {
        crate::branches::Section::Local => {
            let Some(branch) = branches.refs.branches.get(raw) else {
                return ("?".to_owned(), String::new(), None);
            };
            let head = if branch.head { "* " } else { "" };
            let mut sub = branch
                .upstream
                .clone()
                .unwrap_or_else(|| "no upstream".to_owned());
            if branch.gone {
                sub.push_str(" · gone");
            } else if branch.ahead > 0 || branch.behind > 0 {
                sub.push_str(&format!(" · ahead {} · behind {}", branch.ahead, branch.behind));
            }
            (
                format!("{head}{}", branch.name),
                sub,
                branch.head.then(|| "HEAD".to_owned()),
            )
        }
        crate::branches::Section::Remotes => {
            let Some(remote) = branches.refs.remotes.get(raw) else {
                return ("?".to_owned(), String::new(), None);
            };
            let sub = if remote.is_head {
                "symbolic HEAD".to_owned()
            } else if remote.tracked {
                "tracked".to_owned()
            } else {
                remote.remote.clone()
            };
            (
                remote.name.clone(),
                sub,
                remote.is_head.then(|| "HEAD".to_owned()),
            )
        }
        crate::branches::Section::Tags => {
            let Some(tag) = branches.refs.tags.get(raw) else {
                return ("?".to_owned(), String::new(), None);
            };
            let sub = tag
                .message
                .clone()
                .unwrap_or_else(|| "lightweight tag".to_owned());
            (tag.name.clone(), sub, None)
        }
    }
}

fn branch_detail_line(branches: &crate::branches::Branches) -> String {
    match branches.section {
        crate::branches::Section::Local => {
            let Some(branch) = branches.selected_branch() else {
                return "Select a local branch.".to_owned();
            };
            let mut line = format!("branch at {}", crate::history::short(&branch.oid));
            if let Some(upstream) = &branch.upstream {
                line.push_str(&format!(" · tracking {upstream}"));
            }
            if branch.gone {
                line.push_str(" · upstream gone");
            }
            line
        }
        crate::branches::Section::Remotes => {
            let Some(remote) = branches.selected_remote() else {
                return "Select a remote-tracking branch.".to_owned();
            };
            format!(
                "remote ref at {} · {}",
                crate::history::short(&remote.oid),
                if remote.tracked {
                    "tracked locally"
                } else {
                    "not tracked"
                }
            )
        }
        crate::branches::Section::Tags => {
            let Some(tag) = branches.selected_tag() else {
                return "Select a tag.".to_owned();
            };
            format!("tag at {}", crate::history::short(&tag.oid))
        }
    }
}

fn branch_explainer(branches: &crate::branches::Branches) -> String {
    match branches.section {
        crate::branches::Section::Local => {
            "Double-click a branch or use Checkout to switch the working tree.".to_owned()
        }
        crate::branches::Section::Remotes => {
            "Double-click a remote branch to create and check out a local tracking branch."
                .to_owned()
        }
        crate::branches::Section::Tags => "Tags point at fixed commits.".to_owned(),
    }
}

// ---- Stash -----------------------------------------------------------------

fn draw_stash(ui: &mut Ui, app: &App, style: PlaceStyle, actions: &mut Vec<UiAction>) {
    let stash = &app.stash;
    let subtitle = if let Some(peek) = &stash.peek {
        format!("{} · {} files", peek.reference, peek.files.len())
    } else if stash.filter.is_empty() {
        format!("{} stashes", stash.entries.len())
    } else {
        format!("{} shown · filtered", stash.len())
    };
    let buttons: Vec<(&str, UiAction, bool)> = if stash.peek.is_some() {
        vec![
            ("Close peek", UiAction::PeekClose, true),
            (
                "Layout",
                UiAction::DiffLayout(app.diff_layout.next()),
                false,
            ),
        ]
    } else if stash.entries.is_empty() {
        let mut buttons = vec![
            (
                "New stash",
                UiAction::Key(KeyCode::Char('s'), KeyModifiers::NONE),
                true,
            ),
            (
                "Refresh",
                UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE),
                false,
            ),
        ];
        if !stash.filter.is_empty() {
            buttons.push(("Filter", UiAction::FilterOpen(FilterTarget::Stash), false));
        }
        buttons
    } else {
        vec![
            (
                "New stash",
                UiAction::Key(KeyCode::Char('s'), KeyModifiers::NONE),
                true,
            ),
            (
                "Refresh",
                UiAction::Key(KeyCode::Char('r'), KeyModifiers::NONE),
                false,
            ),
            ("Filter", UiAction::FilterOpen(FilterTarget::Stash), false),
            (
                "Undo drop",
                UiAction::Key(KeyCode::Char('u'), KeyModifiers::NONE),
                false,
            ),
            (
                "Apply",
                UiAction::Key(KeyCode::Char('a'), KeyModifiers::NONE),
                false,
            ),
            (
                "Pop",
                UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE),
                false,
            ),
            (
                "Drop",
                UiAction::Key(KeyCode::Char('d'), KeyModifiers::NONE),
                false,
            ),
        ]
    };
    place_header(ui, style, "Stash", &subtitle, &buttons, actions);

    let height = ui.available_height().max(180.0);
    if stash.peek.is_none() && stash.is_empty() {
        let width = ui.available_width();
        let empty_height = ui.available_height().max(180.0);
        card_frame(style).show(ui, |ui| {
            ui.set_width(width);
            ui.set_min_height(empty_height);
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                if stash.filter.is_empty() {
                    ui.label(
                        RichText::new("The stash is empty.")
                            .size(15.0)
                            .strong()
                            .color(style.ink),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Save uncommitted changes with New stash to see them here.")
                            .size(11.5)
                            .color(style.muted),
                    );
                } else {
                    ui.label(
                        RichText::new("No stashes match this filter.")
                            .size(15.0)
                            .strong()
                            .color(style.ink),
                    );
                }
            });
        });
        return;
    }
    if let Some(peek) = &stash.peek {
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(vec2(300.0, height), Layout::top_down(Align::Min), |ui| {
                card_frame(style).show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.set_min_height(height);
                    ui.allocate_ui_with_layout(
                        vec2(300.0, 44.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(12.0);
                            if ui.small_button("Back to stashes").clicked() {
                                actions.push(UiAction::PeekClose);
                            }
                            ui.label(
                                RichText::new(&peek.reference)
                                    .monospace()
                                    .size(10.5)
                                    .color(style.accent_text),
                            );
                        },
                    );
                    if let Some(error) = &peek.error {
                        ui.horizontal(|ui| {
                            ui.add_space(12.0);
                            ui.label(RichText::new(error).size(11.0).color(style.red));
                        });
                    }
                    let list_h = (ui.available_height() - 6.0).max(80.0);
                    ScrollArea::vertical()
                        .id_salt("gui_peek_files")
                        .auto_shrink([false, false])
                        .max_height(list_h)
                        .show(ui, |ui| {
                            for (index, file) in peek.files.iter().enumerate() {
                                let response = draw_peek_file_row(
                                    ui,
                                    &file.path,
                                    file.insertions,
                                    file.deletions,
                                    file.binary,
                                    index == peek.selected,
                                    style,
                                );
                                if response.clicked() {
                                    actions.push(UiAction::PeekSelectFile(index));
                                }
                            }
                        });
                });
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            let diff_w = ui.available_width();
            ui.allocate_ui_with_layout(vec2(diff_w, height), Layout::top_down(Align::Min), |ui| {
                draw_readonly_diff(
                    ui,
                    peek.patch.as_ref(),
                    style,
                    diff_w,
                    height,
                    "Select a file in the stash to inspect it.",
                    actions,
                );
            });
        });
        return;
    }

    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(360.0, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                ui.set_width(360.0);
                ui.set_min_height(height);
                if let Some(error) = &stash.error {
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.label(RichText::new(error).size(11.0).color(style.red));
                    });
                }
                if !stash.filter.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!("Filter: {}", stash.filter))
                                .size(10.0)
                                .color(style.accent_text),
                        );
                    });
                }
                if stash.is_empty() {
                    ui.add_space(34.0);
                    ui.vertical_centered(|ui| {
                        let text = if stash.filter.is_empty() {
                            "The stash is empty."
                        } else {
                            "No stash matches this filter."
                        };
                        ui.label(RichText::new(text).size(12.0).color(style.muted));
                    });
                    return;
                }
                let list_h = (ui.available_height() - 8.0).max(80.0);
                ScrollArea::vertical()
                    .id_salt("gui_stash_scroll")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        let row_w = ui.available_width();
                        for view in 0..stash.len() {
                            let raw = stash.raw_index(view).unwrap_or(view);
                            let Some(entry) = stash.entries.get(raw) else {
                                continue;
                            };
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(row_w, 40.0), Sense::click());
                            let p = ui.painter();
                            let selected = view == stash.selected;
                            if selected {
                                p.rect_filled(rect, CornerRadius::ZERO, style.selected);
                            } else if response.hovered() {
                                p.rect_filled(rect, CornerRadius::ZERO, style.subtle);
                            }
                            let clip = egui::Rect::from_min_max(
                                rect.min,
                                egui::pos2(rect.right() - 10.0, rect.bottom()),
                            );
                            let clipped = p.with_clip_rect(clip);
                            clipped.text(
                                egui::pos2(rect.left() + 14.0, rect.center().y - 7.0),
                                Align2::LEFT_CENTER,
                                &entry.subject,
                                FontId::proportional(11.5),
                                if selected {
                                    style.selected_text
                                } else {
                                    style.ink
                                },
                            );
                            let mut sub = entry.reference.clone();
                            if let Some(branch) = &entry.branch {
                                sub.push_str(&format!(" · on {branch}"));
                            }
                            if let Some(time) = entry.time {
                                sub.push_str(&format!(" · {}", format_time(time)));
                            }
                            if let Some((files, added, removed)) = entry.stats {
                                sub.push_str(&format!(" · {files} files +{added} −{removed}"));
                            }
                            clipped.text(
                                egui::pos2(rect.left() + 14.0, rect.center().y + 8.0),
                                Align2::LEFT_CENTER,
                                sub,
                                FontId::proportional(9.5),
                                if selected {
                                    style.muted
                                } else {
                                    style.faint
                                },
                            );
                            p.hline(
                                rect.x_range(),
                                rect.bottom(),
                                Stroke::new(1.0, style.line_soft),
                            );
                            if response.double_clicked() {
                                actions.push(UiAction::StashSelect(view));
                                actions.push(UiAction::Key(KeyCode::Enter, KeyModifiers::NONE));
                            } else if response.clicked() {
                                actions.push(UiAction::StashSelect(view));
                            }
                        }
                    });
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let detail_w = ui.available_width();
        ui.allocate_ui_with_layout(
            vec2(detail_w, height),
            Layout::top_down(Align::Min),
            |ui| {
                card_frame(style).show(ui, |ui| {
                    ui.set_width(detail_w);
                    ui.set_min_height(height);
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        ui.vertical(|ui| {
                            let reference = stash
                                .selected_reference()
                                .map(str::to_owned)
                                .unwrap_or_else(|| "No stash selected".to_owned());
                            ui.label(
                                RichText::new(reference)
                                    .size(15.0)
                                    .strong()
                                    .color(style.ink),
                            );
                            if let Some(entry) = stash.selected_entry() {
                                ui.label(
                                    RichText::new(&entry.subject)
                                        .size(11.5)
                                        .color(style.muted),
                                );
                            }
                        });
                    });
                    ui.add_space(16.0);
                    ui.separator();
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        ui.label(
                            RichText::new(
                                "Double-click a stash to inspect its files, or use Peek selected.",
                            )
                            .size(11.0)
                            .color(style.muted),
                        );
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Peek selected")
                                        .size(11.5)
                                        .color(Color32::WHITE),
                                )
                                .fill(style.accent)
                                .stroke(Stroke::NONE)
                                .corner_radius(style.small_radius),
                            )
                            .clicked()
                        {
                            actions.push(UiAction::Key(KeyCode::Enter, KeyModifiers::NONE));
                        }
                    });
                });
            },
        );
    });
}

// ---- Merge / conflicts -----------------------------------------------------

fn operation_name(operation: crate::git::repo::Operation) -> &'static str {
    use crate::git::repo::Operation;
    match operation {
        Operation::Merge => "Merge",
        Operation::Rebase => "Rebase",
        Operation::CherryPick => "Cherry-pick",
        Operation::Revert => "Revert",
        Operation::Bisect => "Bisect",
        Operation::ApplyMailbox => "Apply mailbox",
    }
}

fn draw_merge(ui: &mut Ui, app: &App, style: PlaceStyle, actions: &mut Vec<UiAction>) {
    let operation = app
        .operation
        .map(operation_name)
        .unwrap_or("No operation in progress");
    let unresolved = app
        .snapshot
        .entries
        .iter()
        .filter(|entry| entry.kind == crate::git::status::Kind::Unmerged)
        .count();
    let subtitle = if let Some(resolver) = &app.resolver {
        format!(
            "{} · {} conflicts · {} unresolved",
            resolver.path,
            resolver.conflicts(),
            resolver.unresolved()
        )
    } else if app.operation.is_some() && unresolved > 0 {
        format!(
            "{operation} · {unresolved} conflicted {}",
            if unresolved == 1 { "file" } else { "files" }
        )
    } else if app.operation.is_some() {
        format!("{operation} in progress")
    } else {
        operation.to_owned()
    };
    let buttons: Vec<(&str, UiAction, bool)> = if app.resolver.is_some() {
        vec![
            (
                "Continue",
                UiAction::Key(KeyCode::Char('c'), KeyModifiers::NONE),
                true,
            ),
            (
                "Abort",
                UiAction::Key(KeyCode::Char('a'), KeyModifiers::NONE),
                false,
            ),
            (
                "Save",
                UiAction::Key(KeyCode::Char('s'), KeyModifiers::NONE),
                false,
            ),
            (
                "Save + stage",
                UiAction::Key(KeyCode::Char('m'), KeyModifiers::NONE),
                false,
            ),
            (
                "Undo choice",
                UiAction::Key(KeyCode::Char('u'), KeyModifiers::NONE),
                false,
            ),
            (
                "Next file",
                UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE),
                false,
            ),
            ("Editor", UiAction::OpenEditor, false),
        ]
    } else if app.operation.is_some() {
        vec![
            (
                "Continue",
                UiAction::Key(KeyCode::Char('c'), KeyModifiers::NONE),
                true,
            ),
            (
                "Abort",
                UiAction::Key(KeyCode::Char('a'), KeyModifiers::NONE),
                false,
            ),
            ("Refresh", UiAction::Place(Place::Merge), false),
        ]
    } else {
        vec![("Refresh", UiAction::Place(Place::Merge), false)]
    };
    place_header(ui, style, "Merge", &subtitle, &buttons, actions);

    let Some(resolver) = &app.resolver else {
        card_frame(style).show(ui, |ui| {
            let width = ui.available_width();
            let height = ui.available_height().max(180.0);
            ui.set_width(width);
            ui.set_min_height(height);
            ui.add_space(60.0);
            ui.vertical_centered(|ui| {
                let (title, detail) = if app.operation.is_some() && unresolved > 0 {
                    (
                        "Conflicted files are waiting.",
                        "Select a conflicted file in Changes to open the resolver here."
                            .to_owned(),
                    )
                } else if app.operation.is_some() {
                    (
                        "No conflicted files remain.",
                        format!("{operation} in progress · continue or abort from the toolbar."),
                    )
                } else {
                    (
                        "Nothing to resolve.",
                        "Conflicts from merges, rebases and cherry-picks appear here."
                            .to_owned(),
                    )
                };
                ui.label(RichText::new(title).size(16.0).strong().color(style.ink));
                ui.add_space(4.0);
                ui.label(RichText::new(detail).size(11.5).color(style.muted));
            });
        });
        return;
    };
    if let Some(error) = &resolver.error {
        Frame::new()
            .fill(style.red_soft)
            .stroke(Stroke::new(1.0, style.red))
            .corner_radius(style.small_radius)
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(error).size(11.0).color(style.red));
            });
        ui.add_space(8.0);
    }

    let height = ui.available_height().max(180.0);
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(vec2(250.0, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                ui.set_width(250.0);
                ui.set_min_height(height);
                let conflicts: Vec<usize> =
                    resolver.conflicts_iter().map(|(index, _)| index).collect();
                if conflicts.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No conflict blocks.")
                                .size(11.5)
                                .color(style.muted),
                        );
                    });
                    return;
                }
                let list_h = (height - 8.0).max(80.0);
                ScrollArea::vertical()
                    .id_salt("gui_merge_blocks")
                    .auto_shrink([false, false])
                    .max_height(list_h)
                    .show(ui, |ui| {
                        let row_w = ui.available_width();
                        for (ordinal, (block_index, conflict)) in
                            resolver.conflicts_iter().enumerate()
                        {
                            let (rect, response) =
                                ui.allocate_exact_size(vec2(row_w, 44.0), Sense::click());
                            let p = ui.painter();
                            let selected = ordinal == resolver.selected;
                            if selected {
                                p.rect_filled(rect, CornerRadius::ZERO, style.selected);
                            } else if response.hovered() {
                                p.rect_filled(rect, CornerRadius::ZERO, style.subtle);
                            }
                            let choice_color = match conflict.choice {
                                Choice::Unresolved => style.red,
                                _ => style.green,
                            };
                            p.text(
                                egui::pos2(rect.left() + 12.0, rect.center().y - 7.0),
                                Align2::LEFT_CENTER,
                                format!("Conflict {} · line {}", ordinal + 1, conflict.start + 1),
                                FontId::proportional(11.5),
                                if selected {
                                    style.selected_text
                                } else {
                                    style.ink
                                },
                            );
                            p.text(
                                egui::pos2(rect.left() + 12.0, rect.center().y + 8.0),
                                Align2::LEFT_CENTER,
                                format!("choice: {}", conflict.choice.label()),
                                FontId::monospace(9.5),
                                choice_color,
                            );
                            p.text(
                                egui::pos2(rect.right() - 12.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                format!("block {}", block_index + 1),
                                FontId::monospace(9.0),
                                style.faint,
                            );
                            if response.clicked() {
                                actions.push(UiAction::MergeSelectBlock(ordinal));
                            }
                        }
                    });
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        let detail_w = ui.available_width();
        ui.allocate_ui_with_layout(vec2(detail_w, height), Layout::top_down(Align::Min), |ui| {
            card_frame(style).show(ui, |ui| {
                ui.set_width(detail_w);
                ui.set_min_height(height);
                let selected = resolver.conflicts_iter().nth(resolver.selected);
                let Some((block_index, conflict)) = selected else {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("Select a conflict block.")
                                .size(12.0)
                                .color(style.muted),
                        );
                    });
                    return;
                };
                ui.allocate_ui_with_layout(
                    vec2(detail_w, 46.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add_space(14.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Conflict {} · line {} · block {}",
                                    resolver.selected + 1,
                                    conflict.start + 1,
                                    block_index + 1
                                ))
                                .size(12.5)
                                .strong()
                                .color(style.ink),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Current decision: {} · {} unresolved remain",
                                    conflict.choice.label(),
                                    resolver.unresolved()
                                ))
                                .size(10.5)
                                .color(style.muted),
                            );
                        });
                    },
                );
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                    for (label, choice, active) in [
                        ("Ours", Choice::Ours, conflict.choice == Choice::Ours),
                        ("Theirs", Choice::Theirs, conflict.choice == Choice::Theirs),
                        ("Both", Choice::Both, conflict.choice == Choice::Both),
                        (
                            "Neither",
                            Choice::Neither,
                            conflict.choice == Choice::Neither,
                        ),
                        ("Base", Choice::Base, conflict.choice == Choice::Base),
                    ] {
                        let fill = if active { style.accent } else { style.surface };
                        let color = if active { Color32::WHITE } else { style.body };
                        if ui
                            .add(
                                egui::Button::new(RichText::new(label).size(11.0).color(color))
                                    .fill(fill)
                                    .stroke(Stroke::new(1.0, style.line))
                                    .corner_radius(style.small_radius)
                                    .min_size(vec2(66.0, 26.0)),
                            )
                            .clicked()
                        {
                            actions.push(UiAction::MergeChoice(choice));
                        }
                    }
                    if ui.small_button("Unresolve").clicked() {
                        actions.push(UiAction::MergeChoice(Choice::Unresolved));
                    }
                });
                ui.add_space(10.0);
                let columns = if conflict.has_base { 3 } else { 2 };
                let inner_w = (detail_w - 28.0 - 12.0 * (columns as f32 - 1.0)) / columns as f32;
                let columns_h = (height - 118.0).max(80.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(14.0);
                    let sides: Vec<(&str, Vec<String>, Color32)> = if conflict.has_base {
                        vec![
                            ("ours", conflict.ours.clone(), style.green_soft),
                            ("base", conflict.base.clone(), style.subtle),
                            ("theirs", conflict.theirs.clone(), style.red_soft),
                        ]
                    } else {
                        vec![
                            ("ours", conflict.ours.clone(), style.green_soft),
                            ("theirs", conflict.theirs.clone(), style.red_soft),
                        ]
                    };
                    for (label, lines, tint) in sides {
                        ui.allocate_ui_with_layout(
                            vec2(inner_w, columns_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                Frame::new()
                                    .fill(tint)
                                    .stroke(Stroke::new(1.0, style.line))
                                    .corner_radius(style.small_radius)
                                    .inner_margin(Margin::same(0))
                                    .show(ui, |ui| {
                                        ui.set_width(inner_w);
                                        ui.set_min_height(columns_h);
                                        ui.allocate_ui_with_layout(
                                            vec2(inner_w, 26.0),
                                            Layout::left_to_right(Align::Center),
                                            |ui| {
                                                ui.add_space(8.0);
                                                ui.label(
                                                    RichText::new(label)
                                                        .size(10.5)
                                                        .strong()
                                                        .color(style.ink),
                                                );
                                                ui.label(
                                                    RichText::new(format!("{} lines", lines.len()))
                                                        .size(9.5)
                                                        .color(style.muted),
                                                );
                                            },
                                        );
                                        ui.separator();
                                        ScrollArea::vertical()
                                            .id_salt(format!("merge_side_{label}"))
                                            .auto_shrink([false, false])
                                            .max_height(columns_h - 30.0)
                                            .show(ui, |ui| {
                                                if lines.is_empty() {
                                                    ui.add_space(8.0);
                                                    ui.label(
                                                        RichText::new("(none)")
                                                            .monospace()
                                                            .size(10.0)
                                                            .color(style.faint),
                                                    );
                                                }
                                                for line in lines {
                                                    ui.label(
                                                        RichText::new(line)
                                                            .monospace()
                                                            .size(10.5)
                                                            .color(style.body),
                                                    );
                                                }
                                            });
                                    });
                            },
                        );
                        ui.add_space(12.0);
                    }
                });
            });
        });
    });
}

// ---- shared read-only diff card -------------------------------------------

fn draw_readonly_diff(
    ui: &mut Ui,
    diff: Option<&crate::app::DiffState>,
    style: PlaceStyle,
    width: f32,
    height: f32,
    empty_message: &str,
    actions: &mut Vec<UiAction>,
) {
    card_frame(style).show(ui, |ui| {
        ui.set_width(width);
        ui.set_min_height(height);
        let Some(diff) = diff else {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(empty_message).size(12.0).color(style.muted));
            });
            return;
        };
        let (name, _) = display_parts(&diff.path);
        ui.allocate_ui_with_layout(
            vec2(width, 42.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(name)
                        .monospace()
                        .size(11.5)
                        .strong()
                        .color(style.ink),
                );
                if let Some(subtitle) = &diff.subtitle {
                    ui.label(RichText::new(subtitle).size(10.0).color(style.muted));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(format!("+{} −{}", diff.added, diff.deleted))
                            .monospace()
                            .size(10.0)
                            .color(style.muted),
                    );
                });
            },
        );
        ui.allocate_ui_with_layout(
            vec2(width, 32.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.add_space(8.0);
                ui.spacing_mut().button_padding = vec2(6.0, 3.0);
                let target = if diff.model.layout == DiffLayout::Inline {
                    DiffLayout::Split
                } else {
                    DiffLayout::Inline
                };
                if ui
                    .small_button(format!("Layout: {}", target.label()))
                    .clicked()
                {
                    actions.push(UiAction::DiffLayout(target));
                }
                if ui.small_button("Fold").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('f'), KeyModifiers::NONE));
                }
                if ui.small_button("Wrap").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('T'), KeyModifiers::NONE));
                }
                if ui.small_button("< Hunk").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('p'), KeyModifiers::NONE));
                }
                if ui.small_button("Hunk >").clicked() {
                    actions.push(UiAction::Key(KeyCode::Char('n'), KeyModifiers::NONE));
                }
                if ui.small_button("Editor").clicked() {
                    actions.push(UiAction::OpenEditor);
                }
                if ui.small_button("Copy path").clicked() {
                    actions.push(UiAction::Copy(diff.path.clone()));
                }
            },
        );
        ui.separator();
        let patch_h = (height - 82.0).max(50.0);
        let mut clicked = None;
        if diff.model.layout == DiffLayout::Split {
            clicked = draw_diff_split(ui, diff, width, patch_h);
        } else {
            ScrollArea::vertical()
                .id_salt(format!("gui_place_diff_{}", diff.path))
                .auto_shrink([false, false])
                .max_height(patch_h)
                .show(ui, |ui| {
                    clicked = draw_diff_inline(ui, diff, ui.available_width());
                });
        }
        if let Some(row) = clicked {
            actions.push(UiAction::DiffRow(row));
        }
    });
}
