//! The text editor: input, vim, completion.

use super::*;

pub(super) struct Complete {
    /// Byte offset where the link query starts (just after "[[").
    pub(super) start: usize,
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) pos: egui::Pos2,
    pub(super) matches: Vec<String>,
}

/// Case-insensitive "natural" ordering: "Note 2" < "Note 10".
/// Turns an egui key press into a vim key; letters arrive as text instead, unless Ctrl is held.
pub(super) fn vim_key(key: Key, m: Modifiers) -> Option<vim::Key> {
    use vim::Key as V;
    if m.ctrl || m.command {
        let c = match key {
            Key::OpenBracket => '[',
            k => {
                let name = k.name();
                let mut it = name.chars();
                match (it.next(), it.next()) {
                    (Some(c), None) => c.to_ascii_lowercase(),
                    _ => return None,
                }
            }
        };
        return Some(V::Ctrl(c));
    }
    Some(match key {
        Key::Escape => V::Esc,
        Key::Enter => V::Enter,
        Key::Backspace => V::Backspace,
        Key::Delete => V::Delete,
        Key::Tab => V::Tab,
        Key::ArrowLeft => V::Left,
        Key::ArrowRight => V::Right,
        Key::ArrowUp => V::Up,
        Key::ArrowDown => V::Down,
        Key::Home => V::Home,
        Key::End => V::End,
        _ => return None,
    })
}

pub(super) fn char_to_byte(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map(|(b, _)| b).unwrap_or(s.len())
}

impl App {
    /// Vim's status line along the bottom of the editor: the mode, then what's been typed,
    /// the command line or a message, and on the right the recording macro and the cursor position.
    pub(super) fn vim_status(&self, ui: &Ui, bar: Rect, pad: f32) {
        let t = &self.theme;
        let v = &self.vim;
        let focused = ui.memory(|m| m.has_focus(Id::unique(EDITOR_ID)));
        let tone = match v.mode {
            vim::Mode::Normal => t.accent,
            vim::Mode::Insert => Accent::Forest.color(),
            vim::Mode::Visual | vim::Mode::VisualLine => Accent::Ember.color(),
            vim::Mode::Replace => Accent::Rose.color(),
        };
        let p = ui.painter_at(bar);
        p.rect_filled(bar, 0.0, t.panel);
        p.hline(bar.x_range(), bar.top() + 0.5, egui::Stroke::new(1.0_f32, t.border));
        let mono = egui::FontId::monospace(12.0);
        let cy = bar.center().y;
        // Every color is pushed toward the text color until it reads at 4.5:1 on the bar (WCAG AA).
        let readable = |c: Color32| crate::theme::ensure_contrast(c, t.panel, t.strong, 4.5);
        let muted = readable(t.muted);

        // The mode, as colored text: full color while the editor has focus, muted when it doesn't.
        let mode_color = if focused { readable(tone) } else { muted };
        let label = p.layout_no_wrap(v.mode.label().to_string(), Theme::bold(11.5), mode_color);
        let left = bar.left() + (pad - 4.0).clamp(8.0, 40.0);
        let block = Rect::from_min_size(pos2(left, cy - label.size().y / 2.0), label.size());
        p.galley(block.min, label, mode_color);

        // Right side: recording, then line and column.
        let mut right = bar.right() - (pad - 4.0).clamp(8.0, 40.0);
        if let Some(open) = &self.open {
            let before: String = open.buffer.chars().take(v.cursor).collect();
            let line = before.matches('\n').count() + 1;
            let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
            let lines = open.buffer.matches('\n').count() + 1;
            let g = p.layout_no_wrap(format!("{line}:{col}  {}%", line * 100 / lines), mono.clone(), muted);
            right -= g.size().x;
            p.galley(pos2(right, cy - g.size().y / 2.0), g, muted);
            right -= 16.0;
        }
        if let Some(r) = v.recording() {
            let rose = readable(Accent::Rose.color());
            let g = p.layout_no_wrap(format!("recording @{r}"), mono.clone(), rose);
            right -= g.size().x;
            p.galley(pos2(right, cy - g.size().y / 2.0), g, rose);
            p.circle_filled(pos2(right - 8.0, cy), 3.5, rose);
            right -= 24.0;
        }

        // Middle: the command line, a message, or the half-typed command.
        let (text, color) = if let Some((k, line)) = &v.cmdline {
            (format!("{k}{line}"), t.strong)
        } else if let Some((m, err)) = &v.message {
            (m.clone(), if *err { readable(t.danger) } else { muted })
        } else {
            (v.pending_text(), muted)
        };
        let color = readable(color);
        if !text.is_empty() {
            let x = block.right() + 14.0;
            let g = p.layout_no_wrap(text, mono, color);
            let end = x + g.size().x;
            p.with_clip_rect(Rect::from_min_max(pos2(x, bar.top()), pos2(right, bar.bottom()))).galley(pos2(x, cy - g.size().y / 2.0), g, color);
            if v.cmdline.is_some() {
                p.rect_filled(Rect::from_min_size(pos2(end + 1.0, cy - 7.0), vec2(7.0, 14.0)), 1.0, with_alpha(t.accent, 0.7));
            }
        }
    }

