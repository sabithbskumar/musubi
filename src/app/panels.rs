//! The side panels: bookmarks, search, tags, and the right panel.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LeftTab {
    Files,
    Search,
    Tags,
    Bookmarks,
}

/// Does `line` contain a wikilink that resolves to `rel`?
pub(super) fn mentions(line: &str, name_lower: &str, vault: &Vault, rel: &str) -> bool {
    if !line.to_lowercase().contains(name_lower) {
        return false;
    }
    // Out of its note, an indented line (from a nested list, say) would read as code.
    let (links, _) = vault::extract_links_and_tags(line.trim_start());
    links.iter().any(|l| vault.resolve(l).as_deref() == Some(rel))
}

pub(super) fn snippet_job(line: &str, terms: &[String], t: &Theme, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    job.wrap.max_rows = 2;
    let base = egui::TextFormat::simple(egui::FontId::proportional(12.5), t.muted);
    let hl = egui::TextFormat { color: t.strong, background: t.highlight_bg, ..base.clone() };
    let lower = line.to_lowercase();
    if lower.len() != line.len() {
        job.append(line, 0.0, base);
        return job;
    }
    let mut i = 0;
    while i < line.len() {
        let next = terms.iter().filter(|t| !t.is_empty()).filter_map(|t| lower[i..].find(t.as_str()).map(|p| (i + p, t.len()))).min();
        match next {
            Some((p, len)) if line.is_char_boundary(p) && line.is_char_boundary(p + len) => {
                job.append(&line[i..p], 0.0, base.clone());
                job.append(&line[p..p + len], 0.0, hl.clone());
                i = p + len;
            }
            _ => {
                job.append(&line[i..], 0.0, base.clone());
                break;
            }
        }
    }
    job
}

impl App {
    pub(super) fn run_search(&mut self) {
        self.search_results = self.vault.search(&self.search_query, 500);
    }

    pub(super) fn left_panel(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        let open = self.settings.left_open && !self.focus_mode;
        let margin = egui::Margin { left: 6, right: 6, top: 10, bottom: 8 };
        // By default the sidebar is as wide as a full-size tab, so its edge lines up with the
        // gap after the first tab (the tab strip is inset by its 8px margin).
        let default_w = 8.0 + TAB_MAX_W;
        widgets::sliding_panel(ui, "left", true, open, t.sidebar, t.accent, margin, default_w, 180.0..=600.0, |ui| match self.left_tab {
            LeftTab::Files => self.files_ui(ui),
            LeftTab::Search => self.search_ui(ui),
            LeftTab::Tags => self.tags_ui(ui),
            LeftTab::Bookmarks => self.bookmarks_ui(ui),
        });
    }

