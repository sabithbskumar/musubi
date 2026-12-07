//! Find and replace in the open note.

use super::*;

/// Find (and replace) in the open note.
pub(super) struct FindBar {
    pub(super) query: String,
    pub(super) replace: String,
    pub(super) replacing: bool,
    pub(super) case: bool,
    pub(super) current: usize,
    /// Scroll the current match into view on the next frame.
    pub(super) reveal: bool,
    pub(super) focus: bool,
    /// Matches in the rendered note last frame, while reading.
    pub(super) read_count: usize,
}

/// The find query as a regex: literal text, case-insensitive unless asked otherwise.
pub(super) fn find_regex(query: &str, case: bool) -> Option<regex::Regex> {
    if query.is_empty() {
        return None;
    }
    regex::RegexBuilder::new(&regex::escape(query)).case_insensitive(!case).build().ok()
}

/// Byte ranges of the matches in `text`, turned into char ranges (what the editor's galley uses).
pub(super) fn char_ranges(text: &str, re: &regex::Regex) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut ci, mut bi) = (0usize, 0usize);
    for m in re.find_iter(text) {
        if m.as_str().is_empty() {
            continue;
        }
        ci += text[bi..m.start()].chars().count();
        let len = m.as_str().chars().count();
        out.push((ci, ci + len));
        ci += len;
        bi = m.end();
    }
    out
}

impl App {
    pub(super) fn open_find(&mut self, ctx: &egui::Context, replace: bool) {
        // Only on a note that's showing: on Home the last note is loaded but not shown, and
        // Ctrl+F there shouldn't bring it up.
        if self.open.is_none() || self.view != View::Note {
            return;
        }
        if replace && self.settings.mode == Mode::Read {
            self.settings.mode = Mode::Edit;
        }
        // Start from the editor's selection when it's a short, single-line piece of text.
        let selected = self.open.as_ref().and_then(|o| {
            let r = egui::TextEdit::load_state(ctx, Id::unique(EDITOR_ID))?.cursor.char_range()?;
            let [a, b] = r.sorted_cursors();
            let text: String = o.buffer.chars().skip(a.index.0).take(b.index.0 - a.index.0).collect();
            (!text.is_empty() && !text.contains('\n') && text.chars().count() <= 80).then_some(text)
        });
        let f = self.find.get_or_insert_with(|| FindBar {
            query: String::new(),
            replace: String::new(),
            replacing: false,
            case: false,
            current: 0,
            reveal: true,
            focus: true,
            read_count: 0,
        });
        f.replacing |= replace;
        f.focus = true;
        if let Some(q) = selected {
            f.query = q;
        }
        let first = self.first_match_after_cursor();
        if let Some(f) = &mut self.find {
            f.current = first;
            f.reveal = true;
        }
    }

    /// Index of the first source match at or after the editor's caret.
    pub(super) fn first_match_after_cursor(&self) -> usize {
        let (Some(f), Some(o)) = (&self.find, &self.open) else { return 0 };
        if self.settings.mode == Mode::Read {
            return 0;
        }
        let Some(re) = find_regex(&f.query, f.case) else { return 0 };
        let ms = char_ranges(&o.buffer, &re);
        ms.iter().position(|(a, _)| *a >= self.editor_cursor).unwrap_or(0)
    }

