//! Home: a calm landing page. One way in (find or create), two shortcuts, and your
//! most recent notes. A soft accent glow behind the greeting is the only decoration.

use std::time::Instant;

use chrono::{Local, Timelike};
use egui::epaint::{Mesh, Vertex};
use egui::text::LayoutJob;
use egui::{Align, Color32, CornerRadius, FontId, Id, Layout, Pos2, Rect, RichText, Sense, Shadow, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::theme::{R_LG, R_SM, Theme, mix, with_alpha};
use crate::vault::{Vault, parent_of};
use crate::widgets::{Icon, anim, button, card, ease_out, paint_icon, relative_time};

pub enum HomeAction {
    Open(String),
    NewNote,
    Daily,
    Find,
}

pub struct HomeCtx<'a> {
    pub vault: &'a Vault,
    pub theme: &'a Theme,
    pub opened_at: Instant,
    /// Bookmarked notes that still exist, in bookmark order.
    pub bookmarks: Vec<String>,
}

/// First readable line of a note, with markdown noise stripped.
pub fn snippet(content: &str, max: usize) -> String {
    let mut in_front = false;
    let mut fence = crate::markdown::Fence::default();
    let mut out = String::new();
    for (i, line) in content.lines().enumerate() {
        let t = line.trim();
        if i == 0 && t == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            in_front = t != "---";
            continue;
        }
        if fence.line(t) || fence.inside() || t.is_empty() || t.starts_with('#') || t == "---" || t.starts_with('|') {
            continue;
        }
        let t = t.trim_start_matches(['-', '*', '>', ' ']).trim_start_matches("[ ] ").trim_start_matches("[x] ");
        let cleaned: String = t.replace("[[", "").replace("]]", "").replace("**", "").replace('`', "").replace("==", "");
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&cleaned);
        if out.chars().count() >= max {
            break;
        }
    }
    if out.chars().count() > max {
        out = out.chars().take(max).collect::<String>().trim_end().to_string() + "…";
    }
    out
}

fn greeting() -> &'static str {
    match Local::now().hour() {
        0..=4 => "Still up?",
        5..=11 => "Good morning",
        12..=16 => "Good afternoon",
        _ => "Good evening",
    }
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Fade + rise for staggered sections. Only repaints while the entrance is running.
fn entrance(ui: &mut Ui, cx: &HomeCtx, index: usize, add: impl FnOnce(&mut Ui)) {
    let elapsed = cx.opened_at.elapsed().as_secs_f32();
    let a = ease_out((elapsed - index as f32 * 0.05) / 0.35);
    if a < 1.0 {
        ui.ctx().request_repaint();
    }
    ui.scope(|ui| {
        ui.multiply_opacity(a);
        ui.add_space((1.0 - a) * 10.0);
        add(ui);
    });
}

/// Radial glow: a mesh fan with eased alpha rings, so there is no banding or hard edge.
fn glow(ui: &Ui, center: Pos2, radius: egui::Vec2, color: Color32, strength: f32) {
    const SEG: usize = 72;
    const RINGS: usize = 7;
    let mut mesh = Mesh::default();
    let c = |a: f32| with_alpha(color, strength * a);
    mesh.vertices.push(Vertex { pos: center, uv: egui::epaint::WHITE_UV, color: c(1.0) });
    for ring in 1..=RINGS {
        let f = ring as f32 / RINGS as f32;
        let a = (1.0 - f).powf(2.2);
        for k in 0..SEG {
            let ang = k as f32 / SEG as f32 * std::f32::consts::TAU;
            let pos = center + vec2(ang.cos() * radius.x * f, ang.sin() * radius.y * f);
            mesh.vertices.push(Vertex { pos, uv: egui::epaint::WHITE_UV, color: c(a) });
        }
    }
    for k in 0..SEG {
        let n = (k + 1) % SEG;
        mesh.indices.extend([0, 1 + k as u32, 1 + n as u32]);
    }
    for ring in 1..RINGS {
        let a0 = 1 + (ring - 1) * SEG;
        let b0 = 1 + ring * SEG;
        for k in 0..SEG {
            let n = (k + 1) % SEG;
            let (a, an, b, bn) = ((a0 + k) as u32, (a0 + n) as u32, (b0 + k) as u32, (b0 + n) as u32);
            mesh.indices.extend([a, b, bn, a, bn, an]);
        }
    }
    // Paint on the background layer, clipped to the central column *including* the toolbar
    // strip above it (same color), so the glow has no seam at the toolbar edge.
    let area = ui.max_rect();
    let clip = Rect::from_min_max(pos2(area.left(), 0.0), area.max);
    ui.ctx().layer_painter(egui::LayerId::background()).with_clip_rect(clip).add(mesh);
}