    pub(super) fn edit_props(&mut self, f: impl FnOnce(&str) -> String) {
        if let Some(o) = &mut self.open {
            let new = f(&o.buffer);
            if new != o.buffer {
                o.buffer = new;
                o.edited();
            }
        }
    }

    pub(super) fn editor(&mut self, ui: &mut Ui, width: f32) {
        let ctx = ui.ctx().clone();
        let id = Id::unique(EDITOR_ID);
        let vim_on = self.settings.vim;
        let vim_insert = vim_on && self.vim.mode == vim::Mode::Insert;

        // --- Keys consumed before the TextEdit sees them ---
        let mut accept: Option<usize> = self.complete_click.take();
        let mut dismiss = false;
        if let Some(c) = &mut self.complete {
            let n = c.matches.len();
            ctx.input_mut(|i| {
                if n > 0 {
                    if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                        c.selected = (c.selected + 1) % n;
                    }
                    if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                        c.selected = (c.selected + n - 1) % n;
                    }
                    if i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab) {
                        accept = Some(c.selected);
                    }
                }
                // In vim, Esc also leaves insert mode, as it would without the list: leave the key
                // for vim instead of taking it.
                let esc = if vim_insert { i.key_pressed(Key::Escape) } else { i.consume_key(Modifiers::NONE, Key::Escape) };
                if esc {
                    accept = None;
                    dismiss = true;
                }
            });
        }
        if dismiss {
            self.complete_dismissed = self.complete.take().map(|c| c.start);
        }
        let focused = ctx.memory(|m| m.has_focus(id));
        // In vim's normal and visual modes every key is a command, so typing shortcuts are off.
        let typing = !vim_on || self.vim.mode == vim::Mode::Insert;
        let menu_action = self.edit_action.take();
        let insert = self.pending_insert.take();
        let shortcut_wrap = if focused && typing {
            ctx.input_mut(|i| {
                if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::B)) {
                    Some("**")
                } else if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::I)) {
                    Some("*")
                } else if i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::K)) {
                    Some("[[")
                } else {
                    None
                }
            })
        } else {
            None
        };

        let Some(open) = &mut self.open else { return };
        // Shortcuts only apply while typing; menu actions return focus to the editor.
        let wrap = match menu_action {
            Some(EditAction::Wrap(m)) => Some(m),
            _ => shortcut_wrap,
        };
        if menu_action.is_some() {
            ctx.memory_mut(|m| m.request_focus(id));
        }
        if let Some(action) = menu_action
            && !matches!(action, EditAction::Wrap(_))
        {
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            let range = state.cursor.char_range().unwrap_or_default();
            let [a, b] = range.sorted_cursors();
            let (ba, bb) = (char_to_byte(&open.buffer, a.index.0), char_to_byte(&open.buffer, b.index.0));
            let chars = |s: &str, byte: usize| s[..byte].chars().count();
            match action {
                EditAction::Copy => ctx.copy_text(open.buffer[ba..bb].to_string()),
                EditAction::Cut => {
                    ctx.copy_text(open.buffer[ba..bb].to_string());
                    open.buffer.replace_range(ba..bb, "");
                    state.cursor.set_char_range(Some(CCursorRange::one(a)));
                    open.edited();
                }
                // The platform clipboard is read by eframe, which sends a paste event to the focused editor.
                EditAction::Paste => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
                EditAction::SelectAll => {
                    let end = open.buffer.chars().count();
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                }
                EditAction::Lines(kind) => {
                    let (out, na, nb) = editing::toggle_lines(&open.buffer, ba, bb, kind);
                    let (ca, cb) = (chars(&out, na), chars(&out, nb));
                    open.buffer = out;
                    state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(ca), CCursor::new(cb))));
                    open.edited();
                }
                EditAction::Block(kind) => {
                    let (out, caret) = editing::insert_block(&open.buffer, ba, bb, kind);
                    let c = chars(&out, caret);
                    open.buffer = out;
                    state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(c))));
                    open.edited();
                }
                EditAction::Wrap(_) => {}
            }
            // Vim follows the new caret, and a toggle from normal mode switches to insert mode for typing.
            if vim_on && let Some(r) = state.cursor.char_range() {
                self.vim.cursor = r.primary.index.0;
                self.vim_set = None;
            }
            state.store(&ctx, id);
        }

        if let Some(text) = insert {
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            let ci = state.cursor.char_range().map_or(self.editor_cursor, |r| r.primary.index.0);
            let (out, caret) = crate::templates::insert(&open.buffer, char_to_byte(&open.buffer, ci), &text);
            let c = out[..caret].chars().count();
            open.buffer = out;
            open.edited();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(c))));
            state.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            if vim_on {
                self.vim.cursor = c;
                self.vim_set = None;
            }
        }

        if let (Some(idx), Some(c)) = (accept, &self.complete)
            && let Some(target) = c.matches.get(idx)
            && let Some(mut state) = egui::TextEdit::load_state(&ctx, id)
            && let Some(range) = state.cursor.char_range()
            // The popup was made on an earlier frame: if the text changed since (reloaded from
            // disk, say), its offsets point somewhere else, maybe inside a character.
            && open.buffer.get(c.start..char_to_byte(&open.buffer, range.primary.index.0)) == Some(c.query.as_str())
        {
            let cursor_byte = char_to_byte(&open.buffer, range.primary.index.0);
            let name = stem_of(target).to_string();
            let tail = if open.buffer[cursor_byte..].starts_with("]]") { "" } else { "]]" };
            let start = c.start;
            open.buffer.replace_range(start..cursor_byte, &format!("{name}{tail}"));
            let new_byte = start + name.len() + 2;
            let ci = open.buffer[..new_byte.min(open.buffer.len())].chars().count();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(ci))));
            state.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            open.edited();
            self.complete = None;
        }

        if let Some(marker) = wrap
            && let Some(mut state) = egui::TextEdit::load_state(&ctx, id)
            && let Some(range) = state.cursor.char_range()
        {
            let [a, b] = range.sorted_cursors();
            let (ba, bb) = (char_to_byte(&open.buffer, a.index.0), char_to_byte(&open.buffer, b.index.0));
            let close = if marker == "[[" { "]]" } else { marker };
            let selected = open.buffer[ba..bb].to_string();
            open.buffer.replace_range(ba..bb, &format!("{marker}{selected}{close}"));
            let m = marker.chars().count();
            let sel = selected.chars().count();
            state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a.index + m), CCursor::new(a.index + m + sel))));
            state.store(&ctx, id);
            open.edited();
        }

        // --- Vim: normal, visual and command-line keys never reach the text box ---
        let mut vim_effects = Vec::new();
        let mut vim_scroll = false;
        self.vim.jk_escape = self.settings.vim_jk;
        if vim_on && focused {
            let vim = &mut self.vim;
            let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            // The mouse moved the caret or made a selection: follow it.
            if let Some(r) = state.cursor.char_range()
                && self.vim_set != Some(r)
            {
                match vim.mode {
                    vim::Mode::Insert | vim::Mode::Replace => vim.cursor = r.primary.index.0,
                    _ if !r.is_empty() => {
                        let (a, b) = (r.secondary.index.0, r.primary.index.0);
                        if b > a { vim.select(a, b - 1) } else { vim.select(a.saturating_sub(1), b) }
                    }
                    _ => {
                        vim.mode = vim::Mode::Normal;
                        vim.cursor = r.primary.index.0;
                    }
                }
            }
            // In insert mode the text box types, unless this frame also leaves insert mode:
            // then vim takes every key, in order, so nothing typed after Esc lands as text.
            let esc_now = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key: Key::Escape, pressed: true, .. })
                        || matches!(e, egui::Event::Key { key: Key::OpenBracket, pressed: true, modifiers, .. } if modifiers.ctrl)
                })
            });
            // Vim also takes the keys while a macro records (so it sees what's typed) and
            // when this frame's typing finishes a `jk`.
            let typed: Vec<char> =
                ctx.input(|i| i.events.iter().filter_map(|e| if let egui::Event::Text(t) = e { Some(t.chars()) } else { None }).flatten().collect());
            // And when an insert-mode mapping could start with this frame's keys.
            let frame_keys: Vec<vim::Key> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key { key, pressed: true, modifiers, .. } => vim_key(*key, *modifiers),
                        _ => None,
                    })
                    .chain(typed.iter().map(|&c| vim::Key::Char(c)))
                    .collect()
            });
            let capture = vim.cmdline.is_some()
                || vim.mode != vim::Mode::Insert
                || esc_now
                || vim.recording().is_some()
                || vim.jk_in(&typed)
                || vim.insert_maps(&frame_keys);
            let inserting = vim.mode == vim::Mode::Insert && vim.cmdline.is_none();
            let visual = matches!(vim.mode, vim::Mode::Visual | vim::Mode::VisualLine);
            if !capture {
                for c in typed {
                    vim.typed(c);
                }
            }
            let waiting = vim.paste_waiting();
            let mut keys = Vec::new();
            let mut paste = None;
            ctx.input_mut(|i| {
                i.events.retain(|e| match e {
                    egui::Event::Paste(p) if waiting => {
                        paste = Some(p.clone());
                        false
                    }
                    egui::Event::Text(t) if capture => {
                        keys.extend(t.chars().map(vim::Key::Char));
                        false
                    }
                    // Pasting while vim types for the text box (during a recording) still pastes.
                    egui::Event::Paste(p) if capture && inserting => {
                        keys.extend(p.chars().map(vim::Key::Char));
                        false
                    }
                    egui::Event::Paste(_) | egui::Event::Cut | egui::Event::Ime(_) if capture => false,
                    // Ctrl+C copies a visual selection, as everywhere else.
                    egui::Event::Copy if capture && !visual => false,
                    egui::Event::Key { key, pressed, modifiers, .. } => {
                        let k = if *pressed { vim_key(*key, *modifiers) } else { None };
                        match k {
                            Some(k) if capture || matches!(k, vim::Key::Esc | vim::Key::Ctrl('[')) => {
                                keys.push(k);
                                false
                            }
                            _ => !capture,
                        }
                    }
                    _ => true,
                })
            });
            let galley = self.editor_galley.clone();
            let display_move = move |i: usize, d: i32| -> usize {
                let Some(g) = &galley else { return i };
                let (mut c, mut h) = (CCursor::new(i), None);
                for _ in 0..d.unsigned_abs() {
                    (c, h) = if d > 0 { g.cursor_down_one_row(&c, h) } else { g.cursor_up_one_row(&c, h) };
                }
                c.index.0
            };
            let row_h = self.theme.font_size * 1.45;
            let page_rows = ((ctx.content_rect().height() - 140.0) / row_h).max(4.0) as usize;
            let env = vim::Env { display_move: &display_move, page_rows };
            // Keys that waited too long for a mapping run first, as typed.
            let mut changed = vim.tick(&mut open.buffer, &env);
            if !keys.is_empty() {
                changed |= vim.feed(&keys, &mut open.buffer, &env);
                vim_scroll = true;
            }
            if let Some(d) = vim.wake_in() {
                ctx.request_repaint_after(d);
            }
            if let Some(p) = paste {
                changed |= vim.clipboard_paste(Some(p), &mut open.buffer);
                vim_scroll = true;
            } else if waiting {
                // No text on the clipboard after a few frames: paste vim's own register.
                self.vim_paste_frames += 1;
                if self.vim_paste_frames > 4 {
                    changed |= vim.clipboard_paste(None, &mut open.buffer);
                    vim_scroll = true;
                } else {
                    ctx.request_repaint();
                }
            }
            if changed {
                open.edited();
            }
            vim_effects = std::mem::take(&mut vim.effects);
            let range = match vim.visual_range(&open.buffer) {
                Some((s, e)) if vim.cursor >= vim.anchor => CCursorRange::two(CCursor::new(s), CCursor::new(e)),
                Some((s, e)) => CCursorRange::two(CCursor::new(e), CCursor::new(s)),
                None => CCursorRange::one(CCursor::new(vim.cursor)),
            };
            state.cursor.set_char_range(Some(range));
            state.store(&ctx, id);
            self.vim_set = Some(range);
        }
        let block_cursor = vim_on && self.vim.mode != vim::Mode::Insert;

        // --- Lists: Enter continues them, Tab and Shift+Tab nest them ---
        // In vim's insert mode this follows 'formatoptions' (`set fo-=r` types a plain newline).
        if focused && self.complete.is_none() && (!vim_on || (self.vim.mode == vim::Mode::Insert && self.vim.opts.fo_r)) {
            let (enter, tab, untab) = ctx.input(|i| {
                (
                    i.key_pressed(Key::Enter) && i.modifiers.is_none(),
                    i.key_pressed(Key::Tab) && i.modifiers.is_none(),
                    i.key_pressed(Key::Tab) && i.modifiers.shift_only(),
                )
            });
            if (enter || tab || untab)
                && let Some(mut state) = egui::TextEdit::load_state(&ctx, id)
                && let Some(range) = state.cursor.char_range()
            {
                let [a, b] = range.sorted_cursors();
                let (ba, bb) = (char_to_byte(&open.buffer, a.index.0), char_to_byte(&open.buffer, b.index.0));
                let chars = |s: &str, byte: usize| s[..byte].chars().count();
                let line = &open.buffer[editing::line_start(&open.buffer, ba)..editing::line_end(&open.buffer, ba)];
                let in_list = editing::parse_prefix(line).is_some();
                let multi_line = open.buffer[ba..bb].contains('\n');
                let mut result: Option<(String, usize, usize)> = None;
                if enter && a == b {
                    result = editing::continue_list(&open.buffer, ba).map(|(s, c)| (s, c, c));
                } else if (tab && (in_list || multi_line)) || untab {
                    result = Some(editing::indent_lines(&open.buffer, ba, bb, untab));
                }
                if let Some((out, na, nb)) = result {
                    ctx.input_mut(|i| {
                        i.consume_key(Modifiers::NONE, Key::Enter);
                        i.consume_key(Modifiers::NONE, Key::Tab);
                        i.consume_key(Modifiers::SHIFT, Key::Tab);
                    });
                    let (ca, cb) = (chars(&out, na), chars(&out, nb));
                    open.buffer = out;
                    let r = if ca == cb { CCursorRange::one(CCursor::new(ca)) } else { CCursorRange::two(CCursor::new(ca), CCursor::new(cb)) };
                    state.cursor.set_char_range(Some(r));
                    state.store(&ctx, id);
                    if vim_on {
                        self.vim.cursor = cb;
                        self.vim_set = Some(r);
                    }
                    open.edited();
                }
            }
        }

        // Placeholder for the current-line highlight, painted under the text once we know where the cursor is.
        let line_bg = ui.painter().add(Shape::Noop);
        let find_bg = ui.painter().add(Shape::Noop);

        let theme = &self.theme;
        let cache = &mut self.editor_layout;
        let mut layouter = |ui: &Ui, buf: &dyn TextBuffer, wrap_width: f32| cache.layout(ui, buf.as_str(), theme, wrap_width);
        let min_h = (ui.available_height() - 40.0).max(240.0);
        // egui moves the caret on any button press; remember the selection so a right-click
        // inside it can keep it, as desktop editors do.
        let before_sel = egui::TextEdit::load_state(&ctx, id).and_then(|s| s.cursor.char_range()).filter(|r| !r.is_empty());
        let right_press = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary));
        // Vim's block cursor replaces the thin caret outside insert mode.
        let caret_style = ui.visuals().text_cursor;
        if block_cursor {
            ui.visuals_mut().text_cursor.stroke.width = 0.0;
        }
        let hint = if vim_on {
            "Start writing…  Press i to type, Esc for commands, :w to save"
        } else {
            "Start writing…  Type [[ to link a note, # for headings, - [ ] for tasks"
        };
        let mut out = egui::TextEdit::multiline(&mut open.buffer)
            .id(id)
            .frame(egui::Frame::NONE)
            .hint_text(RichText::new(hint).color(theme.faint))
            .desired_width(width)
            .min_size(vec2(width, min_h))
            .lock_focus(true)
            .layouter(&mut layouter)
            .show(ui);
        ui.visuals_mut().text_cursor = caret_style;
        self.editor_galley = Some(out.galley.clone());
        if vim_on && out.response.has_focus() {
            // egui drops focus on Esc; in vim, Esc is a command, so the editor keeps it.
            let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }

        if out.response.changed() {
            open.edited();
        }
        if right_press
            && out.response.hovered()
            && let (Some(sel), Some(now)) = (before_sel, out.cursor_range)
        {
            let [a, b] = sel.sorted_cursors();
            if (a.index..=b.index).contains(&now.primary.index) {
                out.state.cursor.set_char_range(Some(sel));
                out.state.clone().store(&ctx, id);
                out.cursor_range = Some(sel);
                if vim_on {
                    self.vim_set = Some(sel);
                }
            }
        }

        if let Some(r) = out.cursor_range {
            self.editor_cursor = r.primary.index.0;
        }
        let has_selection = out.cursor_range.is_some_and(|r| !r.is_empty());
        let t = theme;
        let mut picked = None;
        out.response.context_menu(|ui| {
            widgets::menu_setup(ui);
            let mut item = |ui: &mut Ui, icon, label, keys, enabled, action| {
                if widgets::menu_item(ui, icon, label, keys, enabled, false, t).clicked() {
                    picked = Some(action);
                }
            };
            item(ui, Icon::Cut, "Cut", "Ctrl+X", has_selection, EditAction::Cut);
            item(ui, Icon::Copy, "Copy", "Ctrl+C", has_selection, EditAction::Copy);
            item(ui, Icon::Paste, "Paste", "Ctrl+V", true, EditAction::Paste);
            widgets::menu_separator(ui, t);
            let mut group = |ui: &mut Ui, icon, label, actions: &[(EditAction, Icon, &str)]| {
                widgets::submenu_item(ui, icon, label, t, |ui| {
                    for (a, icon, label) in actions {
                        if widgets::menu_item(ui, *icon, label, a.shortcut(), true, false, t).clicked() {
                            picked = Some(*a);
                        }
                    }
                });
            };
            group(ui, Icon::Format, "Format", &EditAction::FORMAT);
            group(ui, Icon::Paragraph, "Paragraph", &EditAction::PARAGRAPH);
            group(ui, Icon::Insert, "Insert", &EditAction::INSERT);
            widgets::menu_separator(ui, t);
            if widgets::menu_item(ui, Icon::SelectAll, "Select all", "Ctrl+A", true, false, t).clicked() {
                picked = Some(EditAction::SelectAll);
            }
        });
        if picked.is_some() {
            self.edit_action = picked;
            ctx.request_repaint();
        }

        let line_a = anim(ui, id.with("line"), out.response.has_focus());
        if line_a > 0.01
            && let Some(r) = out.cursor_range
        {
            let caret = out.galley.pos_from_cursor(r.primary).translate(out.galley_pos.to_vec2());
            let row =
                Rect::from_min_max(pos2(out.galley_pos.x - 10.0, caret.top() - 1.0), pos2(out.galley_pos.x + width + 10.0, caret.bottom() + 1.0));
            ui.painter().set(line_bg, Shape::rect_filled(row, R_SM as f32, with_alpha(theme.accent, 0.06 * line_a)));
        }

        // Find matches, under the text; the current one stands out and is scrolled to.
        if let Some(f) = &mut self.find
            && let Some(re) = find_regex(&f.query, f.case)
        {
            let ms = char_ranges(&open.buffer, &re);
            let clip = ui.clip_rect();
            let off = out.galley_pos.to_vec2();
            let mut shapes = Vec::new();
            for (i, &(a, b)) in ms.iter().enumerate() {
                let pa = out.galley.pos_from_cursor(CCursor::new(a)).translate(off);
                let current = i == f.current;
                if !current && (pa.bottom() < clip.top() || pa.top() > clip.bottom()) {
                    continue;
                }
                let pb = out.galley.pos_from_cursor(CCursor::new(b)).translate(off);
                let rects = if (pa.top() - pb.top()).abs() < 1.0 {
                    vec![Rect::from_min_max(pa.min, pos2(pb.left(), pa.bottom()))]
                } else {
                    vec![
                        Rect::from_min_max(pa.min, pos2(out.galley_pos.x + width, pa.bottom())),
                        Rect::from_min_max(pos2(out.galley_pos.x, pb.top()), pos2(pb.left(), pb.bottom())),
                    ]
                };
                for r in rects {
                    let r = r.expand2(vec2(1.0, 0.0));
                    shapes.push(if current {
                        Shape::rect_filled(r, 3.0, with_alpha(theme.accent, 0.4))
                    } else {
                        Shape::rect_filled(r, 3.0, theme.highlight_bg)
                    });
                    if current && f.reveal {
                        ui.scroll_to_rect(r.expand(40.0), Some(Align::Center));
                    }
                }
                if current {
                    f.reveal = false;
                }
            }
            ui.painter().set(find_bg, Shape::Vec(shapes));
        }

        // Ctrl+hover over a [[link]] previews the note.
        if ctx.input(|i| i.modifiers.command)
            && let Some(pos) = out.response.hover_pos()
        {
            let c = out.galley.cursor_from_pos(pos - out.galley_pos);
            let byte = char_to_byte(&open.buffer, c.index.0);
            if let Some(target) = link_at(&open.buffer, byte) {
                self.link_hover = Some((target, pos));
            }
        }

        // Vim's block cursor: the width of the character under it, or a narrow block on an empty line.
        if block_cursor && out.response.has_focus() {
            let v = &self.vim;
            let at = out.galley.pos_from_cursor(CCursor::new(v.cursor)).translate(out.galley_pos.to_vec2());
            let next = out.galley.pos_from_cursor(CCursor::new(v.cursor + 1)).translate(out.galley_pos.to_vec2());
            let on_char = open.buffer.chars().nth(v.cursor).is_some_and(|c| c != '\n');
            let w = if on_char && (next.top() - at.top()).abs() < 1.0 && next.left() > at.left() {
                next.left() - at.left()
            } else {
                theme.font_size * 0.55
            };
            let mut r = Rect::from_min_size(at.min, vec2(w, at.height()));
            if v.mode == vim::Mode::Replace {
                r.min.y = r.max.y - 3.0;
            }
            let blink = ctx.input(|i| i.time) % 1.1 < 0.75 || !ctx.input(|i| i.pointer.time_since_last_movement() > 0.0);
            let color = with_alpha(theme.accent, if blink { 0.6 } else { 0.35 });
            ui.painter().rect_filled(r, 2.0, color);
            ctx.request_repaint_after(Duration::from_millis(350));
            if vim_scroll {
                ui.scroll_to_rect(r.expand2(vec2(0.0, theme.font_size * 2.0)), None);
            }
        } else if vim_scroll && let Some(r) = out.cursor_range {
            let caret = out.galley.pos_from_cursor(r.primary).translate(out.galley_pos.to_vec2());
            ui.scroll_to_rect(caret.expand2(vec2(0.0, theme.font_size * 2.0)), None);
        }

        if let Some(ci) = self.pending_cursor.take() {
            let mut state = out.state.clone();
            state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(ci))));
            state.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            let r = out.galley.pos_from_cursor(CCursor::new(ci)).translate(out.galley_pos.to_vec2());
            ui.scroll_to_rect(r.expand(60.0), Some(Align::Center));
            self.scroll_to_line = None;
            if vim_on {
                self.vim.cursor = ci;
            }
        }

        for e in vim_effects {
            match e {
                vim::Effect::Copy(text) => ctx.copy_text(text),
                vim::Effect::RequestPaste => {
                    self.vim_paste_frames = 0;
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    ctx.request_repaint();
                }
                vim::Effect::Scroll(to) => {
                    let at = out.galley.pos_from_cursor(CCursor::new(self.vim.cursor)).translate(out.galley_pos.to_vec2());
                    let align = match to {
                        vim::ScrollTo::Center => Align::Center,
                        vim::ScrollTo::Top => Align::Min,
                        vim::ScrollTo::Bottom => Align::Max,
                    };
                    ui.scroll_to_rect(at, Some(align));
                }
                other => self.vim_deferred.push(other),
            }
        }

        let mut follow: Option<String> = None;
        if out.response.clicked()
            && ctx.input(|i| i.modifiers.command)
            && let Some(r) = out.cursor_range
        {
            let byte = char_to_byte(&open.buffer, r.primary.index.0);
            follow = link_at(&open.buffer, byte);
        }

        // Link autocomplete: active while the cursor sits inside an unfinished "[[".
        let prev = self.complete.as_ref().map(|c| (c.start, c.query.clone(), c.selected));
        let dismissed = self.complete_dismissed;
        let mut context_start = None;
        let typing_now = !vim_on || self.vim.mode == vim::Mode::Insert;
        self.complete = None.or_else(|| {
            if !out.response.has_focus() || !typing_now {
                return None;
            }
            let r = out.cursor_range?;
            if !r.is_empty() {
                return None;
            }
            let byte = char_to_byte(&open.buffer, r.primary.index.0);
            let line_start = open.buffer[..byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
            let before = &open.buffer[line_start..byte];
            let p = before.rfind("[[")?;
            let query = &before[p + 2..];
            // A `]` closes the link (and can't be in a note name a link reaches).
            if query.contains(']') || query.contains('|') || query.contains('#') {
                return None;
            }
            context_start = Some(line_start + p + 2);
            if dismissed == context_start {
                return None;
            }
            let mut scored: Vec<(i32, &String)> =
                self.vault.notes.keys().filter(|k| **k != open.rel).filter_map(|k| fuzzy::score(query, stem_of(k)).map(|s| (s, k))).collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
            let matches: Vec<String> = scored.into_iter().take(8).map(|(_, k)| k.clone()).collect();
            let caret = out.galley.pos_from_cursor(r.primary).translate(out.galley_pos.to_vec2());
            Some(Complete { start: line_start + p + 2, query: query.to_string(), selected: 0, pos: caret.left_bottom() + vec2(0.0, 6.0), matches })
        });
        if context_start.is_none() {
            self.complete_dismissed = None;
        }
        if let (Some(c), Some((start, query, sel))) = (&mut self.complete, prev)
            && c.start == start
            && c.query == query
        {
            c.selected = sel.min(c.matches.len().saturating_sub(1));
        }

        if let Some(t) = follow {
            self.open_or_create(&t);
        }
        for e in std::mem::take(&mut self.vim_deferred) {
            match e {
                vim::Effect::Save => {
                    let saved = self.save_current();
                    if let Some(o) = &self.open {
                        let name = stem_of(&o.rel);
                        self.vim.message = Some(if saved {
                            (format!("“{name}” saved"), false)
                        } else if o.conflict.is_some() {
                            (format!("“{name}” not saved: it changed on disk, settle the conflict first"), true)
                        } else {
                            (format!("“{name}” not saved"), true)
                        });
                    }
                }
                vim::Effect::Quit => {
                    self.save_current();
                    self.go_home();
                }
                vim::Effect::Open(name) => self.open_or_create(&name),
                vim::Effect::Source(name) => {
                    let notes = if name.is_empty() {
                        self.reload_vimrc();
                        self.vimrc_notes.clone()
                    } else {
                        match read_vim_file(&name) {
                            Some(text) => self.vim.source(&text, &read_vim_file),
                            None => vec![format!("Can't read {name}")],
                        }
                    };
                    self.vim.message = Some(match notes.first() {
                        Some(n) if notes.len() > 1 => (format!("{n} (and {} more)", notes.len() - 1), true),
                        Some(n) => (n.clone(), true),
                        None => (format!("{} mappings", self.vim.map_count()), false),
                    });
                }
                _ => {}
            }
        }
    }

    // ---------- overlays ----------

    pub(super) fn completion_popup(&mut self, ctx: &egui::Context) {
        let Some(c) = &mut self.complete else { return };
        let t = &self.theme;
        let mut clicked = None;
        egui::Area::new(Id::unique("link-complete")).fixed_pos(c.pos).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).corner_radius(R_LG).inner_margin(6.0).show(ui, |ui| {
                // Fixed width: inside an Area the available width is the rest of the screen.
                ui.set_width(280.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(13.0, 13.0), Sense::hover());
                    paint_icon(ui.painter(), r, Icon::Link, t.accent);
                    ui.label(RichText::new("Link to note").size(11.5).color(t.faint));
                });
                ui.add_space(2.0);
                if c.matches.is_empty() {
                    let label =
                        if c.query.is_empty() { "Type to search notes".to_string() } else { format!("No match. “{}” will be created", c.query) };
                    ui.label(RichText::new(label).color(t.faint));
                }
                for (i, m) in c.matches.iter().enumerate() {
                    let sel = i == c.selected;
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                    let a = anim(ui, Id::unique(("cmp-sel", i)), sel);
                    let h = anim(ui, Id::unique(("cmp-h", i)), resp.hovered());
                    ui.painter().rect_filled(rect, 6.0, with_alpha(t.accent, 0.22 * a + 0.1 * h));
                    paint_icon(
                        ui.painter(),
                        Rect::from_center_size(pos2(rect.left() + 14.0, rect.center().y), vec2(14.0, 14.0)),
                        Icon::File,
                        mix(t.faint, t.accent, a),
                    );
                    ui.painter().text(
                        pos2(rect.left() + 28.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        stem_of(m),
                        egui::FontId::proportional(13.5),
                        mix(t.text, t.strong, a),
                    );
                    let folder = parent_of(m);
                    if !folder.is_empty() {
                        ui.painter().text(
                            pos2(rect.right() - 8.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            folder,
                            egui::FontId::proportional(11.5),
                            t.faint,
                        );
                    }
                    if resp.clicked() {
                        clicked = Some(i);
                    }
                }
            });
        });
        if clicked.is_some() {
            self.complete_click = clicked;
            ctx.memory_mut(|m| m.request_focus(Id::unique(EDITOR_ID)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link suggestion picked after the text changed under the popup (the note was reloaded
    /// from disk, say) is dropped: its offsets would land elsewhere, even inside a character.
    #[test]
    fn a_stale_completion_is_not_applied() {
        let dir = std::env::temp_dir().join(format!("rn-stale-complete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A.md"), "see [[Bo").unwrap();
        std::fs::write(dir.join("Book.md"), "b\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        assert!(app.open_note("A.md", true));
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 700.0));
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
        };
        frame(&mut app);
        // The caret at the end, just after the query: the popup offers Book.
        let id = Id::unique(EDITOR_ID);
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(8))));
        state.store(&ctx, id);
        ctx.memory_mut(|m| m.request_focus(id));
        frame(&mut app);
        frame(&mut app);
        assert_eq!(app.complete.as_ref().map(|c| (c.start, c.matches.clone())), Some((6, vec!["Book.md".to_string()])));
        // The text changes before the pick lands: "日本" makes byte 6 fall inside a character.
        app.open.as_mut().unwrap().buffer = "日本 [[Bo".into();
        app.complete_click = Some(0);
        frame(&mut app);
        assert_eq!(app.open.as_ref().unwrap().buffer, "日本 [[Bo");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