    /// The floating find bar in the page's top-right corner.
    pub(super) fn find_bar_ui(&mut self, ctx: &egui::Context, page: Rect) {
        let Some(mut f) = self.find.take() else { return };
        let Some(open) = &mut self.open else { return };
        if self.view != View::Note {
            self.find = Some(f);
            return;
        }
        let t = self.theme.clone();
        let reading = self.settings.mode == Mode::Read;
        let re = find_regex(&f.query, f.case);
        let matches: Vec<(usize, usize)> = match (&re, reading) {
            (Some(re), false) => char_ranges(&open.buffer, re),
            _ => vec![],
        };
        let total = if reading { f.read_count } else { matches.len() };
        if f.current >= total {
            f.current = 0;
        }
        let mut close = false;
        let mut step: i32 = 0;
        let mut replace_one = false;
        let mut replace_all = false;
        let mut query_changed = false;
        let w = 380.0_f32.min(page.width() - 24.0).max(200.0);
        let pos = pos2(page.right() - w - 18.0, page.top() + 10.0);
        let resp = egui::Area::new(Id::unique("find-bar")).order(egui::Order::Foreground).fixed_pos(pos).show(ctx, |ui| {
            egui::Frame::new()
                .fill(t.card)
                .stroke(egui::Stroke::new(1.0_f32, t.border))
                .corner_radius(R_LG)
                .shadow(egui::Shadow { offset: [0, 6], blur: 20, spread: 0, color: t.shadow })
                .inner_margin(egui::Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width(w - 16.0);
                    ui.spacing_mut().item_spacing = vec2(2.0, 6.0);
                    ui.horizontal(|ui| {
                        let field_w = ui.available_width() - 4.0 * 30.0 - 76.0;
                        let q = widgets::edit(
                            ui,
                            egui::TextEdit::singleline(&mut f.query).id(Id::unique("find-input")).hint_text("Find in note").desired_width(field_w),
                            egui::Margin::symmetric(6, 4),
                            &t,
                        );
                        if std::mem::take(&mut f.focus) {
                            q.request_focus();
                            if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), q.id) {
                                let n = f.query.chars().count();
                                st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(n))));
                                st.store(ui.ctx(), q.id);
                            }
                        }
                        query_changed = q.changed();
                        if q.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                            close = true;
                        }
                        if q.has_focus() || q.lost_focus() {
                            let (enter, shift) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift));
                            if enter {
                                step = if shift { -1 } else { 1 };
                                q.request_focus();
                            }
                        }
                        let count = match (f.query.is_empty(), total) {
                            (true, _) => String::new(),
                            (false, 0) => "No results".to_string(),
                            (false, n) => format!("{} of {n}", f.current + 1),
                        };
                        let color = if !f.query.is_empty() && total == 0 { t.danger } else { t.muted };
                        ui.add_sized([72.0, 24.0], egui::Label::new(RichText::new(count).size(12.5).color(color)));
                        if icon_button(ui, Icon::Format, "Match case", f.case, &t).clicked() {
                            f.case = !f.case;
                            query_changed = true;
                        }
                        ui.add_enabled_ui(total > 0, |ui| {
                            if icon_button(ui, Icon::ArrowUp, "Previous match  (Shift+Enter)", false, &t).clicked() {
                                step = -1;
                            }
                            if icon_button(ui, Icon::ArrowDown, "Next match  (Enter)", false, &t).clicked() {
                                step = 1;
                            }
                        });
                        if icon_button(ui, Icon::Close, "Close  (Esc)", false, &t).clicked() {
                            close = true;
                        }
                    });
                    if f.replacing && !reading {
                        ui.horizontal(|ui| {
                            let field_w = ui.available_width() - 150.0;
                            let r = widgets::edit(
                                ui,
                                egui::TextEdit::singleline(&mut f.replace)
                                    .id(Id::unique("replace-input"))
                                    .hint_text("Replace with")
                                    .desired_width(field_w),
                                egui::Margin::symmetric(6, 4),
                                &t,
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                replace_one = true;
                                r.request_focus();
                            }
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                                close = true;
                            }
                            ui.add_enabled_ui(total > 0, |ui| {
                                let b = |label| egui::Button::new(RichText::new(label).size(13.0)).corner_radius(R_SM).min_size(vec2(0.0, 26.0));
                                if ui.add(b("Replace")).on_hover_text("Replace this match  (Enter)").clicked() {
                                    replace_one = true;
                                }
                                if ui.add(b("All")).on_hover_text("Replace every match").clicked() {
                                    replace_all = true;
                                }
                            });
                        });
                    }
                });
        });
        let in_bar = ctx.memory(|m| m.focused()).is_some_and(|id| id == Id::unique("find-input") || id == Id::unique("replace-input"));
        if (in_bar || resp.response.contains_pointer()) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            close = true;
        }

        if query_changed {
            self.find = Some(f);
            let first = self.first_match_after_cursor();
            f = self.find.take().unwrap();
            f.current = first;
            f.reveal = true;
        }
        let Some(open) = &mut self.open else { return };
        if step != 0 && total > 0 {
            f.current = (f.current as i64 + step as i64).rem_euclid(total as i64) as usize;
            f.reveal = true;
        }
        if replace_one && let Some(&(a, b)) = matches.get(f.current) {
            let (ba, bb) = (char_to_byte(&open.buffer, a), char_to_byte(&open.buffer, b));
            open.buffer.replace_range(ba..bb, &f.replace);
            open.edited();
            // The next match now has this one's index; wrap at the end.
            if f.current + 1 >= matches.len() {
                f.current = 0;
            }
            f.reveal = true;
        }
        if replace_all && let Some(re) = &re {
            let n = matches.len();
            open.buffer = re.replace_all(&open.buffer, regex::NoExpand(&f.replace)).into_owned();
            open.edited();
            self.toast(format!("Replaced {n} match{}", if n == 1 { "" } else { "es" }));
        }
        if close {
            // Leave the current match selected in the editor, as text editors do.
            if !reading && let Some(&(a, b)) = matches.get(f.current) {
                let id = Id::unique(EDITOR_ID);
                let mut st = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
                let r = CCursorRange::two(CCursor::new(a), CCursor::new(b));
                st.cursor.set_char_range(Some(r));
                st.store(ctx, id);
                ctx.memory_mut(|m| m.request_focus(id));
                if self.settings.vim {
                    self.vim_set = Some(r);
                }
            } else if !reading {
                ctx.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
            }
            return;
        }
        self.find = Some(f);
    }
}
