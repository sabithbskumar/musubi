//! The pop-up pickers (quick switcher, templates) and dialogs.

use super::*;

pub(super) struct TemplatePicker {
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) results: Vec<String>,
    /// Make a new note from the template instead of inserting it into the open one.
    pub(super) new_note: bool,
}

pub(super) struct Switcher {
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) results: Vec<String>,
}

pub(super) enum Dialog {
    Rename { from: String, folder: bool, input: String },
    NewFolder { parent: String, input: String },
    Delete { items: Vec<Item> },
    Attach { input: String },
    OpenVault { input: String },
}

impl App {
    pub(super) fn open_switcher(&mut self) {
        let results = self.switcher_results("");
        self.switcher = Some(Switcher { query: String::new(), selected: 0, results });
        self.palette = None;
    }

    pub(super) fn switcher_results(&self, query: &str) -> Vec<String> {
        if query.is_empty() {
            let mut out: Vec<String> = self.history.iter().rev().cloned().collect();
            out.dedup();
            let mut by_recent: Vec<_> = self.vault.notes.values().collect();
            by_recent.sort_by_key(|n| std::cmp::Reverse(n.mtime));
            for n in by_recent {
                if out.len() >= 50 {
                    break;
                }
                if !out.contains(&n.rel) {
                    out.push(n.rel.clone());
                }
            }
            return out;
        }
        let mut scored: Vec<(i32, &String)> = self
            .vault
            .notes
            .keys()
            .filter_map(|rel| {
                let name = stem_of(rel);
                let s = fuzzy::score(query, name).map(|s| s + 30).max(fuzzy::score(query, rel.trim_end_matches(".md")))?;
                Some((s, rel))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
        scored.into_iter().take(50).map(|(_, r)| r.clone()).collect()
    }

    // ---------- chrome: ribbon, toolbar, status ----------

    /// Shared look for the quick switcher and the command palette. Returns (inner, clicked_outside).
    pub(super) fn picker_frame<R>(&self, ctx: &egui::Context, id: &str, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
        let t = &self.theme;
        let screen = ctx.content_rect();
        let width = (screen.width() * 0.4).clamp(420.0, 560.0);
        let opened = ctx.animate_bool_with_time(Id::unique((id, "open")), true, 0.15);
        egui::Area::new(Id::unique((id, "scrim"))).fixed_pos(screen.min).order(egui::Order::Middle).interactable(false).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, with_alpha(Color32::BLACK, if t.dark { 0.45 } else { 0.18 } * opened));
        });
        let pos = pos2(screen.center().x - width / 2.0, screen.top() + screen.height() * 0.14 - (1.0 - opened) * 12.0);
        let r = egui::Area::new(Id::unique((id, "area"))).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.set_opacity(opened);
            egui::Frame::new()
                .fill(t.card)
                .corner_radius(R_LG)
                .stroke(egui::Stroke::new(1.0_f32, t.border))
                .shadow(egui::Shadow { offset: [0, 18], blur: 48, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.5 } else { 0.18 }) })
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.set_width(width);
                    add(ui)
                })
                .inner
        });
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed()) && !r.response.contains_pointer();
        if opened < 1.0 {
            ctx.request_repaint();
        }
        (r.inner, clicked_outside)
    }

    pub(super) fn picker_input(ui: &mut Ui, t: &Theme, icon: Icon, query: &mut String, hint: &str) -> egui::Response {
        let r = widgets::row(ui, 42.0, |ui| {
            ui.add_space(6.0);
            let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
            paint_icon(ui.painter(), r, icon, t.accent);
            ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text(hint)
                    .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 0)))
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::proportional(17.0)),
            )
        });
        r.request_focus();
        ui.add_space(4.0);
        let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(sep, 0.0, t.border);
        ui.add_space(6.0);
        r
    }

    pub(super) fn picker_row(ui: &mut Ui, t: &Theme, id: Id, icon: Icon, title: &str, detail: &str, selected: bool) -> egui::Response {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
        let a = anim(ui, id.with("sel"), selected);
        let h = anim(ui, id.with("h"), resp.hovered());
        let p = ui.painter();
        p.rect_filled(rect, R_SM as f32, with_alpha(t.accent, 0.2 * a + 0.08 * h));
        if a > 0.01 {
            p.rect_filled(Rect::from_min_size(pos2(rect.left(), rect.center().y - 8.0 * a), vec2(3.0, 16.0 * a)), 2.0, t.accent);
        }
        paint_icon(
            p,
            Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(16.0, 16.0)),
            icon,
            mix(t.faint, t.accent, a.max(h * 0.6)),
        );
        p.text(pos2(rect.left() + 38.0, rect.center().y), Align2::LEFT_CENTER, title, egui::FontId::proportional(14.5), mix(t.text, t.strong, a));
        if !detail.is_empty() {
            p.text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, detail, egui::FontId::proportional(12.0), t.faint);
        }
        resp
    }

    pub(super) fn picker_keys(ctx: &egui::Context) -> (bool, bool, bool, bool, bool) {
        ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::SHIFT, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        })
    }

    pub(super) fn switcher_ui(&mut self, ctx: &egui::Context) {
        if self.switcher.is_none() {
            ctx.animate_bool_with_time(Id::unique(("switcher", "open")), false, 0.0);
            return;
        }
        let in_tab = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Enter));
        let (up, down, enter, shift_enter, esc) = Self::picker_keys(ctx);
        let enter = enter || in_tab;
        let t = self.theme.clone();
        let mut sw = self.switcher.take().unwrap();
        let n = sw.results.len();
        if down && n > 0 {
            sw.selected = (sw.selected + 1) % n;
        }
        if up && n > 0 {
            sw.selected = (sw.selected + n - 1) % n;
        }
        let mut open_rel: Option<String> = None;
        let max_h = ctx.content_rect().height() * 0.5;
        let (_, outside) = self.picker_frame(ctx, "switcher", |ui| {
            if Self::picker_input(ui, &t, Icon::Search, &mut sw.query, "Find or create a note…").changed() {
                // Filter before drawing, so the list never lags one keystroke behind.
                sw.results = self.switcher_results(&sw.query);
                sw.selected = 0;
                ui.ctx().request_repaint();
            }
            if sw.results.is_empty() && !sw.query.trim().is_empty() {
                ui.label(RichText::new(format!("No notes match. Press Enter to create “{}”", sw.query.trim())).color(t.muted));
            }
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, rel) in sw.results.iter().enumerate() {
                    let selected = i == sw.selected;
                    let resp = Self::picker_row(ui, &t, Id::unique(("sw", i)), Icon::File, stem_of(rel), parent_of(rel), selected);
                    if selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        open_rel = Some(rel.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new(format!(
                    "{}{} navigate  ·  Enter open  ·  Ctrl+Enter new tab  ·  Shift+Enter create  ·  Esc",
                    egui_phosphor::regular::ARROW_UP,
                    egui_phosphor::regular::ARROW_DOWN
                ))
                .size(11.5)
                .color(t.faint),
            );
        });
        let mut create = None;
        if enter && open_rel.is_none() {
            match sw.results.get(sw.selected) {
                Some(r) => open_rel = Some(r.clone()),
                None if !sw.query.trim().is_empty() => create = Some(sw.query.trim().to_string()),
                None => {}
            }
        }
        if shift_enter && !sw.query.trim().is_empty() {
            create = Some(sw.query.trim().to_string());
        }
        if in_tab && (open_rel.is_some() || create.is_some()) {
            self.new_tab(None);
        }
        if let Some(r) = open_rel {
            self.open_note(&r, true);
        } else if let Some(name) = create {
            self.open_or_create(&name);
        } else if !(esc || outside) {
            self.switcher = Some(sw);
        }
    }

    /// Notes in the templates folder whose name matches `query`, best first.
    pub(super) fn template_results(&self, query: &str) -> Vec<String> {
        let folder = self.settings.templates_folder.trim().trim_matches('/').to_lowercase();
        if folder.is_empty() {
            return vec![];
        }
        let prefix = format!("{folder}/");
        let mut scored: Vec<(i32, &String)> = self
            .vault
            .notes
            .keys()
            .filter(|r| r.to_lowercase().starts_with(&prefix))
            .filter_map(|r| fuzzy::score(query, stem_of(r)).map(|s| (s, r)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| natural_cmp(a.1, b.1)));
        scored.into_iter().map(|(_, r)| r.clone()).collect()
    }

    pub(super) fn template_ui(&mut self, ctx: &egui::Context) {
        if self.template_picker.is_none() {
            ctx.animate_bool_with_time(Id::unique(("templates", "open")), false, 0.0);
            return;
        }
        let (up, down, enter, _, esc) = Self::picker_keys(ctx);
        let t = self.theme.clone();
        let mut tp = self.template_picker.take().unwrap();
        let n = tp.results.len();
        if down && n > 0 {
            tp.selected = (tp.selected + 1) % n;
        }
        if up && n > 0 {
            tp.selected = (tp.selected + n - 1) % n;
        }
        let mut pick: Option<String> = None;
        let max_h = ctx.content_rect().height() * 0.5;
        let folder = self.settings.templates_folder.trim().to_string();
        let hint = if tp.new_note { "New note from template…" } else { "Insert template…" };
        let (_, outside) = self.picker_frame(ctx, "templates", |ui| {
            if Self::picker_input(ui, &t, Icon::Insert, &mut tp.query, hint).changed() {
                tp.results = self.template_results(&tp.query);
                tp.selected = 0;
                ui.ctx().request_repaint();
            }
            if tp.results.is_empty() {
                let msg = if tp.query.is_empty() {
                    format!("No templates yet. Notes you put in the “{folder}” folder show up here; the folder can be changed in Settings → Vault.")
                } else {
                    "No templates match.".to_string()
                };
                ui.add(egui::Label::new(RichText::new(msg).color(t.muted)).wrap());
            }
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, rel) in tp.results.iter().enumerate() {
                    let selected = i == tp.selected;
                    let first =
                        self.vault.notes.get(rel).and_then(|n| n.content.lines().find(|l| !l.trim().is_empty() && l.trim() != "---")).unwrap_or("");
                    let detail: String = first.chars().take(48).collect();
                    let resp = Self::picker_row(ui, &t, Id::unique(("tpl", i)), Icon::File, stem_of(rel), &detail, selected);
                    if selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        pick = Some(rel.clone());
                    }
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new("{{title}}, {{date}} and {{time}} are filled in  ·  Enter choose  ·  Esc close").size(11.5).color(t.faint));
        });
        if enter && pick.is_none() {
            pick = tp.results.get(tp.selected).cloned();
        }
        match pick {
            Some(rel) => self.apply_template(&rel, tp.new_note),
            None if !(esc || outside) => self.template_picker = Some(tp),
            None => {}
        }
    }

    pub(super) fn apply_template(&mut self, tpl_rel: &str, new_note: bool) {
        let Some(tpl) = self.vault.notes.get(tpl_rel).map(|n| n.content.clone()) else { return };
        let now = crate::templates::now();
        if new_note || self.open.is_none() {
            let folder = self.current_folder();
            let rel = self.vault.unique_path(&folder, "Untitled");
            let text = crate::templates::expand(&tpl, stem_of(&rel), &now);
            match self.vault.create_note(&rel, &text) {
                Ok(()) => {
                    self.open_note(&rel, true);
                    if self.settings.mode == Mode::Read {
                        self.settings.mode = Mode::Edit;
                    }
                    self.focus_title = true;
                }
                Err(e) => self.toast_error(format!("Could not create note: {e}")),
            }
            return;
        }
        let title = self.open.as_ref().map(|o| stem_of(&o.rel).to_string()).unwrap_or_default();
        self.pending_insert = Some(crate::templates::expand(&tpl, &title, &now));
        if self.settings.mode == Mode::Read {
            self.settings.mode = Mode::Edit;
        }
        self.show_note_view();
    }

    pub(super) fn dialog_ui(&mut self, ctx: &egui::Context) {
        let renaming_file = matches!(&self.dialog, Some(Dialog::Rename { from, folder: false, .. }) if self.vault.files.contains(from));
        let Some(dialog) = &mut self.dialog else { return };
        let t = self.theme.clone();
        let mut confirm = false;
        let mut cancel = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        egui::Modal::new(Id::unique("dialog"))
            .frame(egui::Frame::new().fill(t.card).corner_radius(R_LG).inner_margin(20.0).stroke(egui::Stroke::new(1.0_f32, t.border)))
            .show(ctx, |ui| {
                ui.set_width(400.0);
                let (icon, title, input): (Icon, String, Option<&mut String>) = match dialog {
                    Dialog::Rename { from, folder, input } => (
                        Icon::Edit,
                        format!(
                            "Rename {} “{}”",
                            if *folder {
                                "folder"
                            } else if renaming_file {
                                "file"
                            } else {
                                "note"
                            },
                            if renaming_file { from.rsplit('/').next().unwrap_or(from) } else { stem_of(from) }
                        ),
                        Some(input),
                    ),
                    Dialog::NewFolder { parent, input } => {
                        (Icon::FolderPlus, if parent.is_empty() { "New folder".into() } else { format!("New folder in {parent}") }, Some(input))
                    }
                    Dialog::Delete { items } => (
                        Icon::Trash,
                        match items.as_slice() {
                            [(rel, true)] => format!("Move folder “{rel}” and everything in it to the trash?"),
                            [(rel, false)] => format!("Move “{}” to the trash?", stem_of(rel)),
                            _ => format!("Move {} items to the trash?", items.len()),
                        },
                        None,
                    ),
                    Dialog::OpenVault { input } => (Icon::Folder, "Open a vault folder".into(), Some(input)),
                    Dialog::Attach { input } => (Icon::Image, "Insert a file (copied into the attachment folder)".into(), Some(input)),
                };
                let is_delete = input.is_none();
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                    let c = if is_delete { t.danger } else { t.accent };
                    ui.painter().circle_filled(r.center(), 16.0, with_alpha(c, 0.15));
                    paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(17.0, 17.0)), icon, c);
                    ui.label(RichText::new(title).font(Theme::bold(15.5)).color(t.strong));
                });
                ui.add_space(12.0);
                if let Some(input) = input {
                    let r = widgets::edit(ui, egui::TextEdit::singleline(input).desired_width(f32::INFINITY), egui::Margin::symmetric(8, 6), &t);
                    r.request_focus();
                } else {
                    if let Dialog::Delete { items } = dialog
                        && items.len() > 1
                    {
                        // Name what is about to go, so a stray Shift-click doesn't cost anything.
                        let shown: Vec<String> =
                            items.iter().take(6).map(|(rel, folder)| if *folder { format!("{rel}/") } else { stem_of(rel).to_string() }).collect();
                        let more = if items.len() > 6 { format!(" and {} more", items.len() - 6) } else { String::new() };
                        ui.label(RichText::new(format!("{}{more}", shown.join(", "))).color(t.text));
                        ui.add_space(4.0);
                    }
                    ui.label(RichText::new("It goes to the trash, so you can restore it from there.").color(t.muted));
                }
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let label = match dialog {
                        Dialog::Delete { .. } => "Move to trash",
                        Dialog::Rename { .. } => "Rename",
                        Dialog::NewFolder { .. } => "Create folder",
                        Dialog::OpenVault { .. } => "Open vault",
                        Dialog::Attach { .. } => "Insert",
                    };
                    let fill = if is_delete { t.danger } else { t.accent_solid };
                    let primary =
                        egui::Button::new(RichText::new(label).color(t.on_accent)).fill(fill).corner_radius(R_MD).min_size(vec2(90.0, 36.0));
                    if ui.add(primary).clicked() {
                        confirm = true;
                    }
                    if ui.add(egui::Button::new("Cancel").corner_radius(R_MD).min_size(vec2(80.0, 36.0))).clicked() {
                        cancel = true;
                    }
                });
            });
        if enter {
            confirm = true;
        }
        if cancel {
            self.dialog = None;
            return;
        }
        if !confirm {
            return;
        }
        match self.dialog.take().unwrap() {
            Dialog::Rename { from, folder, input } => self.rename(&from, folder, &input),
            Dialog::NewFolder { parent, input } => {
                let name = input.trim();
                // (A `/` makes folders inside folders: each name between is checked.)
                if let Some(why) = name.split('/').filter(|p| !p.is_empty()).find_map(super::notes::bad_name) {
                    self.toast_error(why);
                } else if !name.is_empty() {
                    let rel = if parent.is_empty() { name.to_string() } else { format!("{parent}/{name}") };
                    match self.vault.create_folder(&rel) {
                        Ok(()) => {
                            self.reveal = Some(format!("{rel}/"));
                            self.toast(format!("Created folder “{name}”"));
                        }
                        Err(e) => self.toast_error(format!("Could not create folder: {e}")),
                    }
                }
            }
            Dialog::Delete { items } => {
                let n = items.len();
                let mut went = 0;
                for (rel, folder) in &items {
                    // Skip what an earlier folder delete already removed.
                    if items.iter().any(|(o, f)| *f && o != rel && rel.starts_with(&format!("{o}/"))) {
                        continue;
                    }
                    went += usize::from(self.delete(rel, *folder, n == 1));
                }
                // Each one that didn't go has said why in its own toast.
                if n > 1 && went > 0 {
                    let s = if went == 1 { "" } else { "s" };
                    self.toast(format!("Moved {went} item{s} to the trash"));
                }
                self.marked.clear();
            }
            Dialog::OpenVault { input } => {
                let path = PathBuf::from(shellexpand_home(input.trim()));
                self.load_vault(ctx, path);
            }
            Dialog::Attach { input } => {
                let path = PathBuf::from(shellexpand_home(input.trim()));
                match self.attach_file(ctx, &path) {
                    Ok(link) => self.insert_links(&[link]),
                    Err(e) => self.toast_error(format!("Could not add {}: {e}", path.display())),
                }
            }
        }
    }
}
