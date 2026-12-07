//! The ribbon, the toolbar, panel corners and toasts.

use super::*;

pub(super) struct Toast {
    pub(super) text: String,
    pub(super) error: bool,
    pub(super) born: Instant,
}

impl App {
    pub(super) fn ribbon(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        let t = self.theme.clone();
        let mut cmd: Option<Cmd> = None;
        let mut shown = !self.focus_mode;
        egui::Panel::left("ribbon")
            .exact_size(52.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.ribbon).inner_margin(egui::Margin::same(6)))
            .show_collapsible(ui, &mut shown, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                if ribbon_button(ui, Icon::Home, "Home  (Ctrl+Shift+H)", self.view == View::Home, &t).clicked() {
                    cmd = Some(Cmd::Home);
                }
                for (tab, icon, tip) in [
                    (LeftTab::Files, Icon::Files, "Files"),
                    (LeftTab::Search, Icon::Search, "Search  (Ctrl+Shift+F)"),
                    (LeftTab::Tags, Icon::Tag, "Tags"),
                    (LeftTab::Bookmarks, Icon::Star, "Bookmarks"),
                ] {
                    let active = self.settings.left_open && self.left_tab == tab;
                    if widgets::ribbon_toggle(ui, icon, tip, active, &t).clicked() {
                        if active {
                            self.settings.left_open = false;
                        } else {
                            self.settings.left_open = true;
                            self.left_tab = tab;
                            self.focus_search = tab == LeftTab::Search;
                        }
                    }
                }
                if ribbon_button(ui, Icon::Graph, "Graph view  (Ctrl+G)", self.view == View::Graph, &t).clicked() {
                    cmd = Some(Cmd::Graph);
                }
                ui.add_space(6.0);
                let (sep, _) = ui.allocate_exact_size(vec2(40.0, 1.0), Sense::hover());
                ui.painter().hline(sep.x_range().shrink(8.0), sep.center().y, egui::Stroke::new(1.0_f32, t.border));
                ui.add_space(6.0);
                if ribbon_button(ui, Icon::Calendar, "Today's note  (Ctrl+D)", false, &t).clicked() {
                    cmd = Some(Cmd::Daily);
                }
                if ribbon_button(ui, Icon::Plus, "New note  (Ctrl+N)", false, &t).clicked() {
                    cmd = Some(Cmd::NewNote);
                }

                ui.with_layout(egui::Layout::bottom_up(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if ribbon_button(ui, Icon::Settings, "Settings  (Ctrl+,)", self.settings_open, &t).clicked() {
                        cmd = Some(Cmd::Settings);
                    }
                    if ribbon_button(ui, Icon::Command, "Command palette  (Ctrl+P)", self.palette.is_some(), &t).clicked() {
                        self.open_palette();
                    }
                });
            });
        if let Some(c) = cmd {
            self.run(ctx, c);
        }
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        if self.focus_mode {
            return;
        }
        let t = self.theme.clone();
        let mut cmd: Option<Cmd> = None;
        egui::Panel::top("toolbar")
            .show_separator_line(false)
            .exact_size(46.0)
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin::symmetric(10, 0)))
            .show(ui, |ui| {
                // A fixed row height with centered items, so the 30px segmented control never clips.
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 46.0), egui::Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let can_back = self.hist_pos > 0 || (self.view != View::Note && self.open.is_some());
                    ui.add_enabled_ui(can_back, |ui| {
                        if icon_button(ui, Icon::Back, "Back  (Alt+Left)", false, &t).clicked() {
                            self.go_back();
                        }
                    });
                    ui.add_enabled_ui(self.hist_pos + 1 < self.history.len(), |ui| {
                        if icon_button(ui, Icon::Forward, "Forward  (Alt+Right)", false, &t).clicked() {
                            self.go_forward();
                        }
                    });
                    ui.add_space(10.0);
                    ui.spacing_mut().item_spacing.x = 6.0;
                    match self.view {
                        View::Home => {
                            ui.label(RichText::new("Home").color(t.strong).size(14.0));
                        }
                        View::Graph => {
                            ui.label(RichText::new("Graph view").color(t.strong).size(14.0));
                        }
                        View::File => {
                            if let Some(rel) = &self.viewing {
                                for part in parent_of(rel).split('/').filter(|p| !p.is_empty()) {
                                    ui.label(RichText::new(part).color(t.faint).size(14.0));
                                    ui.label(RichText::new("/").color(t.faint).size(14.0));
                                }
                                ui.label(RichText::new(rel.rsplit('/').next().unwrap_or(rel)).color(t.strong).size(14.0));
                            }
                        }
                        View::Note => {
                            if let Some(o) = &self.open {
                                for part in parent_of(&o.rel).split('/').filter(|p| !p.is_empty()) {
                                    ui.label(RichText::new(part).color(t.faint).size(14.0));
                                    ui.label(RichText::new("/").color(t.faint).size(14.0));
                                }
                                ui.label(RichText::new(stem_of(&o.rel)).color(t.strong).size(14.0));
                                // Unsaved dot that fades out after autosave.
                                let a = anim(ui, Id::unique("dirty-dot"), o.dirty);
                                if a > 0.01 {
                                    let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                                    ui.painter().circle_filled(r.center(), 3.5, with_alpha(t.accent, a));
                                }
                                let marked = self.is_bookmarked(&o.rel);
                                let (icon, tip) = if marked {
                                    (Icon::StarFill, "Remove bookmark  (Ctrl+Shift+B)")
                                } else {
                                    (Icon::Star, "Bookmark  (Ctrl+Shift+B)")
                                };
                                if icon_button(ui, icon, tip, false, &t).clicked() {
                                    cmd = Some(Cmd::Bookmark);
                                }
                            }
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if self.view == View::Note && icon_button(ui, Icon::PanelRight, "Toggle right panel", self.settings.right_open, &t).clicked()
                        {
                            cmd = Some(Cmd::RightPanel);
                        }
                        if self.view == View::Note && icon_button(ui, Icon::Focus, "Focus mode  (Ctrl+.)", self.focus_mode, &t).clicked() {
                            cmd = Some(Cmd::Focus);
                        }
                        if self.view == View::Note {
                            ui.add_space(6.0);
                            let sel = match self.settings.mode {
                                Mode::Edit => 0,
                                Mode::Split => 1,
                                Mode::Read => 2,
                            };
                            let opts = [(Icon::Edit, "Edit"), (Icon::Split, "Split"), (Icon::Book, "Read")];
                            if let Some(i) = widgets::segmented(ui, Id::unique("mode-seg"), &opts, Some(sel), &t) {
                                cmd = Some([Cmd::Edit, Cmd::Split, Cmd::Read][i]);
                            }
                            // Laid out right to left, so the leftmost item so far is the control.
                            self.mode_seg_left = Some(ui.min_rect().left());
                        }
                    });
                });
            });
        if let Some(c) = cmd {
            self.run(ctx, c);
        }
    }

    /// Rounds the sidebars' corners where they meet the page, so the page reads as one rounded
    /// sheet set into the window chrome. `outer` is the space the sidebars were laid out in.
    pub(super) fn panel_corners(&self, ui: &mut Ui, outer: Rect) {
        let ctx = &ui.ctx().clone();
        if self.focus_mode {
            return;
        }
        let page = ui.available_rect_before_wrap();
        let p = ctx.layer_painter(egui::LayerId::background());
        let (r, bg) = (crate::theme::R_LG as f32, self.theme.bg);
        if page.left() > outer.left() + r {
            widgets::fillet(&p, page.left_top(), vec2(-1.0, 1.0), r, bg);
        }
        if page.right() < outer.right() - r {
            widgets::fillet(&p, page.right_top(), vec2(1.0, 1.0), r, bg);
        }
    }

    pub(super) fn toasts_ui(&mut self, ctx: &egui::Context) {
        const LIFE: f32 = 3.2;
        self.toasts.retain(|t| t.born.elapsed().as_secs_f32() < LIFE + 0.4);
        if self.toasts.len() > 4 {
            let n = self.toasts.len() - 4;
            self.toasts.drain(..n);
        }
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint();
        let t = &self.theme;
        let screen = ctx.content_rect();
        let mut y = screen.bottom() - if self.focus_mode { 20.0 } else { 40.0 };
        for (i, toast) in self.toasts.iter().enumerate().rev() {
            let age = toast.born.elapsed().as_secs_f32();
            let a_in = ease_out(age / 0.25);
            let a_out = 1.0 - ease_out((age - LIFE) / 0.35);
            let a = (a_in * a_out).clamp(0.0, 1.0);
            let slide = (1.0 - a_in) * 30.0;
            let id = Id::unique(("toast", i, toast.born));
            let galley = ctx.fonts_mut(|f| f.layout(toast.text.clone(), egui::FontId::proportional(13.5), t.strong, 380.0));
            let size = galley.size() + vec2(48.0, 22.0);
            let rect = Rect::from_min_size(pos2(screen.right() - size.x - 20.0 + slide, y - size.y), size);
            y -= size.y + 8.0;
            egui::Area::new(id).fixed_pos(rect.min).order(egui::Order::Tooltip).interactable(false).show(ctx, |ui| {
                ui.set_opacity(a);
                let p = ui.painter();
                let shadow = egui::Shadow { offset: [0, 6], blur: 18, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.35 } else { 0.1 }) };
                p.add(shadow.as_shape(rect, egui::CornerRadius::same(R_LG)));
                p.rect_filled(rect, R_LG as f32, t.card);
                p.rect_stroke(rect, R_LG as f32, egui::Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside);
                let c = if toast.error { t.danger } else { t.accent };
                p.circle_filled(pos2(rect.left() + 18.0, rect.center().y), 4.5, c);
                p.galley(pos2(rect.left() + 32.0, rect.top() + 11.0), galley, t.strong);
                let frac = (1.0 - age / LIFE).clamp(0.0, 1.0);
                let bar = Rect::from_min_size(pos2(rect.left() + 10.0, rect.bottom() - 3.0), vec2((rect.width() - 20.0) * frac, 2.0));
                p.rect_filled(bar, 1.0, with_alpha(c, 0.5));
            });
        }
    }

    // ---------- left panel ----------
}
