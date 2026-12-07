//! Tabs: switching, opening, closing, reordering, and the tab strip.

use super::*;

/// A tab: its note (None shows the home page) and its own back/forward history. The front tab's
/// history lives in `App::history` while it is in front.
#[derive(Clone, Default)]
pub(super) struct Tab {
    pub(super) rel: Option<String>,
    pub(super) history: Vec<String>,
    pub(super) hist_pos: usize,
    /// Where the editor cursor was, to put it back when the tab comes to the front.
    pub(super) cursor: Option<usize>,
}

pub(super) const TAB_MIN_W: f32 = 110.0;

pub(super) const TAB_MAX_W: f32 = 210.0;

/// Space between neighbouring tabs, and around a hovered one.
pub(super) const TAB_GAP: f32 = 4.0;

/// The tab strip's scroll offset, kept in range; with `show`, adjusted as little as possible to
/// bring that tab fully into view.
pub(super) fn tab_strip_scroll(scroll: f32, n: usize, w: f32, view: f32, show: Option<usize>) -> f32 {
    let max = (n as f32 * w - view).max(0.0);
    let mut s = scroll;
    if let Some(i) = show {
        let (a, b) = (i as f32 * w, (i + 1) as f32 * w);
        if a < s {
            s = a;
        } else if b > s + view {
            s = b - view;
        }
    }
    s.clamp(0.0, max)
}

/// While tree rows are dragged, a pill by the pointer says what is moving.
pub(super) fn drag_ghost(ctx: &egui::Context, t: &Theme) {
    let Some(items) = egui::DragAndDrop::payload::<Vec<Item>>(ctx) else { return };
    let Some(pos) = ctx.pointer_interact_pos() else { return };
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    let (icon, label) = match items.as_slice() {
        [(rel, true)] => (Icon::Folder, rel.rsplit('/').next().unwrap_or(rel).to_string()),
        [(rel, false)] => (Icon::File, stem_of(rel).to_string()),
        _ => (Icon::Files, format!("{} items", items.len())),
    };
    let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique("drag-ghost")));
    let g = p.layout_no_wrap(label, egui::FontId::proportional(13.0), t.strong);
    let rect = Rect::from_min_size(pos + vec2(14.0, 10.0), vec2(g.size().x + 40.0, 28.0));
    p.rect(rect, R_SM, t.card, egui::Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside);
    paint_icon(&p, Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(14.0, 14.0)), icon, t.accent);
    p.galley(pos2(rect.left() + 30.0, rect.center().y - g.size().y / 2.0), g, t.strong);
}