fn shift_hue(c: Color32, d: f32) -> Color32 {
    let mut h = egui::ecolor::Hsva::from(c);
    h.h = (h.h + d).rem_euclid(1.0);
    h.into()
}

pub fn home_ui(ui: &mut Ui, cx: &HomeCtx) -> Option<HomeAction> {
    let t = cx.theme;
    let mut action = None;

    let area = ui.max_rect();
    let strength = if t.dark { 0.3 } else { 0.16 };
    let top = area.top() - 50.0;
    glow(ui, pos2(area.center().x - area.width() * 0.12, top), vec2(area.width() * 0.45, 340.0), t.accent, strength);
    glow(ui, pos2(area.center().x + area.width() * 0.22, top + 20.0), vec2(area.width() * 0.32, 260.0), shift_hue(t.accent, 0.09), strength * 0.7);

    egui::ScrollArea::vertical().id_salt("home-scroll").auto_shrink(false).show(ui, |ui| {
        let avail = ui.available_width();
        let width = (avail - 64.0).clamp(300.0, 880.0);
        let pad = ((avail - width) / 2.0).max(16.0);
        ui.horizontal_top(|ui| {
            ui.add_space(pad);
            ui.vertical(|ui| {
                ui.set_width(width);
                ui.add_space(72.0);

                entrance(ui, cx, 0, |ui| {
                    ui.label(RichText::new(greeting()).font(Theme::bold(38.0)).color(t.strong));
                    ui.add_space(4.0);
                    let date = Local::now().format("%A, %B %-d").to_string();
                    let n = cx.vault.notes.len();
                    let notes = if n == 1 { "1 note".to_string() } else { format!("{} notes", thousands(n)) };
                    ui.label(RichText::new(format!("{date}  ·  {notes}")).size(15.0).color(t.muted));
                });
                ui.add_space(28.0);

                entrance(ui, cx, 1, |ui| {
                    if find_field(ui, t, width).clicked() {
                        action = Some(HomeAction::Find);
                    }
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        if button(ui, Icon::Plus, "New note", true, t).on_hover_text("Ctrl+N").clicked() {
                            action = Some(HomeAction::NewNote);
                        }
                        if button(ui, Icon::Calendar, "Today's note", false, t).on_hover_text("Ctrl+D").clicked() {
                            action = Some(HomeAction::Daily);
                        }
                    });
                });
                ui.add_space(44.0);

                if !cx.bookmarks.is_empty() {
                    entrance(ui, cx, 2, |ui| {
                        ui.label(RichText::new("Bookmarks").font(Theme::bold(15.0)).color(t.strong));
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                            for rel in &cx.bookmarks {
                                if bookmark_chip(ui, rel, t).clicked() {
                                    action = Some(HomeAction::Open(rel.clone()));
                                }
                            }
                        });
                    });
                    ui.add_space(36.0);
                }

                if let Some(a) = recent(ui, cx, width) {
                    action = Some(a);
                }
                ui.add_space(56.0);
            });
        });
    });
    action
}

/// A bookmarked note as a small pill: star, then name.
fn bookmark_chip(ui: &mut Ui, rel: &str, t: &Theme) -> egui::Response {
    let name = crate::vault::stem_of(rel);
    let galley = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(13.5), t.text);
    let size = vec2(galley.size().x.min(260.0) + 40.0, 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let h = crate::widgets::anim(ui, resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    p.rect(
        rect,
        crate::theme::R_MD as f32,
        crate::theme::mix(t.card, t.card_hover, h),
        egui::Stroke::new(1.0_f32, crate::theme::mix(t.border, t.accent, h * 0.6)),
        egui::StrokeKind::Inside,
    );
    let star = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), vec2(14.0, 14.0));
    crate::widgets::paint_icon(p, star, Icon::StarFill, t.accent);
    let clip = Rect::from_min_max(pos2(rect.left() + 30.0, rect.top()), pos2(rect.right() - 10.0, rect.bottom()));
    p.with_clip_rect(clip).galley(pos2(clip.left(), rect.center().y - galley.size().y / 2.0), galley, t.text);
    let resp = if parent_of(rel).is_empty() { resp } else { resp.on_hover_text(rel.trim_end_matches(".md")) };
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Looks like a search field; opens the quick switcher, which does the real work.
fn find_field(ui: &mut Ui, t: &Theme, width: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 54.0), Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    let radius = CornerRadius::same(R_LG);
    let rest = Shadow { offset: [0, 4], blur: 18, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.3 } else { 0.06 }) };
    let hover = Shadow { offset: [0, 7], blur: 26, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.38 } else { 0.1 }) };
    p.extend(crate::widgets::soft_shadow(rect, radius, rest, hover, h));
    p.rect_filled(rect, radius, mix(t.card, t.card_hover, h));
    p.rect_stroke(rect, radius, Stroke::new(1.0_f32, mix(t.border, t.accent, 0.35 + 0.45 * h)), StrokeKind::Inside);
    let icon = Rect::from_center_size(pos2(rect.left() + 28.0, rect.center().y), vec2(19.0, 19.0));
    paint_icon(p, icon, Icon::Search, mix(t.muted, t.accent, h));
    p.text(pos2(rect.left() + 50.0, rect.center().y), egui::Align2::LEFT_CENTER, "Find or create a note…", FontId::proportional(16.0), t.muted);
    // Shortcut hint, drawn as a key cap.
    let key = p.layout_no_wrap("Ctrl  O".into(), FontId::proportional(12.0), t.muted);
    let kr = Rect::from_center_size(pos2(rect.right() - 20.0 - (key.size().x + 16.0) / 2.0, rect.center().y), key.size() + vec2(16.0, 8.0));
    p.rect_filled(kr, R_SM as f32, mix(t.card, t.bg, 0.5));
    p.rect_stroke(kr, R_SM as f32, Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    p.galley(kr.center() - key.size() / 2.0, key, t.muted);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text("Quick switcher")
}

