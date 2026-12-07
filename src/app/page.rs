//! The central page: the note header, the editor and preview columns.

use super::*;

impl App {
    pub(super) fn central(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        let t = self.theme.clone();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(t.bg)).show(ui, |ui| {
            if self.view == View::Note && self.open.is_none() || self.view == View::File && self.viewing.is_none() {
                self.go_home();
            }
            match self.view {
                View::Home => {
                    let cx = HomeCtx {
                        vault: &self.vault,
                        theme: &self.theme,
                        opened_at: self.home_opened,
                        bookmarks: self.bookmarks().iter().filter(|b| self.vault.notes.contains_key(*b)).cloned().collect(),
                    };
                    if let Some(a) = home::home_ui(ui, &cx) {
                        match a {
                            HomeAction::Open(rel) => {
                                self.open_note(&rel, true);
                            }
                            HomeAction::NewNote => self.run(ctx, Cmd::NewNote),
                            HomeAction::Daily => self.open_daily(),
                            HomeAction::Find => self.run(ctx, Cmd::Switcher),
                        }
                    }
                }
                View::Graph => {
                    let current = self.open.as_ref().map(|o| o.rel.clone());
                    let canvas = ui.max_rect();
                    if let Some(rel) = self.graph.ui(ui, &self.vault, &self.theme, current.as_deref()) {
                        self.open_note(&rel, true);
                    }
                    // Controls float over the canvas (added after it, so they draw and hit-test on top
                    // and their shadows aren't covered by the canvas background).
                    let bar = Rect::from_min_size(canvas.min + vec2(16.0, 14.0), vec2(canvas.width() - 32.0, 40.0));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::left_to_right(Align::Center)));
                    child.spacing_mut().item_spacing.x = 8.0;
                    let tip = if self.graph.show_orphans { "Hide notes without links" } else { "Show notes without links" };
                    if widgets::toggle_button(&mut child, Icon::File, "Unlinked notes", self.graph.show_orphans, &t).on_hover_text(tip).clicked() {
                        self.graph.show_orphans = !self.graph.show_orphans;
                    }
                    if widgets::button(&mut child, Icon::Focus, "Fit to screen", false, &t).clicked() {
                        self.graph.reset_view();
                    }
                }
                View::Note => {
                    let page = ui.max_rect();
                    self.find_bar_ui(ctx, page);
                    // Fade + slide in when switching notes.
                    let a = ease_out(self.note_switched.elapsed().as_secs_f32() / 0.22);
                    if a < 1.0 {
                        ui.ctx().request_repaint();
                    }
                    ui.multiply_opacity(a);
                    let slide = (1.0 - a) * 12.0;
                    match self.settings.mode {
                        Mode::Edit => self.editor_column(ui, slide),
                        Mode::Read => self.preview_column(ui, slide),
                        Mode::Split => {
                            // Each half gets exactly its rect, clipped to it: anything too wide on one
                            // side can't push the other off the window.
                            let area = ui.available_rect_before_wrap();
                            let mid = area.center().x.round();
                            let halves =
                                [Rect::from_x_y_ranges(area.left()..=mid, area.y_range()), Rect::from_x_y_ranges(mid..=area.right(), area.y_range())];
                            for (i, half) in halves.into_iter().enumerate() {
                                let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("split", i)).max_rect(half));
                                child.set_clip_rect(half.intersect(ui.clip_rect()));
                                if i == 0 {
                                    self.editor_column(&mut child, slide);
                                } else {
                                    self.preview_column(&mut child, slide);
                                }
                            }
                            ui.painter().vline(mid, area.y_range(), egui::Stroke::new(1.0_f32, t.border));
                            ui.allocate_rect(area, Sense::hover());
                        }
                    }
                }
                View::File => self.file_view(ui),
            }
        });
    }

    /// An image opened from the file tree or a link, fitted to the pane.
    fn file_view(&mut self, ui: &mut Ui) {
        let Some(rel) = self.viewing.clone() else { return };
        let t = self.theme.clone();
        let abs = self.vault.abs(&rel);
        let area = ui.available_rect_before_wrap().shrink(24.0);
        ui.allocate_rect(ui.available_rect_before_wrap(), Sense::hover());
        let bytes = std::fs::metadata(&abs).map(|m| m.len()).unwrap_or(0);
        let size = match bytes {
            b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
            b if b >= 1 << 10 => format!("{:.0} KB", b as f64 / 1024.0),
            b => format!("{b} bytes"),
        };
        let footer = Rect::from_min_max(pos2(area.left(), area.bottom() - 32.0), area.max);
        let frame = Rect::from_min_max(area.min, pos2(area.right(), footer.top() - 8.0));
        let mut info = size;
        match self.media.image(ui.ctx(), &abs) {
            crate::media::Img::Loading(_) => {
                egui::Spinner::new().paint_at(ui, Rect::from_center_size(frame.center(), vec2(24.0, 24.0)));
            }
            crate::media::Img::Failed(e) => {
                ui.painter().text(
                    frame.center(),
                    Align2::CENTER_CENTER,
                    format!("Can't show this image: {e}"),
                    egui::FontId::proportional(14.0),
                    t.muted,
                );
            }
            crate::media::Img::Ready(tex, [w, h]) => {
                info = format!("{w} × {h}  ·  {info}");
                // Fit to the pane, but never past the image's own size.
                let (w, h) = (*w as f32, *h as f32);
                let scale = (frame.width() / w).min(frame.height() / h).min(1.0);
                let r = Rect::from_center_size(frame.center(), vec2(w * scale, h * scale));
                ui.painter().image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
        }
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(footer).layout(egui::Layout::left_to_right(Align::Center)));
        bar.label(RichText::new(info).color(t.faint).size(13.0));
        bar.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if widgets::button(ui, Icon::OpenNote, "Open in default app", false, &t).clicked() {
                self.open_vault_file(&rel);
            }
        });
    }

    /// The text column's left padding and width. Margins shrink in narrow panes, so the
    /// column always fits instead of running off the edge.
    pub(super) fn column(&self, ui: &Ui) -> (f32, f32) {
        let full = ui.available_width();
        let margin = (full * 0.06).clamp(10.0, 24.0);
        let mut w = (full - 2.0 * margin).max(40.0);
        if self.settings.readable_width {
            w = w.min(READABLE_WIDTH);
        }
        (((full - w) / 2.0).max(0.0), w)
    }

    /// Above the title while the file changed on disk under unsaved edits: says what happened
    /// and lets the user pick which text to keep. Saving waits until then.
    pub(super) fn conflict_banner(&mut self, ui: &mut Ui, width: f32) {
        let Some(conflict) = self.open.as_ref().and_then(|o| o.conflict) else { return };
        let t = self.theme.clone();
        let (text, mine, theirs) = match conflict {
            Conflict::Changed => {
                ("This note was changed outside Musubi while you had unsaved edits. Saving is paused.", "Keep my version", "Load the file's version")
            }
            Conflict::Deleted => ("This note's file was deleted outside Musubi while you had unsaved edits.", "Save it again", "Discard and close"),
        };
        let mut pick = None;
        egui::Frame::new()
            .fill(with_alpha(t.danger, 0.10))
            .stroke(egui::Stroke::new(1.0_f32, with_alpha(t.danger, 0.45)))
            .corner_radius(8.0)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(width - 24.0);
                ui.label(RichText::new(text).color(t.strong));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if widgets::button(ui, Icon::Edit, mine, true, &t).on_hover_text("Write your text to the file, replacing what's there").clicked()
                    {
                        pick = Some(true);
                    }
                    if widgets::button(ui, Icon::File, theirs, false, &t).on_hover_text("Your unsaved edits are dropped").clicked() {
                        pick = Some(false);
                    }
                });
            });
        ui.add_space(14.0);
        if let Some(keep_mine) = pick {
            self.resolve_conflict(keep_mine);
        }
    }

    pub(super) fn note_header(&mut self, ui: &mut Ui, width: f32) {
        self.conflict_banner(ui, width);
        let t = self.theme.clone();
        let Some(open) = &mut self.open else { return };
        let font = Theme::bold(t.font_size * 2.1);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut open.title)
                .font(font)
                .text_color(t.strong)
                .hint_text("Untitled")
                .frame(egui::Frame::NONE)
                .desired_width(width)
                .id(Id::unique(("title", &open.rel))),
        );
        if self.focus_title {
            self.focus_title = false;
            resp.request_focus();
            if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                let n = open.title.chars().count();
                state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
                state.store(ui.ctx(), resp.id);
            }
        }
        // Accent underline that grows while the title is being edited.
        let fa = anim(ui, resp.id.with("focus"), resp.has_focus());
        if fa > 0.01 {
            let y = resp.rect.bottom() + 2.0;
            ui.painter().hline(resp.rect.left()..=resp.rect.left() + width * fa, y, egui::Stroke::new(2.0_f32, with_alpha(t.accent, fa)));
        }
        let commit = resp.lost_focus();
        let enter = commit && ui.input(|i| i.key_pressed(Key::Enter));

        let rel = open.rel.clone();
        let words = open.words(ui.ctx());
        let note = self.vault.notes.get(&rel);
        let backlinks = self.vault.backlinks(&rel).len();
        ui.add_space(6.0);
        let mut toggle_right = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let meta = |ui: &mut Ui, icon: Icon, text: String| {
                let (r, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                paint_icon(ui.painter(), r, icon, t.faint);
                ui.label(RichText::new(text).size(12.5).color(t.faint));
                ui.add_space(6.0);
            };
            if let Some(n) = note {
                meta(ui, Icon::Clock, format!("Edited {}", relative_time(n.mtime)));
            }
            let minutes = (words as f32 / 220.0).ceil().max(1.0) as usize;
            meta(ui, Icon::Book, format!("{words} words · {minutes} min read"));
            if backlinks > 0 {
                let (r, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                paint_icon(ui.painter(), r, Icon::Link, t.accent);
                let label = if backlinks == 1 { "1 backlink".to_string() } else { format!("{backlinks} backlinks") };
                let bl = ui.add(egui::Label::new(RichText::new(label).size(12.5).color(t.link)).sense(Sense::click()));
                if bl.on_hover_text("Show in right panel").clicked() {
                    toggle_right = true;
                }
            }
        });
        ui.add_space(18.0);

        if toggle_right {
            self.settings.right_open = true;
        }
        if let Some(open) = &self.open
            && (commit || enter)
        {
            let (from, title) = (open.rel.clone(), open.title.clone());
            if title.trim() != stem_of(&from) {
                self.rename(&from, false, &title);
            }
            if enter {
                ui.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
            }
        }
    }

    pub(super) fn editor_column(&mut self, ui: &mut Ui, slide: f32) {
        let (pad, width) = self.column(ui);
        let column = ui.max_rect();
        // Vim's status line takes the bottom strip; the text scrolls above it.
        let bar_h = if self.settings.vim { VIM_BAR_H } else { 0.0 };
        egui::ScrollArea::vertical().id_salt("editor-scroll").auto_shrink(false).max_height(ui.available_height() - bar_h).show(ui, |ui| {
            widgets::drag_autoscroll(ui);
            ui.add_space(if self.focus_mode { 72.0 } else { 36.0 } + slide);
            ui.horizontal_top(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    self.note_header(ui, width);
                    self.editor(ui, width);
                });
            });
        });
        if self.settings.vim {
            let bar = Rect::from_min_max(pos2(column.left(), column.bottom() - bar_h), column.max);
            self.vim_status(ui, bar, pad);
        }
    }

    pub(super) fn preview_column(&mut self, ui: &mut Ui, slide: f32) {
        let (pad, width) = self.column(ui);
        let mut action = None;
        let out = egui::ScrollArea::vertical().id_salt("preview-scroll").auto_shrink(false).show(ui, |ui| {
            widgets::drag_autoscroll(ui);
            ui.add_space(if self.focus_mode { 72.0 } else { 36.0 } + slide);
            ui.horizontal_top(|ui| {
                ui.add_space(pad);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    if self.settings.mode == Mode::Read {
                        self.note_header(ui, width);
                    }
                    let Some(open) = &mut self.open else { return };
                    let rel = open.rel.clone();
                    let doc = open.doc();
                    // Ctrl+A selects the whole rendered note when no text field has the keyboard;
                    // a click, Escape, any other key or another note drops it.
                    let ctx = ui.ctx().clone();
                    let free = ctx.memory(|m| m.focused().is_none());
                    if self.read_select_all.as_deref().is_some_and(|r| r != rel)
                        || ctx.input(|i| {
                            i.pointer.any_pressed()
                                || i.events.iter().any(|e| {
                                    matches!(e, egui::Event::Key { key, pressed: true, modifiers, .. }
                                    if !(modifiers.command && matches!(key, Key::A | Key::C)))
                                })
                        })
                    {
                        self.read_select_all = None;
                    }
                    if free && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                        self.read_select_all = Some(rel.clone());
                        ctx.plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
                    }
                    let selecting = self.read_select_all.is_some();
                    let mut cx = render::Ctx::new(&self.theme, &self.vault, &mut self.media, rel);
                    cx.scroll_to_line = self.scroll_to_line;
                    cx.select_all = selecting.then(String::new);
                    cx.previews = true;
                    // While reading, find walks the rendered matches; in split view the preview
                    // only highlights them, and the editor side walks the source.
                    let reading = self.settings.mode == Mode::Read;
                    cx.find = self.find.as_ref().and_then(|f| {
                        let re = find_regex(&f.query, f.case)?;
                        Some(render::Find { re, current: if reading { f.current } else { usize::MAX }, count: 0, reveal: reading && f.reveal })
                    });
                    render::render_doc(ui, doc, &mut cx);
                    if let (Some(f), Some(rf)) = (&mut self.find, &cx.find)
                        && reading
                    {
                        f.read_count = rf.count;
                        f.reveal = rf.reveal && rf.count > 0;
                    }
                    if let Some(h) = cx.hover_link.take() {
                        self.link_hover = Some(h);
                    }
                    if let Some(text) = cx.select_all.take()
                        && ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)))
                    {
                        ctx.copy_text(text);
                    }
                    self.scroll_to_line = cx.scroll_to_line;
                    action = cx.action;
                    ui.add_space(ui.available_height().max(120.0));
                });
            });
        });
        self.page_scroll = (out.state.clamped_offset().y, out.content_size.y);

        match action {
            Some(Action::Open(t)) => self.handle_link(t),
            Some(Action::OpenInTab(t)) => {
                if matches!(t, LinkTarget::Wiki(_)) {
                    self.new_tab(None);
                }
                self.handle_link(t);
            }
            Some(Action::OpenFile(rel)) => self.open_vault_file(&rel),
            Some(Action::ToggleTask(range)) => {
                if let Some(o) = &mut self.open
                    && let Some(cur) = o.buffer.get(range.clone())
                {
                    let new = if cur.contains(' ') { "[x]" } else { "[ ]" };
                    o.buffer.replace_range(range, new);
                    o.edited();
                }
            }
            Some(Action::SetProp(key, value)) => self.edit_props(|src| crate::props::set(src, &key, &value)),
            Some(Action::RemoveProp(key)) => self.edit_props(|src| crate::props::remove(src, &key)),
            Some(Action::RenameProp(from, to)) => self.edit_props(|src| crate::props::rename(src, &from, &to)),
            None => {}
        }
    }
}