    pub(super) fn panel_header(&self, ui: &mut Ui, title: &str, add_right: impl FnOnce(&mut Ui)) {
        widgets::row(ui, 30.0, |ui| {
            ui.add_space(widgets::ROW_INSET);
            ui.label(RichText::new(title).font(Theme::bold(13.0)).color(self.theme.muted));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), add_right);
        });
        ui.add_space(6.0);
    }

    pub(super) fn bookmarks(&self) -> &[String] {
        self.settings.bookmarks.get(&*self.vault.root.to_string_lossy()).map_or(&[], |v| v.as_slice())
    }

    pub(super) fn is_bookmarked(&self, rel: &str) -> bool {
        self.bookmarks().iter().any(|b| b == rel)
    }

    pub(super) fn toggle_bookmark(&mut self, rel: &str) {
        let key = self.vault.root.to_string_lossy().into_owned();
        let marks = self.settings.bookmarks.entry(key).or_default();
        if let Some(i) = marks.iter().position(|b| b == rel) {
            marks.remove(i);
            self.toast(format!("Removed bookmark “{}”", stem_of(rel)));
        } else {
            marks.push(rel.to_string());
            self.toast(format!("Bookmarked “{}”", stem_of(rel)));
        }
    }

    pub(super) fn bookmarks_ui(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        self.panel_header(ui, "Bookmarks", |_| {});
        let marks: Vec<String> = self.bookmarks().iter().filter(|b| self.vault.notes.contains_key(*b)).cloned().collect();
        if marks.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(widgets::ROW_INSET);
                ui.add(
                    egui::Label::new(
                        RichText::new("No bookmarks yet. Click the star next to a note's name, or right-click a note in Files.")
                            .size(13.0)
                            .color(t.muted),
                    )
                    .wrap(),
                );
            });
            return;
        }
        let current = self.open.as_ref().filter(|_| self.view == View::Note).map(|o| o.rel.clone());
        let mut act: Option<TreeAction> = None;
        egui::ScrollArea::vertical().id_salt("bookmarks-scroll").auto_shrink(false).show(ui, |ui| {
            for rel in &marks {
                let selected = current.as_deref() == Some(rel.as_str());
                let resp = tree_row(ui, Id::unique(("bookmark", rel)), 0, RowKind::Plain, stem_of(rel), selected, false, false, &t);
                let folder = parent_of(rel);
                let resp = if folder.is_empty() { resp } else { resp.on_hover_text(rel.trim_end_matches(".md")) };
                if resp.clicked() {
                    act = Some(TreeAction::Open(rel.clone()));
                }
                if resp.middle_clicked() {
                    act = Some(TreeAction::OpenInTab(rel.clone()));
                }
                resp.context_menu(|ui| {
                    widgets::menu_setup(ui);
                    if widgets::menu_item(ui, Icon::OpenNote, "Open", "", true, false, &t).clicked() {
                        act = Some(TreeAction::Open(rel.clone()));
                    }
                    if widgets::menu_item(ui, Icon::Plus, "Open in new tab", "Middle-click", true, false, &t).clicked() {
                        act = Some(TreeAction::OpenInTab(rel.clone()));
                    }
                    widgets::menu_separator(ui, &t);
                    if widgets::menu_item(ui, Icon::StarFill, "Remove bookmark", "", true, false, &t).clicked() {
                        act = Some(TreeAction::Bookmark(rel.clone()));
                    }
                });
            }
        });
        match act {
            Some(TreeAction::Open(rel)) => {
                self.open_note(&rel, true);
            }
            Some(TreeAction::OpenInTab(rel)) => {
                self.new_tab(Some(&rel));
            }
            Some(TreeAction::Bookmark(rel)) => self.toggle_bookmark(&rel),
            _ => {}
        }
    }

    pub(super) fn search_ui(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        self.panel_header(ui, "SEARCH", |_| {});
        let frame = egui::Frame::new()
            .fill(t.bg)
            .corner_radius(R_MD)
            .stroke(egui::Stroke::new(1.0_f32, t.border))
            .inner_margin(egui::Margin::symmetric(8, 4));
        let resp = frame
            .show(ui, |ui| {
                widgets::row(ui, 24.0, |ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    paint_icon(ui.painter(), r, Icon::Search, t.muted);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_query)
                            .hint_text("Search all notes…")
                            .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 0)))
                            .desired_width(f32::INFINITY),
                    )
                })
            })
            .inner;
        if self.focus_search {
            resp.request_focus();
            self.focus_search = false;
        }
        if resp.changed() {
            self.run_search();
        }
        ui.add_space(6.0);
        if !self.search_query.trim().is_empty() {
            let mut v: Vec<&str> = self.search_results.iter().map(|h| h.rel.as_str()).collect();
            v.dedup();
            let n = self.search_results.len();
            let text = if n >= 500 { format!("{}+ notes · first {n} matches", v.len()) } else { format!("{} notes · {n} matches", v.len()) };
            ui.horizontal(|ui| {
                ui.add_space(widgets::ROW_INSET);
                ui.label(RichText::new(text).color(t.faint).size(12.0));
            });
        } else {
            ui.add_space(20.0);
            ui.vertical_centered(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                paint_icon(ui.painter(), r, Icon::Search, with_alpha(t.accent, 0.6));
                ui.label(RichText::new("Type to search every note").color(t.faint));
                ui.label(RichText::new("All terms must match · try #tags").size(12.0).color(t.faint));
            });
        }
        let mut clicked: Option<(String, usize)> = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut last_rel: Option<&str> = None;
            let terms: Vec<String> = self.search_query.split_whitespace().map(|t| t.to_lowercase()).collect();
            for (i, hit) in self.search_results.iter().enumerate() {
                if last_rel != Some(hit.rel.as_str()) {
                    ui.add_space(6.0);
                    let r = tree_row(ui, Id::unique(("search-note", &hit.rel)), 0, RowKind::Plain, stem_of(&hit.rel), false, false, false, &t);
                    if r.clicked() {
                        clicked = Some((hit.rel.clone(), hit.line_no));
                    }
                    last_rel = Some(&hit.rel);
                }
                if hit.line.is_empty() {
                    continue;
                }
                let text_x = widgets::ROW_INSET + widgets::ICON_COL;
                let job = snippet_job(&hit.line, &terms, &t, ui.available_width() - text_x - 8.0);
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), galley.size().y + 8.0), Sense::click());
                let h = anim(ui, Id::unique(("hit", i)), resp.hovered());
                ui.painter().rect_filled(rect, R_SM as f32, with_alpha(t.accent, 0.08 * h));
                // Rule under the file icon, snippet text on the file name's left edge.
                ui.painter().vline(
                    rect.left() + widgets::ROW_INSET + 7.0,
                    rect.y_range().shrink(3.0),
                    egui::Stroke::new(2.0_f32, with_alpha(t.accent, 0.25 + 0.5 * h)),
                );
                ui.painter().galley(pos2(rect.left() + text_x, rect.top() + 4.0), galley, t.muted);
                if resp.clicked() {
                    clicked = Some((hit.rel.clone(), hit.line_no));
                }
            }
        });
        if let Some((rel, line)) = clicked {
            self.open_note(&rel, true);
            self.jump_to_line(line);
        }
    }

    pub(super) fn tags_ui(&mut self, ui: &mut Ui) {
        let t = self.theme.clone();
        self.panel_header(ui, "TAGS", |_| {});
        let mut pick = None;
        let max = self.vault.tags.values().copied().max().unwrap_or(1).max(1);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.vault.tags.is_empty() {
                ui.add_space(20.0);
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                    paint_icon(ui.painter(), r, Icon::Tag, with_alpha(t.accent, 0.6));
                    ui.label(RichText::new("No tags yet").color(t.muted));
                    ui.label(RichText::new("Add #ideas or #work/projects to any note").size(12.0).color(t.faint));
                });
            }
            let mut tags: Vec<(&String, &usize)> = self.vault.tags.iter().collect();
            tags.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
            for (tag, count) in tags {
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                let h = anim(ui, Id::unique(("tag-row", tag)), resp.hovered());
                let c = t.hashed_color(tag);
                let p = ui.painter();
                p.rect_filled(rect, R_SM as f32, with_alpha(t.accent, 0.08 * h));
                let frac = *count as f32 / max as f32;
                let inset = widgets::ROW_INSET;
                let bar = Rect::from_min_size(pos2(rect.left() + inset, rect.bottom() - 4.0), vec2((rect.width() - 2.0 * inset) * frac, 2.0));
                p.rect_filled(bar, 1.0, with_alpha(c, 0.35 + 0.3 * h));
                p.circle_filled(pos2(rect.left() + inset + 7.0, rect.center().y - 1.0), 4.0, c);
                p.text(
                    pos2(rect.left() + inset + widgets::ICON_COL, rect.center().y - 1.0),
                    Align2::LEFT_CENTER,
                    format!("#{tag}"),
                    egui::FontId::proportional(13.5),
                    mix(t.text, c, 0.35),
                );
                p.text(
                    pos2(rect.right() - 8.0, rect.center().y - 1.0),
                    Align2::RIGHT_CENTER,
                    count.to_string(),
                    egui::FontId::proportional(12.0),
                    t.faint,
                );
                if resp.clicked() {
                    pick = Some(tag.clone());
                }
            }
        });
        if let Some(tag) = pick {
            self.handle_link(LinkTarget::Tag(tag));
        }
    }

    // ---------- right panel ----------

    pub(super) fn right_panel(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        let show = self.settings.right_open && self.view == View::Note && !self.focus_mode && self.open.is_some();
        let t = self.theme.clone();
        let mut go: Option<String> = None;
        let mut jump: Option<usize> = None;
        let margin = egui::Margin { left: 10, right: 10, top: 12, bottom: 8 };
        // By default the panel's edge lines up with the start of the Edit/Split/Read control above it.
        let default_w = self.mode_seg_left.map_or(260.0, |x| ctx.content_rect().right() - x);
        widgets::sliding_panel(ui, "right", false, show, t.sidebar, t.accent, margin, default_w, 180.0..=500.0, |ui| {
            let Some(open) = &self.open else { return };
            let rel = open.rel.clone();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                let section = |ui: &mut Ui, icon: Icon, title: &str, n: usize| {
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(15.0, 15.0), Sense::hover());
                        paint_icon(ui.painter(), r, icon, t.accent);
                        ui.label(RichText::new(title).font(Theme::bold(12.5)).color(t.muted));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(n.to_string()).size(11.5).color(t.faint));
                        });
                    });
                    ui.add_space(4.0);
                };
                let hover_row = |ui: &mut Ui, id: Id, indent: f32, text: &str| -> egui::Response {
                    let galley = ui.painter().layout_no_wrap(text.to_string(), egui::FontId::proportional(13.0), t.muted);
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let h = anim(ui, id, resp.hovered());
                    ui.painter().rect_filled(rect, 6.0, with_alpha(t.accent, 0.09 * h));
                    let color = mix(t.muted, t.strong, h);
                    let clip = rect.shrink2(vec2(4.0, 0.0));
                    ui.painter().with_clip_rect(clip).galley_with_override_text_color(
                        pos2(rect.left() + 8.0 + indent, rect.center().y - galley.size().y / 2.0),
                        galley,
                        color,
                    );
                    resp
                };

                let headings = markdown::headings(&open.buffer);
                section(ui, Icon::Outline, "OUTLINE", headings.len());
                if headings.is_empty() {
                    ui.label(RichText::new("Add # headings to see an outline").size(12.0).color(t.faint));
                }
                let min_level = headings.iter().map(|h| h.level).min().unwrap_or(1);
                for (i, h) in headings.iter().enumerate() {
                    let indent = (h.level - min_level) as f32 * 12.0;
                    if hover_row(ui, Id::unique(("outline", i)), indent, &h.text).clicked() {
                        jump = Some(h.line);
                    }
                }

                let backlinks = self.vault.backlinks(&rel);
                section(ui, Icon::Link, "BACKLINKS", backlinks.len());
                if backlinks.is_empty() {
                    ui.label(RichText::new("No notes link here yet").size(12.0).color(t.faint));
                }
                let my_name = stem_of(&rel).to_lowercase();
                for b in backlinks {
                    let (resp, _) = widgets::card(ui, Id::unique(("bl", b)), &t, true, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(stem_of(b)).font(Theme::bold(13.5)).color(t.link));
                        if let Some(n) = self.vault.notes.get(b) {
                            for line in n.content.lines().filter(|l| mentions(l, &my_name, &self.vault, &rel)).take(2) {
                                let s: String = line.trim().chars().take(140).collect();
                                ui.label(RichText::new(s).color(t.muted).size(12.0));
                            }
                        }
                    });
                    if resp.clicked() {
                        go = Some(b.clone());
                    }
                    ui.add_space(6.0);
                }
            });
        });
        if let Some(line) = jump {
            self.jump_to_line(line);
        }
        if let Some(g) = go {
            self.open_note(&g, true);
        }
    }

    // ---------- central ----------
}