fn recent(ui: &mut Ui, cx: &HomeCtx, width: f32) -> Option<HomeAction> {
    let t = cx.theme;
    let mut action = None;
    let mut notes: Vec<_> = cx.vault.notes.values().collect();
    notes.sort_by_key(|n| std::cmp::Reverse(n.mtime));

    entrance(ui, cx, 2, |ui| {
        ui.label(RichText::new("Recent").font(Theme::bold(15.0)).color(t.strong));
        ui.add_space(10.0);
        if notes.is_empty() {
            ui.label(RichText::new("No notes yet. Notes are plain Markdown files in your vault folder.").color(t.muted));
            ui.add_space(10.0);
            if button(ui, Icon::Plus, "Create your first note", true, t).clicked() {
                action = Some(HomeAction::NewNote);
            }
        }
    });

    let cols = if width >= 720.0 {
        3
    } else if width >= 460.0 {
        2
    } else {
        1
    };
    let gap = 14.0;
    let cw = ((width - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let ch = 138.0;
    for (row, chunk) in notes.iter().take(9).collect::<Vec<_>>().chunks(cols).enumerate() {
        entrance(ui, cx, 3 + row, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for n in chunk {
                    ui.allocate_ui_with_layout(vec2(cw, ch), Layout::top_down(Align::LEFT), |ui| {
                        let (resp, _) = card(ui, Id::unique(("recent", &n.rel)), t, true, |ui| {
                            let inner = vec2(cw - 32.0, ch - 32.0);
                            ui.set_width(inner.x);
                            ui.set_height(inner.y);
                            ui.spacing_mut().item_spacing.y = 6.0;
                            ui.add(egui::Label::new(RichText::new(&n.name).font(Theme::bold(15.0)).color(t.strong)).truncate());
                            let snip = snippet(&n.content, 220);
                            if !snip.is_empty() {
                                let mut job = LayoutJob::simple(snip, FontId::proportional(13.0), t.muted, inner.x);
                                job.wrap.max_rows = 2;
                                let galley = ui.fonts_mut(|f| f.layout_job(job));
                                ui.label(galley);
                            }
                            ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let folder = parent_of(&n.rel);
                                    if !folder.is_empty() {
                                        let (r, _) = ui.allocate_exact_size(vec2(8.0, 12.0), Sense::hover());
                                        ui.painter().circle_filled(r.center(), 3.0, t.hashed_color(folder.split('/').next().unwrap_or(folder)));
                                        ui.label(RichText::new(folder).size(12.0).color(t.faint));
                                        ui.label(RichText::new("·").size(12.0).color(t.faint));
                                    }
                                    ui.label(RichText::new(relative_time(n.mtime)).size(12.0).color(t.faint));
                                });
                            });
                        });
                        if resp.clicked() {
                            action = Some(HomeAction::Open(n.rel.clone()));
                        }
                    });
                }
            });
            ui.add_space(gap);
        });
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_and_numbers() {
        assert_eq!(snippet("---\na: 1\n---\n# T\n\n- [ ] do **it** [[X]]\n", 50), "do it X");
        assert_eq!(thousands(1234567), "1,234,567");
    }
}