impl App {
    /// Copies the front tab's live state (note, history, cursor) into its entry.
    pub(super) fn stash_tab(&mut self) {
        let rel = self.front_rel();
        let cursor = (self.open.is_some() && self.view == View::Note).then_some(self.editor_cursor);
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.rel = rel;
            tab.history = std::mem::take(&mut self.history);
            tab.hist_pos = self.hist_pos;
            if cursor.is_some() {
                tab.cursor = cursor;
            }
        }
    }

    /// Brings tab `i` to the front from its stored state. The old front tab must be stashed.
    pub(super) fn load_tab(&mut self, i: usize) {
        self.active_tab = i;
        let tab = self.tabs[i].clone();
        self.history = tab.history;
        self.hist_pos = tab.hist_pos.min(self.history.len().saturating_sub(1));
        match tab.rel.filter(|r| self.vault.has(r)) {
            Some(rel) => {
                if self.open.as_ref().is_some_and(|o| o.rel == rel) {
                    self.show_note_view();
                } else {
                    self.open = None;
                    self.open_note(&rel, self.history.is_empty());
                }
                self.pending_cursor = tab.cursor;
            }
            None => {
                self.open = None;
                self.viewing = None;
                self.tabs[i].rel = None;
                self.go_home();
            }
        }
    }

    /// What tab `i` shows (None: the home page), and whether it has unsaved edits. The front
    /// tab's is what is on screen: the open note, or the file viewed (an image). On the home
    /// page the note stays open, for Back, but the tab shows the home page.
    pub(super) fn tab_shows(&self, i: usize) -> (Option<String>, bool) {
        let (rel, dirty) = if i == self.active_tab && self.view == View::Home {
            (None, false)
        } else if i == self.active_tab {
            (self.front_rel(), self.open.as_ref().is_some_and(|o| o.dirty))
        } else {
            (self.tabs.get(i).and_then(|t| t.rel.clone()), false)
        };
        (rel, dirty)
    }

    pub(super) fn activate_tab(&mut self, i: usize) {
        if i == self.active_tab || i >= self.tabs.len() {
            return;
        }
        if !self.leave_note() {
            return;
        }
        self.stash_tab();
        self.load_tab(i);
    }

    /// Opens a tab after the front one, showing `rel` or, with None, the home page. Returns
    /// whether a tab was opened: not when the note being left had edits that couldn't be kept.
    pub(super) fn new_tab(&mut self, rel: Option<&str>) -> bool {
        // A file only its own app can show gets no tab.
        if let Some(r) = rel
            && !self.vault.notes.contains_key(r)
            && !crate::media::is_image(r)
        {
            self.open_vault_file(r);
            return false;
        }
        if !self.leave_note() {
            return false;
        }
        if self.tabs.is_empty() {
            // The note on screen becomes the first tab.
            self.tabs.push(Tab { rel: self.front_rel(), ..Default::default() });
            self.active_tab = 0;
        }
        self.stash_tab();
        // New tabs always go at the end of the strip.
        let at = self.tabs.len();
        self.tabs.push(Tab::default());
        self.active_tab = at;
        self.history.clear();
        self.hist_pos = 0;
        self.open = None;
        self.viewing = None;
        match rel {
            Some(r) => {
                self.open_note(r, true);
            }
            None => self.go_home(),
        }
        true
    }

    pub(super) fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() && !(self.tabs.is_empty() && self.open.is_some()) {
            return;
        }
        if i == self.active_tab {
            if !self.leave_note() {
                return;
            }
            self.stash_tab();
        }
        if let Some(tab) = (i < self.tabs.len()).then(|| self.tabs.remove(i))
            && tab.rel.is_some()
        {
            self.closed_tabs.push(tab);
            if self.closed_tabs.len() > 20 {
                self.closed_tabs.remove(0);
            }
        }
        if self.tabs.is_empty() {
            self.active_tab = 0;
            self.open = None;
            self.viewing = None;
            self.history.clear();
            self.hist_pos = 0;
            self.go_home();
        } else if i == self.active_tab {
            self.load_tab(i.min(self.tabs.len() - 1));
        } else if i < self.active_tab {
            self.active_tab -= 1;
        }
    }

    pub(super) fn close_other_tabs(&mut self, keep: usize) {
        if keep != self.active_tab {
            self.activate_tab(keep);
        }
        // Not switched (the note on screen has edits that couldn't be kept): closing the others
        // now would close the tab meant to stay.
        if keep != self.active_tab {
            return;
        }
        let front = self.tabs.get(self.active_tab).cloned();
        for (i, tab) in self.tabs.drain(..).enumerate() {
            if i != keep && tab.rel.is_some() {
                self.closed_tabs.push(tab);
            }
        }
        self.tabs.extend(front);
        self.active_tab = 0;
    }

    /// Drops deleted notes from every tab, closing background tabs whose note is gone.
    pub(super) fn prune_tabs(&mut self) {
        let active = self.active_tab;
        let vault = &self.vault;
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i != active {
                tab.history.retain(|h| vault.has(h));
                tab.hist_pos = tab.hist_pos.min(tab.history.len().saturating_sub(1));
            }
        }
        let front_rel = self.front_rel();
        let mut i = 0;
        while i < self.tabs.len() {
            let gone = self.tabs[i].rel.as_ref().is_some_and(|r| !self.vault.has(r));
            if i == self.active_tab {
                self.tabs[i].rel = front_rel.clone();
                i += 1;
            } else if gone {
                self.tabs.remove(i);
                if i < self.active_tab {
                    self.active_tab -= 1;
                }
            } else {
                i += 1;
            }
        }
    }

    /// Moves tab `from` to position `to`, keeping the same tab in front.
    pub(super) fn move_tab(&mut self, from: usize, to: usize) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let a = self.active_tab;
        self.active_tab = if a == from {
            to
        } else if from < a && to >= a {
            a - 1
        } else if from > a && to <= a {
            a + 1
        } else {
            a
        };
    }

    /// The tab strip, shown once more than one tab is open. The front tab takes the toolbar's
    /// color so the two read as one surface.
    pub(super) fn tab_bar(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        let show = self.tabs.len() > 1 && !self.focus_mode;
        let t = self.theme.clone();
        enum TabAct {
            Activate(usize),
            Close(usize),
            CloseOthers(usize),
            Move(usize, usize),
            New,
        }
        let mut act = None;
        let mut shown = show;
        egui::Panel::top("tabs")
            .show_separator_line(false)
            .exact_size(38.0)
            .frame(egui::Frame::new().fill(t.panel).inner_margin(egui::Margin { left: 8, right: 8, top: 6, bottom: 0 }))
            .show_collapsible(ui, &mut shown, |ui| {
                let n = self.tabs.len();
                let h = ui.available_height();
                let top = ui.max_rect().top();
                let left = ui.max_rect().left();
                // Tabs shrink to fit down to a readable width; past that the strip scrolls,
                // with the + button kept in view at its end.
                let view = (ui.available_width() - 36.0).max(TAB_MIN_W);
                let w = (view / n as f32).clamp(TAB_MIN_W, TAB_MAX_W);
                let strip = Rect::from_min_size(pos2(left, top), vec2(view, h));
                let dragging = self.tabs.iter().enumerate().find_map(|(i, _)| ctx.dragged_id().filter(|d| *d == Id::unique(("tab", i))).map(|_| i));
                let wheel = if ui.rect_contains_pointer(strip) { ui.input(|i| i.smooth_scroll_delta.x + i.smooth_scroll_delta.y) } else { 0.0 };
                // While dragging a tab past either end, scroll toward it.
                let edge_push = match (dragging, ctx.pointer_interact_pos()) {
                    (Some(_), Some(pos)) if pos.x < strip.left() + 24.0 => -8.0,
                    (Some(_), Some(pos)) if pos.x > strip.right() - 24.0 => 8.0,
                    _ => 0.0,
                };
                if edge_push != 0.0 {
                    ctx.request_repaint();
                }
                // Bring the front tab into view when it, the tab count or the width changes.
                let key = (self.active_tab, n, view.round() as u32);
                let follow = key != self.tab_scroll_for;
                self.tab_scroll_for = key;
                self.tab_scroll = tab_strip_scroll(self.tab_scroll - wheel + edge_push, n, w, view, follow.then_some(self.active_tab));
                let scroll = self.tab_scroll;
                // Room at either end for an end tab's curved foot, unless tabs are scrolled under
                // that end (then the clip must cut them off at the strip's edge).
                let clip_left = if scroll > 0.0 { strip.left() } else { strip.left() - 8.0 };
                let at_end = scroll >= n as f32 * w - view - 0.5;
                let clip_right = if at_end { strip.right() + 8.0 } else { strip.right() };
                let clip = Rect::from_x_y_ranges(clip_left..=clip_right, ui.clip_rect().y_range());
                let saved_clip = ui.clip_rect();
                ui.set_clip_rect(clip.intersect(saved_clip));
                for i in 0..n {
                    let rect = Rect::from_min_size(pos2(left - scroll + i as f32 * w, top), vec2(w, h));
                    if !rect.intersects(strip) && dragging != Some(i) {
                        continue;
                    }
                    let id = Id::unique(("tab", i));
                    let resp = ui.interact(rect.intersect(strip), id, Sense::click_and_drag());
                    let active = i == self.active_tab;
                    let (rel, dirty) = self.tab_shows(i);
                    let title = rel.as_deref().map_or("New tab".to_string(), |r| stem_of(r).to_string());
                    let hover = anim(ui, id.with("h"), resp.hovered() || resp.dragged());
                    let p = ui.painter();
                    // The same gap between neighbouring tabs as under a hovered one.
                    let shape = rect.shrink2(vec2(TAB_GAP / 2.0, 0.0));
                    let radius = egui::CornerRadius { nw: crate::theme::R_MD, ne: crate::theme::R_MD, sw: 0, se: 0 };
                    if active {
                        p.rect_filled(shape, radius, t.bg);
                        // Curve the tab's foot out into the page below instead of a sharp step.
                        let r = crate::theme::R_MD as f32;
                        widgets::fillet(p, shape.left_bottom(), vec2(-1.0, -1.0), r, t.bg);
                        widgets::fillet(p, shape.right_bottom(), vec2(1.0, -1.0), r, t.bg);
                    } else if hover > 0.0 {
                        p.rect_filled(shape.shrink2(vec2(0.0, TAB_GAP)), crate::theme::R_SM, with_alpha(t.card_hover, 0.6 * hover));
                    }
                    // Hairlines between background tabs, hidden next to the front or hovered one.
                    let next_active = i + 1 == self.active_tab;
                    if i + 1 < n && !active && !next_active && hover == 0.0 {
                        p.vline(rect.right(), rect.center().y - 7.0..=rect.center().y + 7.0, egui::Stroke::new(1.0_f32, t.border));
                    }
                    let color = if active { t.strong } else { mix(t.muted, t.strong, hover * 0.6) };
                    let close_r = Rect::from_center_size(pos2(shape.right() - 16.0, shape.center().y), vec2(20.0, 20.0));
                    let text_w = (close_r.left() - shape.left() - 16.0).max(10.0);
                    let mut job = egui::text::LayoutJob::simple_singleline(title, egui::FontId::proportional(13.0), color);
                    job.wrap = egui::text::TextWrapping::truncate_at_width(text_w);
                    let g = ui.fonts_mut(|f| f.layout_job(job));
                    p.galley(pos2(shape.left() + 12.0, shape.center().y - g.size().y / 2.0), g, color);
                    // Close button on hover or for the front tab; a dot marks unsaved changes.
                    let close = ui.interact(close_r, id.with("x"), Sense::click());
                    if resp.hovered() || close.hovered() || (active && !dirty) {
                        if close.hovered() {
                            p.rect_filled(close_r, crate::theme::R_SM, with_alpha(t.card_hover, 0.9));
                        }
                        let c = if close.hovered() { t.strong } else { t.muted };
                        widgets::paint_icon(p, Rect::from_center_size(close_r.center(), vec2(14.0, 14.0)), Icon::Close, c);
                    } else if dirty {
                        p.circle_filled(close_r.center(), 3.5, t.accent);
                    }
                    if close.clicked() || resp.middle_clicked() {
                        act = Some(TabAct::Close(i));
                    } else if resp.clicked() {
                        act = Some(TabAct::Activate(i));
                    }
                    if let Some(r) = &rel {
                        resp.clone().on_hover_text_at_pointer(r.trim_end_matches(".md"));
                    }
                    resp.context_menu(|ui| {
                        widgets::menu_setup(ui);
                        if widgets::menu_item(ui, Icon::Close, "Close", "Ctrl+W", true, false, &t).clicked() {
                            act = Some(TabAct::Close(i));
                        }
                        if widgets::menu_item(ui, Icon::Close, "Close other tabs", "", n > 1, false, &t).clicked() {
                            act = Some(TabAct::CloseOthers(i));
                        }
                    });
                }
                // Dragging a tab over another swaps them, so the tab follows the pointer.
                if let (Some(from), Some(pos)) = (dragging, ctx.pointer_interact_pos()) {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                    let to = (((pos.x - left + scroll) / w).floor().max(0.0) as usize).min(n - 1);
                    if to != from {
                        act = Some(TabAct::Move(from, to));
                    }
                }
                ui.set_clip_rect(saved_clip);
                let end = (left - scroll + n as f32 * w).min(strip.right());
                let plus = Rect::from_min_size(pos2(end + 4.0, top + (h - 28.0) / 2.0 - 2.0), vec2(28.0, 28.0));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(plus));
                if icon_button(&mut child, Icon::Plus, "New tab  (Ctrl+T)", false, &t).clicked() {
                    act = Some(TabAct::New);
                }
            });
        match act {
            Some(TabAct::Activate(i)) => self.activate_tab(i),
            Some(TabAct::Close(i)) => self.close_tab(i),
            Some(TabAct::CloseOthers(i)) => self.close_other_tabs(i),
            Some(TabAct::Move(a, b)) => {
                self.move_tab(a, b);
                // The dragged widget's id follows its index, so hand the drag to the new spot.
                ctx.set_dragged_id(Id::unique(("tab", b)));
            }
            Some(TabAct::New) => {
                self.new_tab(None);
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tab_strip_tests {
    use super::*;

    #[test]
    fn front_tab_stays_in_view() {
        let (w, view) = (TAB_MIN_W, 800.0);
        // Few tabs: never scrolls.
        assert_eq!(tab_strip_scroll(50.0, 3, w, view, Some(2)), 0.0);
        // Many tabs: opening one at the end scrolls just far enough to show it whole.
        for n in [8, 50, 500] {
            let s = tab_strip_scroll(0.0, n, w, view, Some(n - 1));
            assert_eq!(s, n as f32 * w - view);
            let s = tab_strip_scroll(s, n, w, view, Some(0));
            assert_eq!(s, 0.0);
            // A tab already in view doesn't move the strip.
            let s = tab_strip_scroll(80.0, n, w, view, Some(4));
            assert_eq!(s, 80.0);
            // Every tab, when brought to the front, ends up fully visible.
            let mut s = 0.0;
            for i in (0..n).rev().step_by(7).chain(0..n) {
                s = tab_strip_scroll(s, n, w, view, Some(i));
                assert!(i as f32 * w >= s - 0.01 && (i + 1) as f32 * w <= s + view + 0.01, "tab {i} of {n} at scroll {s}");
            }
        }
        // Scrolling by hand stays in range.
        assert_eq!(tab_strip_scroll(-40.0, 50, w, view, None), 0.0);
        assert_eq!(tab_strip_scroll(1e9, 50, w, view, None), 50.0 * w - view);
    }
}
