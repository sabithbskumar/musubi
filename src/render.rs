//! Renders a parsed [`Doc`] with egui. Each paragraph becomes a single galley,
//! so a long note is only a few draw calls, and links are found by hit-testing the galley.

use std::ops::Range;
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, CursorIcon, FontFamily, FontId, Galley, Rect, Sense, Stroke, Ui, pos2};

use crate::markdown::{Block, Doc, Embed, Inlines, LinkTarget, Span, Style};
use crate::media::{Img, Media};
use crate::theme::{Theme, ensure_contrast, with_alpha};
use crate::vault::Vault;
use egui_phosphor::regular as ph;

pub enum Action {
    Open(LinkTarget),
    /// Ctrl- or middle-click on a link.
    OpenInTab(LinkTarget),
    ToggleTask(Range<usize>),
    /// A file to show in the system's viewer, relative to the vault.
    OpenFile(String),
    /// Set a frontmatter property (adding it if new).
    SetProp(String, crate::props::Value),
    RemoveProp(String),
    RenameProp(String, String),
}

/// Find-in-note while reading: matches in the rendered text are highlighted and counted in
/// reading order, and the current one is scrolled into view when `reveal` is set.
pub struct Find {
    pub re: regex::Regex,
    pub current: usize,
    /// Matches seen so far this frame; after rendering, the total.
    pub count: usize,
    pub reveal: bool,
}

pub struct Ctx<'a> {
    pub theme: &'a Theme,
    pub vault: &'a Vault,
    pub media: &'a mut Media,
    /// The note being drawn, for relative paths; inside an embed, the embedded note.
    pub note: String,
    /// How many embeds deep the current block is. Embedded content can't be edited from here.
    pub embed_depth: usize,
    pub scroll_to_line: Option<usize>,
    pub action: Option<Action>,
    pub max_width: Option<f32>,
    /// Ctrl+A: everything is shown selected, and its text gathered here for copying.
    pub select_all: Option<String>,
    pub find: Option<Find>,
    /// Whether hovering a note link reports it in `hover_link` (for a preview) instead of a tooltip.
    pub previews: bool,
    /// The note link under the pointer this frame, and where the pointer is.
    pub hover_link: Option<(String, egui::Pos2)>,
}

impl<'a> Ctx<'a> {
    pub fn new(theme: &'a Theme, vault: &'a Vault, media: &'a mut Media, note: String) -> Self {
        Ctx {
            theme,
            vault,
            media,
            note,
            embed_depth: 0,
            scroll_to_line: None,
            action: None,
            max_width: None,
            select_all: None,
            find: None,
            previews: false,
            hover_link: None,
        }
    }
}

/// Embeds inside embeds stop here, which also stops notes that embed each other.
const MAX_EMBED_DEPTH: usize = 3;

pub fn render_doc(ui: &mut Ui, doc: &Doc, cx: &mut Ctx) {
    if let Some(front) = &doc.front
        && cx.embed_depth == 0
    {
        properties(ui, front, cx);
    }
    if doc.blocks.is_empty() && doc.front.is_none() {
        ui.label(egui::RichText::new("Empty note — press Ctrl+E to start writing.").color(cx.theme.faint).italics());
    }
    render_blocks(ui, &doc.blocks, cx, 0);
    footnotes(ui, &doc.footnotes, cx);
}

fn jump_id(note: &str) -> egui::Id {
    egui::Id::unique(("footnote-jump", note))
}

/// The footnote texts under a rule, numbered as their references are.
fn footnotes(ui: &mut Ui, notes: &[crate::markdown::Footnote], cx: &mut Ctx) {
    if notes.is_empty() {
        return;
    }
    let t = cx.theme;
    ui.add_space(18.0);
    let r = ui.max_rect();
    ui.painter().hline(r.left()..=r.right(), ui.cursor().top(), Stroke::new(1.0_f32, t.border));
    ui.add_space(12.0);
    let jump: Option<String> = ui.ctx().data(|d| d.get_temp(jump_id(&cx.note)));
    for f in notes {
        let row = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let num = egui::RichText::new(format!("{}.", f.number)).color(t.muted).size(t.font_size - 1.0);
            ui.add_sized([22.0 * t.text_scale(), t.font_size + 6.0], egui::Label::new(num));
            ui.vertical(|ui| {
                ui.style_mut().visuals.override_text_color = Some(t.muted);
                render_blocks(ui, &f.blocks, cx, 1);
            });
        });
        if jump.as_deref() == Some(f.label.as_str()) {
            let rect = row.response.rect;
            ui.scroll_to_rect(rect, Some(Align::Center));
            ui.ctx().data_mut(|d| d.remove::<String>(jump_id(&cx.note)));
            // A brief accent flash so the eye finds the footnote after the jump.
            ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(("footnote-flash", &cx.note, &f.label)), ui.input(|i| i.time)));
        }
        let flash: Option<f64> = ui.ctx().data(|d| d.get_temp(egui::Id::unique(("footnote-flash", &cx.note, &f.label))));
        if let Some(at) = flash {
            let age = (ui.input(|i| i.time) - at) as f32;
            if age < 1.2 {
                let a = (1.0 - age / 1.2).powi(2);
                ui.painter().rect_filled(row.response.rect.expand(4.0), crate::theme::R_SM, with_alpha(t.accent, 0.18 * a));
                ui.ctx().request_repaint();
            }
        }
    }
}

/// The note's frontmatter as a list of properties. Values are edited in place: click one to
/// change it, Enter to keep, Esc to drop the change. Lists show as chips and edit as
/// comma-separated text.
fn properties(ui: &mut Ui, front: &str, cx: &mut Ctx) {
    use crate::props::Value;
    let t = cx.theme;
    let props = crate::props::parse_body(front);
    let edit_id = egui::Id::unique(("prop-edit", &cx.note));
    // (key being edited, or "" for a new property's name; text; whether the key itself is edited)
    let mut editing: Option<(String, String, bool)> = ui.ctx().data(|d| d.get_temp(edit_id));
    let before = editing.as_ref().map(|(k, _, is_key)| (k.clone(), *is_key));
    // A field takes the keyboard once, when it opens. Asking every frame took the focus straight
    // back whenever Enter, Escape or a click elsewhere let go of it, so nothing was ever saved.
    let focus_id = edit_id.with("focus");
    let focus_once = |ui: &Ui, r: &egui::Response| {
        if ui.ctx().data_mut(|d| d.remove_temp::<bool>(focus_id)).unwrap_or(false) {
            r.request_focus();
        }
    };
    let mut commit: Option<Action> = None;
    let mut stop = false;
    let open_id = egui::Id::unique(("props-open", &cx.note));
    let mut open = ui.ctx().data(|d| d.get_temp::<bool>(open_id)).unwrap_or(true);
    let head = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 14.0), Sense::hover());
        crate::widgets::paint_chevron(ui.painter(), r.center(), 10.0, if open { 1.0 } else { 0.0 }, t.faint);
        ui.label(egui::RichText::new("Properties").size(t.font_size - 2.0).color(t.faint));
        ui.label(egui::RichText::new(props.len().to_string()).size(t.font_size - 3.0).color(with_alpha(t.faint, 0.7)));
    });
    let head = ui.interact(head.response.rect, open_id.with("head"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    if head.clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(open_id, open));
    }
    if open {
        ui.add_space(4.0);
        let key_w = 130.0_f32.min(ui.available_width() * 0.35);
        for p in &props {
            // The row's own click area goes in first, under its contents: laid on top, it took
            // the clicks meant for the checkbox and the name.
            let row_ui = egui::UiBuilder::new().sense(Sense::click()).id_salt(("prop-row", &cx.note, &p.key));
            let row = ui.scope_builder(row_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.set_min_height(28.0);
                    let editing_key = matches!(&editing, Some((k, _, true)) if *k == p.key);
                    if editing_key {
                        let (_, text, _) = editing.as_mut().unwrap();
                        let r = crate::widgets::edit(
                            ui,
                            egui::TextEdit::singleline(text).desired_width(key_w - 8.0).font(egui::FontId::proportional(t.font_size - 1.5)),
                            egui::Margin::symmetric(4, 2),
                            t,
                        );
                        focus_once(ui, &r);
                        if r.lost_focus() {
                            let new = text.trim().to_string();
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !new.is_empty() && new != p.key {
                                commit = Some(Action::RenameProp(p.key.clone(), new));
                            }
                            stop = true;
                        }
                    } else {
                        let icon = match &p.value {
                            Value::List(_) => ph::LIST_BULLETS,
                            Value::Bool(_) => ph::CHECK_SQUARE,
                            Value::Text(v) if looks_like_date(v) => ph::CALENDAR_BLANK,
                            Value::Text(_) => ph::TEXT_ALIGN_LEFT,
                        };
                        let key = ui.allocate_ui(egui::vec2(key_w, 24.0), |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(egui::RichText::new(icon).font(crate::widgets::icon_font(t.font_size - 2.0)).color(t.faint));
                                ui.add(egui::Label::new(egui::RichText::new(&p.key).size(t.font_size - 1.5).color(t.muted)).truncate());
                            });
                            ui.allocate_space(egui::vec2(ui.available_width(), 0.0));
                        });
                        let key = ui.interact(key.response.rect, egui::Id::unique(("prop-key", &cx.note, &p.key)), Sense::click());
                        if cx.embed_depth == 0 && key.double_clicked() {
                            editing = Some((p.key.clone(), p.key.clone(), true));
                        }
                        key.context_menu(|ui| {
                            crate::widgets::menu_setup(ui);
                            if crate::widgets::menu_item(ui, crate::widgets::Icon::Edit, "Rename property", "", true, false, t).clicked() {
                                editing = Some((p.key.clone(), p.key.clone(), true));
                            }
                            if crate::widgets::menu_item(ui, crate::widgets::Icon::Trash, "Remove property", "", true, true, t).clicked() {
                                commit = Some(Action::RemoveProp(p.key.clone()));
                            }
                        });
                    }
                    let editing_value = matches!(&editing, Some((k, _, false)) if *k == p.key);
                    if editing_value {
                        let (_, text, _) = editing.as_mut().unwrap();
                        let r = crate::widgets::edit(
                            ui,
                            egui::TextEdit::singleline(text)
                                .desired_width(ui.available_width())
                                .font(egui::FontId::proportional(t.font_size - 1.0))
                                .hint_text(if matches!(p.value, Value::List(_)) { "Comma-separated" } else { "Empty" }),
                            egui::Margin::symmetric(4, 2),
                            t,
                        );
                        focus_once(ui, &r);
                        if r.lost_focus() {
                            if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                let v = Value::from_input(text, &p.value);
                                if v != p.value {
                                    commit = Some(Action::SetProp(p.key.clone(), v));
                                }
                            }
                            stop = true;
                        }
                        return;
                    }
                    match &p.value {
                        Value::Bool(b) => {
                            let r = crate::widgets::checkbox(ui, egui::vec2(20.0, 22.0) * t.text_scale(), *b, t);
                            if r.clicked() && cx.embed_depth == 0 {
                                commit = Some(Action::SetProp(p.key.clone(), Value::Bool(!b)));
                            }
                        }
                        Value::List(items) => {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                                for item in items {
                                    let is_tag = p.key == "tags" || p.key == "tag";
                                    let (text, fg, bg) = if is_tag {
                                        let c = t.hashed_color(item.trim_start_matches('#'));
                                        (format!("#{}", item.trim_start_matches('#')), c, with_alpha(c, 0.14))
                                    } else {
                                        (item.clone(), t.text, t.code_bg)
                                    };
                                    let chip = egui::Button::new(egui::RichText::new(text).size(t.font_size - 2.0).color(fg))
                                        .fill(bg)
                                        .stroke(Stroke::NONE)
                                        .corner_radius(crate::theme::R_SM)
                                        .min_size(egui::vec2(0.0, 22.0));
                                    let r = ui.add(chip);
                                    if r.clicked() {
                                        if is_tag {
                                            cx.action = Some(Action::Open(LinkTarget::Tag(item.trim_start_matches('#').to_string())));
                                        } else if let Some(link) = item.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")) {
                                            let target = link.split('|').next().unwrap_or(link);
                                            cx.action = Some(Action::Open(LinkTarget::Wiki(target.to_string())));
                                        }
                                    }
                                }
                            });
                        }
                        Value::Text(v) => {
                            let shown = if v.is_empty() { "Empty" } else { v.as_str() };
                            let color = if v.is_empty() { t.faint } else { t.text };
                            let link = v.strip_prefix("[[").and_then(|l| l.strip_suffix("]]")).map(|l| l.split('|').next().unwrap_or(l).to_string());
                            let url = (v.starts_with("http://") || v.starts_with("https://")).then(|| v.clone());
                            let color = if link.is_some() || url.is_some() { t.link } else { color };
                            let r = ui.add(
                                egui::Label::new(egui::RichText::new(shown).size(t.font_size - 1.0).color(color)).truncate().sense(Sense::click()),
                            );
                            if link.is_some() || url.is_some() {
                                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                                if r.clicked() {
                                    cx.action = Some(Action::Open(match (link, url) {
                                        (Some(l), _) => LinkTarget::Wiki(l),
                                        (_, Some(u)) => LinkTarget::Url(u),
                                        _ => unreachable!(),
                                    }));
                                }
                            } else if r.clicked() && cx.embed_depth == 0 {
                                editing = Some((p.key.clone(), v.clone(), false));
                            }
                        }
                    }
                })
            });
            // Clicking empty space in the row edits the value too (lists and links included).
            let rest = row.response;
            if rest.clicked() && editing.is_none() && cx.embed_depth == 0 && !matches!(p.value, Value::Bool(_)) {
                editing = Some((p.key.clone(), p.value.to_input(), false));
            }
            if rest.contains_pointer() && editing.is_none() {
                ui.painter().rect_filled(rest.rect.expand2(egui::vec2(6.0, 1.0)), crate::theme::R_SM, with_alpha(t.accent, 0.05));
            }
        }
        if cx.embed_depth == 0 {
            if let Some((k, text, _)) = editing.as_mut().filter(|(k, _, _)| k.is_empty()) {
                let _ = k;
                let r = crate::widgets::edit(
                    ui,
                    egui::TextEdit::singleline(text)
                        .desired_width(ui.available_width().min(320.0))
                        .hint_text("name or name: value")
                        .font(egui::FontId::proportional(t.font_size - 1.5)),
                    egui::Margin::symmetric(4, 2),
                    t,
                );
                focus_once(ui, &r);
                if r.lost_focus() {
                    // "name" adds an empty property; "name: value" sets it too, read as the
                    // frontmatter would read it (true/false, [a, b] lists, text).
                    let input = text.trim();
                    let (name, value) = match input.split_once(':') {
                        Some((k, v)) => (k.trim().to_string(), crate::props::parse_body(&format!("x: {}", v.trim())).pop().map(|p| p.value)),
                        None => (input.to_string(), None),
                    };
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.is_empty() && !props.iter().any(|p| p.key == name) {
                        commit = Some(Action::SetProp(name, value.unwrap_or(Value::Text(String::new()))));
                    }
                    stop = true;
                }
            } else {
                let add = ui.add(
                    egui::Button::new(egui::RichText::new(format!("{}  Add property", ph::PLUS)).size(t.font_size - 2.0).color(t.faint))
                        .frame(false)
                        .min_size(egui::vec2(0.0, 24.0)),
                );
                if add.clicked() {
                    editing = Some((String::new(), String::new(), true));
                }
            }
        }
    }
    if stop {
        editing = None;
    }
    if let Some((k, _, is_key)) = &editing
        && before.as_ref() != Some(&(k.clone(), *is_key))
    {
        ui.ctx().data_mut(|d| d.insert_temp(focus_id, true));
    }
    if commit.is_some() {
        cx.action = commit;
    }
    ui.ctx().data_mut(|d| match editing {
        Some(e) => {
            d.insert_temp(edit_id, e);
        }
        None => d.remove::<(String, String, bool)>(edit_id),
    });
    ui.add_space(10.0);
    let r = ui.max_rect();
    ui.painter().hline(r.left()..=r.right(), ui.cursor().top(), Stroke::new(1.0_f32, t.border));
    ui.add_space(14.0);
}

fn looks_like_date(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 10 && b[4] == b'-' && b[7] == b'-' && b[..4].iter().all(u8::is_ascii_digit)
}

fn render_blocks(ui: &mut Ui, blocks: &[Block], cx: &mut Ctx, depth: usize) {
    // Boxed blocks (tables, code) get extra room so their borders don't crowd the text around them.
    let boxed = |b: &Block| matches!(b, Block::Table { .. } | Block::Code { .. });
    for (i, b) in blocks.iter().enumerate() {
        if i > 0 {
            let base = if depth == 0 { 8.0 } else { 3.0 };
            let prev = &blocks[i - 1];
            // A heading already leaves room under its rule.
            let extra = if (boxed(b) && !matches!(prev, Block::Heading { .. })) || boxed(prev) { 6.0 } else { 0.0 };
            ui.add_space(base + extra);
        }
        if depth == 0 && cx.embed_depth == 0 {
            culled_block(ui, i, blocks.len(), b, cx);
        } else {
            render_block(ui, b, cx, depth);
        }
    }
}

/// A top-level block, or just the space it took last time if it's well off screen: long notes
/// otherwise cost a full layout every frame while scrolling. Everything is drawn when it all
/// matters: jumping to a heading, select-all, or a drag selection that may span off-screen text.
fn culled_block(ui: &mut Ui, i: usize, count: usize, b: &Block, cx: &mut Ctx) {
    // Measured again from scratch when the width changes or an image loads.
    let id = egui::Id::unique(("block-heights", &cx.note, ui.available_width().round() as i32, cx.media.generation));
    let mut heights: Vec<f32> = ui.ctx().data_mut(|d| d.get_temp(id)).unwrap_or_default();
    if heights.len() != count {
        heights = vec![f32::NAN; count];
    }
    let top = ui.cursor().top();
    let view = ui.clip_rect().expand2(egui::vec2(0.0, ui.clip_rect().height()));
    let must_draw = cx.scroll_to_line.is_some()
        || cx.select_all.is_some()
        || cx.find.is_some()
        || ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
    let h = heights[i];
    if !must_draw && h.is_finite() && (top + h < view.top() || top > view.bottom()) {
        ui.add_space(h);
        // Moving the cursor alone doesn't count toward the scroll area's content size.
        ui.expand_to_include_y(ui.cursor().top());
        return;
    }
    render_block(ui, b, cx, 0);
    heights[i] = ui.cursor().top() - top;
    ui.ctx().data_mut(|d| d.insert_temp(id, heights));
}

fn render_block(ui: &mut Ui, block: &Block, cx: &mut Ctx, depth: usize) {
    let t = cx.theme;
    match block {
        Block::Heading { level, text, line } => {
            ui.add_space(if *level <= 2 { 10.0 } else { 6.0 });
            let font = FontId::new(t.heading_size(*level), Theme::bold_family());
            let resp = inline(ui, text, font, t.heading[(*level as usize - 1).min(5)], cx);
            if cx.scroll_to_line == Some(*line) {
                ui.scroll_to_rect(resp.rect, Some(Align::TOP));
                cx.scroll_to_line = None;
            }
            if *level <= 2 {
                let r = ui.max_rect();
                let y = resp.rect.bottom() + 4.0;
                ui.painter().hline(r.left()..=r.right(), y, Stroke::new(1.0_f32, t.border));
                ui.add_space(6.0);
            }
        }
        Block::Paragraph(inl) => {
            inline(ui, inl, t.body(), t.text, cx);
        }
        Block::Code { lang, text } => {
            let frame =
                egui::Frame::new().fill(t.code_bg).corner_radius(crate::theme::R_MD).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if !lang.is_empty() {
                        ui.label(egui::RichText::new(lang).size(11.0).color(t.faint));
                    }
                    let job = crate::syntax::job(text, lang, t, t.mono(), t.text, ui.available_width());
                    let mut galley = ui.fonts_mut(|f| f.layout_job(job));
                    select_whole(ui, &mut galley, cx);
                    let at = ui.cursor().min;
                    paint_find(ui, &galley, at, cx);
                    ui.add(egui::Label::new(galley).selectable(true));
                });
            copy_button(ui, frame.response.rect, text, t);
        }
        Block::Quote(blocks) => {
            let resp = ui.horizontal_top(|ui| {
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.style_mut().visuals.override_text_color = Some(t.muted);
                    render_blocks(ui, blocks, cx, depth + 1);
                });
            });
            let r = resp.response.rect;
            ui.painter().vline(r.left() + 3.0, r.top()..=r.bottom(), Stroke::new(3.0_f32, t.accent.linear_multiply(0.7)));
        }
        Block::List { start, items } => {
            // Wide enough for the list's longest number ("10." and on), so it doesn't touch the item.
            let marker_w = start.map_or(0.0, |n| {
                let last = format!("{}.", n + items.len().saturating_sub(1) as u64);
                ui.fonts_mut(|f| f.layout_no_wrap(last, FontId::proportional(t.font_size), t.muted).size().x) + 6.0 * t.text_scale()
            });
            let marker_w = marker_w.max(22.0 * t.text_scale());
            for (i, item) in items.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.add_space(4.0);
                    if let Some((checked, range)) = &item.task {
                        let r = crate::widgets::checkbox(ui, egui::vec2(marker_w, t.font_size + 6.0), *checked, t);
                        if r.clicked() && cx.embed_depth == 0 {
                            cx.action = Some(Action::ToggleTask(range.clone()));
                        }
                    } else {
                        let marker = match start {
                            Some(n) => format!("{}.", n + i as u64),
                            None => ["•", "◦", "▪"][depth.min(2)].to_string(),
                        };
                        let rt = egui::RichText::new(marker).color(t.muted).size(t.font_size);
                        ui.add_sized([marker_w, t.font_size + 6.0], egui::Label::new(rt));
                    }
                    ui.vertical(|ui| {
                        let done = item.task.as_ref().is_some_and(|(c, _)| *c);
                        if done {
                            ui.style_mut().visuals.override_text_color = Some(t.faint);
                        }
                        render_blocks(ui, &item.blocks, cx, depth + 1);
                    });
                });
            }
        }
        Block::Table { header, rows } => {
            // Cells wrap to fit the page; measured here, as the scroll area's width is unlimited.
            let page_w = ui.available_width() - 2.0 * (crate::theme::R_MD as f32);
            // A stable id (widget order shifts as off-screen blocks are skipped), so a table keeps
            // its sideways scroll position.
            let header_text: String = header.iter().flat_map(|c| c.iter().map(|s| s.text.as_str())).collect();
            let id = egui::Id::unique(("table", &cx.note, header_text, rows.len()));
            sideways(ui, id, |ui| {
                // The header band is painted under the frame's border once its height is known, so it
                // runs edge to edge and its top corners follow the border's curve.
                let header_bg = ui.painter().add(egui::Shape::Noop);
                let mut header_bottom = 0.0_f32;
                let frame = egui::Frame::new()
                    .stroke(Stroke::new(1.0_f32, t.border))
                    .corner_radius(crate::theme::R_MD)
                    // Every stripe sits 6px from the border on the sides and bottom, and its 2px corner
                    // radius plus that 6px matches the border's 8px radius. egui draws stripes 2px wider
                    // than the row on each side, so the side padding is 2px larger to show the same gap.
                    // The header band touches the top border, so there is no top padding.
                    .inner_margin({
                        let gap = crate::theme::R_MD as i8 - 2;
                        egui::Margin { left: gap + 2, right: gap + 2, top: 0, bottom: gap }
                    })
                    .show(ui, |ui| {
                        let cols = header.len().max(1) as f32;
                        let prev = cx.max_width.replace(((page_w - 28.0 * cols) / cols).max(80.0));
                        // Each cell carries its own padding, so text never touches the stripe edges.
                        let cell = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                            egui::Frame::new().inner_margin(egui::Margin::symmetric(14, 7)).show(ui, |ui| add(ui)).response.rect
                        };
                        // Body rows alternate starting unshaded, so the first row reads apart from the header.
                        let stripe = t.table_stripe;
                        egui::Grid::new(ui.next_auto_id())
                            .with_row_color(move |r, _| (r >= 2 && r % 2 == 0).then_some(stripe))
                            .spacing([0.0, 0.0])
                            .min_col_width(0.0)
                            .show(ui, |ui| {
                                for c in header {
                                    let font = FontId::new(t.font_size, Theme::bold_family());
                                    let r = cell(ui, &mut |ui| {
                                        inline(ui, c, font.clone(), t.strong, cx);
                                    });
                                    header_bottom = header_bottom.max(r.bottom());
                                }
                                ui.end_row();
                                for row in rows {
                                    for c in row {
                                        cell(ui, &mut |ui| {
                                            inline(ui, c, t.body(), t.text, cx);
                                        });
                                    }
                                    ui.end_row();
                                }
                            });
                        cx.max_width = prev;
                    });
                let outer = frame.response.rect;
                let band = Rect::from_min_max(outer.min, pos2(outer.max.x, header_bottom));
                let radius = egui::CornerRadius { nw: crate::theme::R_MD, ne: crate::theme::R_MD, sw: 0, se: 0 };
                ui.painter().set(
                    header_bg,
                    egui::Shape::Vec(vec![
                        egui::Shape::rect_filled(band, radius, t.table_header),
                        egui::Shape::hline(band.x_range(), band.bottom() - 0.5, Stroke::new(1.0_f32, t.border)),
                    ]),
                );
            });
        }
        Block::Rule => {
            ui.add_space(4.0);
            let r = ui.max_rect();
            let y = ui.cursor().top();
            ui.painter().hline(r.left()..=r.right(), y, Stroke::new(1.0_f32, t.border));
            ui.add_space(6.0);
        }
        Block::Callout { kind, title, fold, blocks, offset } => callout(ui, kind, title, *fold, blocks, *offset, cx, depth),
        Block::Embed(e) => embed(ui, e, cx, depth),
        Block::Math(src) => display_math(ui, src, cx),
    }
}

fn display_math(ui: &mut Ui, src: &str, cx: &mut Ctx) {
    let t = cx.theme;
    let nodes = crate::math::parse(src);
    let size = t.font_size * 1.2;
    let color = ui.style().visuals.override_text_color.unwrap_or(t.text);
    let b = ui.fonts_mut(|f| {
        let mut lay = |job| f.layout_job(job);
        let mut l = crate::math::Layout { fonts: &mut lay, color, error: t.danger };
        l.list(&nodes, size, true, false)
    });
    let pad = 6.0;
    let avail = ui.available_width();
    let draw = |ui: &mut Ui| {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(avail.max(b.w), b.asc + b.desc + pad * 2.0), Sense::hover());
        let x = if b.w > avail { rect.left() } else { rect.center().x - b.w / 2.0 };
        b.paint(ui.painter(), pos2(x, rect.top() + pad + b.asc), color);
        resp.context_menu(|ui| {
            crate::widgets::menu_setup(ui);
            if crate::widgets::menu_item(ui, crate::widgets::Icon::Copy, "Copy LaTeX", "", true, false, t).clicked() {
                ui.ctx().copy_text(src.to_string());
            }
        });
    };
    if b.w > avail {
        sideways(ui, egui::Id::unique(("math", src)), draw);
    } else {
        draw(ui);
    }
}

/// Content that may be wider than the page (tables, long formulas) scrolls sideways instead of
/// being cut off. Only sideways scrolling (touchpad, Shift + wheel) moves it: egui would
/// otherwise turn the vertical wheel sideways too, and the page would stop scrolling over it.
fn sideways(ui: &mut Ui, id: egui::Id, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        ui.style_mut().always_scroll_the_only_direction = false;
        egui::ScrollArea::horizontal().id_salt(id).show(ui, add);
    });
}

/// Color and icon for a callout type, including its common aliases. Unknown types look like notes.
fn callout_style(kind: &str) -> (u32, &'static str) {
    match kind {
        "abstract" | "summary" | "tldr" => (0x06b6d4, ph::CLIPBOARD_TEXT),
        "info" => (0x3b82f6, ph::INFO),
        "todo" => (0x3b82f6, ph::CHECK_CIRCLE),
        "tip" | "hint" | "important" => (0x14b8a6, ph::FIRE),
        "success" | "check" | "done" => (0x22c55e, ph::CHECK),
        "question" | "help" | "faq" => (0xeab308, ph::QUESTION),
        "warning" | "caution" | "attention" => (0xf97316, ph::WARNING),
        "failure" | "fail" | "missing" => (0xef4444, ph::X),
        "danger" | "error" => (0xef4444, ph::LIGHTNING),
        "bug" => (0xef4444, ph::BUG),
        "example" => (0x8b5cf6, ph::LIST_BULLETS),
        "quote" | "cite" => (0x9ca3af, ph::QUOTES),
        _ => (0x3b82f6, ph::PENCIL_SIMPLE),
    }
}

#[allow(clippy::too_many_arguments)]
fn callout(ui: &mut Ui, kind: &str, title: &Inlines, fold: Option<bool>, blocks: &[Block], offset: usize, cx: &mut Ctx, depth: usize) {
    let t = cx.theme;
    let (rgb, icon) = callout_style(kind);
    let base = Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    let toward = if t.dark { Color32::WHITE } else { Color32::BLACK };
    let ink = ensure_contrast(base, t.bg, toward, 4.5);
    let id = egui::Id::unique(("callout", &cx.note, cx.embed_depth, offset));
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, fold.unwrap_or(true));
    if fold.is_none() {
        state.set_open(true);
    }
    let openness = state.openness(ui.ctx());
    let frame = egui::Frame::new()
        .fill(with_alpha(base, if t.dark { 0.12 } else { 0.08 }))
        .stroke(Stroke::new(1.0_f32, with_alpha(base, 0.28)))
        .corner_radius(crate::theme::R_MD)
        .inner_margin(egui::Margin::symmetric(14, 10));
    let mut clicked = false;
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        let row = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let h = t.font_size * 1.45;
            let (r, _) = ui.allocate_exact_size(egui::vec2(t.font_size + 2.0, h), Sense::hover());
            crate::widgets::paint_glyph(ui.painter(), r.center(), t.font_size + 1.0, icon, ink, 0.0);
            let fallback;
            let title = if title.is_empty() {
                let mut name = kind.to_string();
                if let Some(c) = name.get_mut(..1) {
                    c.make_ascii_uppercase();
                }
                fallback = vec![Span { text: name, style: Style::default(), link: None }];
                &fallback
            } else {
                title
            };
            let reserve = if fold.is_some() { 24.0 } else { 0.0 };
            let prev = cx.max_width.replace((ui.available_width() - reserve).max(40.0));
            inline(ui, title, FontId::new(t.font_size, Theme::bold_family()), ink, cx);
            cx.max_width = prev;
            if fold.is_some() {
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0, h), Sense::hover());
                crate::widgets::paint_chevron(ui.painter(), r.center(), 12.0, openness, ink);
            }
        });
        if fold.is_some() {
            let resp = ui.interact(row.response.rect, id.with("header"), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            clicked = resp.clicked();
        }
        if !blocks.is_empty() {
            state.show_body_unindented(ui, |ui| {
                ui.add_space(6.0);
                render_blocks(ui, blocks, cx, depth + 1);
            });
        }
    });
    if clicked {
        let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, fold.unwrap_or(true));
        state.toggle(ui);
        state.store(ui.ctx());
    }
}

fn embed(ui: &mut Ui, e: &Embed, cx: &mut Ctx, depth: usize) {
    let t = cx.theme;
    let name = e.name();
    if crate::media::is_image(name) {
        if name.contains("://") {
            // Images on the web aren't downloaded; show where they are instead.
            return file_chip(ui, ph::IMAGE, &e.target, Some(Action::Open(LinkTarget::Url(e.target.clone()))), t.link, cx);
        }
        let Some(rel) = cx.vault.resolve_file(name, &cx.note) else {
            return file_chip(ui, ph::IMAGE_BROKEN, &format!("{name} — not found"), None, t.unresolved, cx);
        };
        return image(ui, e, &rel, cx);
    }
    let ext = name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase());
    let note_like = ext.as_deref().is_none_or(|x| x == "md" || cx.vault.resolve_file(name, &cx.note).is_none());
    if e.wiki && note_like {
        return note_embed(ui, e, cx, depth);
    }
    match cx.vault.resolve_file(name, &cx.note) {
        Some(rel) => file_chip(ui, ph::PAPERCLIP, name, Some(Action::OpenFile(rel)), t.link, cx),
        None if name.contains("://") => file_chip(ui, ph::LINK, name, Some(Action::Open(LinkTarget::Url(name.into()))), t.link, cx),
        None => file_chip(ui, ph::FILE_DASHED, &format!("{name} — not found"), None, t.unresolved, cx),
    }
}

/// One line with an icon, for embeds that can't be shown in place.
fn file_chip(ui: &mut Ui, icon: &str, label: &str, action: Option<Action>, color: Color32, cx: &mut Ctx) {
    let t = cx.theme;
    let resp = egui::Frame::new()
        .fill(t.code_bg)
        .corner_radius(crate::theme::R_SM)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(egui::RichText::new(icon).font(crate::widgets::icon_font(t.font_size)).color(color));
                ui.label(egui::RichText::new(label).color(color).size(t.font_size - 1.0));
            });
        })
        .response;
    if let Some(action) = action {
        let resp = ui.interact(resp.rect, ui.next_auto_id(), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        if resp.clicked() {
            cx.action = Some(action);
        }
    }
}

fn image(ui: &mut Ui, e: &Embed, rel: &str, cx: &mut Ctx) {
    let t = cx.theme;
    let avail = ui.available_width();
    let abs = cx.vault.abs(rel);
    // The size it is drawn at, from its real size in pixels: the size asked for in the link, or
    // its own, never wider than the page.
    let fit = |[pw, high]: [usize; 2]| {
        let (pw, high) = (pw as f32, high as f32);
        let w = match (e.width, e.height) {
            (Some(w), _) => w,
            (None, Some(h)) => h * pw / high,
            (None, None) => pw,
        }
        .min(avail)
        .max(1.0);
        egui::vec2(w, w * high / pw)
    };
    match cx.media.image(ui.ctx(), &abs) {
        Img::Loading(known) => {
            // Shown before: the same space as then, so nothing around it moves.
            let size = known.map(fit).unwrap_or_else(|| {
                let w = e.width.unwrap_or(avail).min(avail);
                egui::vec2(w, e.height.unwrap_or((w * 0.5).min(240.0)))
            });
            let (r, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(r, crate::theme::R_MD, t.code_bg);
            egui::Spinner::new().size(18.0).color(t.faint).paint_at(ui, Rect::from_center_size(r.center(), egui::vec2(18.0, 18.0)));
        }
        Img::Failed(err) => {
            let label = format!("{} — {}", rel.rsplit('/').next().unwrap_or(rel), err);
            file_chip(ui, ph::IMAGE_BROKEN, &label, Some(Action::OpenFile(rel.to_string())), t.unresolved, cx);
        }
        Img::Ready(tex, px) => {
            let size = fit(*px);
            let img =
                egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size)).corner_radius(crate::theme::R_SM).sense(Sense::click());
            let resp = ui.add(img);
            let tip = if e.alt.is_empty() { rel.to_string() } else { e.alt.clone() };
            let resp = resp.on_hover_cursor(CursorIcon::PointingHand).on_hover_text_at_pointer(format!("{tip}\nClick to open"));
            if resp.clicked() {
                cx.action = Some(Action::OpenFile(rel.to_string()));
            }
        }
    }
}

fn note_embed(ui: &mut Ui, e: &Embed, cx: &mut Ctx, depth: usize) {
    let t = cx.theme;
    let (name, section) = match e.target.split_once('#') {
        Some((n, s)) => (n.trim(), Some(s.trim())),
        None => (e.target.trim(), None),
    };
    let rel = if name.is_empty() { Some(cx.note.clone()) } else { cx.vault.resolve(name) };
    let Some(rel) = rel else {
        let label = format!("{name} — no such note, click to create it");
        return file_chip(ui, ph::FILE_DASHED, &label, Some(Action::Open(LinkTarget::Wiki(name.to_string()))), t.unresolved, cx);
    };
    // A note can't show itself whole, and nesting stops after a few levels.
    if cx.embed_depth >= MAX_EMBED_DEPTH || (rel == cx.note && section.is_none()) {
        return file_chip(ui, ph::FILE_TEXT, &e.target, Some(Action::Open(LinkTarget::Wiki(e.target.clone()))), t.link, cx);
    }
    let doc = cx.media.doc(cx.vault, &rel, section);
    let title = match section {
        Some(s) => format!("{} › {}", crate::vault::stem_of(&rel), s.trim_start_matches('^')),
        None => crate::vault::stem_of(&rel).to_string(),
    };
    let resp = egui::Frame::new()
        .fill(with_alpha(t.code_bg, 0.45))
        .corner_radius(crate::theme::R_MD)
        .inner_margin(egui::Margin { left: 16, right: 14, top: 10, bottom: 12 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let head = ui
                .horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(egui::RichText::new(ph::FILE_TEXT).font(crate::widgets::icon_font(t.font_size - 2.0)).color(t.faint));
                    ui.label(egui::RichText::new(&title).size(t.font_size - 2.0).color(t.faint));
                    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), Sense::hover());
                    r
                })
                .response;
            let open = ui.interact(head.rect, ui.next_auto_id(), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            if open.clicked() {
                cx.action = Some(Action::Open(LinkTarget::Wiki(e.target.clone())));
            }
            ui.add_space(4.0);
            if doc.blocks.is_empty() {
                let msg = if section.is_some() { "That section isn't in the note." } else { "This note is empty." };
                ui.label(egui::RichText::new(msg).color(t.faint).italics());
                return;
            }
            let note = std::mem::replace(&mut cx.note, rel.clone());
            let scroll = cx.scroll_to_line.take();
            cx.embed_depth += 1;
            render_blocks(ui, &doc.blocks, cx, depth + 1);
            cx.embed_depth -= 1;
            cx.scroll_to_line = scroll;
            cx.note = note;
        })
        .response;
    let r = resp.rect;
    ui.painter().vline(r.left() + 1.0, r.top() + 2.0..=r.bottom() - 2.0, Stroke::new(2.0_f32, with_alpha(t.accent, 0.6)));
}

/// Lays out a run of styled spans as one galley; handles hover + click on links.
fn inline(ui: &mut Ui, spans: &Inlines, font: FontId, color: Color32, cx: &mut Ctx) -> egui::Response {
    let t = cx.theme;
    let color = ui.style().visuals.override_text_color.unwrap_or(color);
    let mut job = LayoutJob::default();
    job.wrap.max_width = match cx.max_width {
        Some(w) => w.min(ui.available_width().max(w)),
        None => ui.available_width(),
    };
    let mut links: Vec<(Range<usize>, &LinkTarget)> = Vec::new();

    for s in spans {
        if s.style.math {
            crate::math::append_inline(&mut job, &s.text, font.size * 1.05, color, font.size * 1.45);
            continue;
        }
        let mut f = TextFormat { font_id: font.clone(), color, ..Default::default() };
        f.line_height = Some(font.size * 1.45);
        if s.style.bold && font.family == FontFamily::Proportional {
            f.font_id.family = Theme::bold_family();
            f.color = if color == t.text { t.strong } else { color };
        }
        f.italics = s.style.italic;
        if s.style.strike {
            f.strikethrough = Stroke::new(1.0_f32, color);
        }
        if s.style.code {
            f.font_id = FontId::monospace(font.size * 0.9);
            f.background = t.code_bg;
            f.color = t.code;
        }
        if s.style.highlight {
            f.background = t.highlight_bg;
        }
        if s.style.sup {
            f.font_id = FontId::new(font.size * 0.72, font.family.clone());
            f.valign = Align::TOP;
        }
        if let Some(link) = &s.link {
            match link {
                LinkTarget::Wiki(target) => {
                    let exists = cx.vault.resolve(target).is_some();
                    f.color = if exists { t.link } else { t.unresolved };
                    if !exists {
                        f.underline = Stroke::new(1.0_f32, t.unresolved.linear_multiply(0.5));
                    }
                }
                LinkTarget::Url(_) => {
                    f.color = t.link;
                    f.underline = Stroke::new(1.0_f32, t.link.linear_multiply(0.6));
                }
                LinkTarget::Tag(tag) => {
                    let c = t.hashed_color(tag);
                    f.color = c;
                    f.background = crate::theme::with_alpha(c, 0.14);
                }
                LinkTarget::Footnote(_) => f.color = t.link,
            }
            if s.style.icon {
                // Glyphs from the icon font have their own metrics, so an underline would sit at a
                // different height than the text's.
                f.underline = Stroke::NONE;
                f.italics = false;
            }
            let start = job.text.len();
            job.append(&s.text, 0.0, f);
            links.push((start..job.text.len(), link));
        } else {
            job.append(&s.text, 0.0, f);
        }
    }

    let mut galley: Arc<Galley> = ui.fonts_mut(|f| f.layout_job(job));
    select_whole(ui, &mut galley, cx);
    // Dragging selects text across paragraphs, as with egui's labels; a click still opens a link.
    let sense = if ui.input(|i| i.has_touch_screen()) { Sense::click() } else { Sense::click_and_drag() } - Sense::FOCUSABLE;
    let (rect, resp) = ui.allocate_exact_size(galley.size(), sense);

    let mut over_link = false;
    if !links.is_empty()
        && let Some(pos) = resp.hover_pos()
    {
        let cursor = galley.cursor_from_pos(pos - rect.min);
        let byte = galley.text().char_indices().nth(cursor.index.0).map(|(b, _)| b).unwrap_or(usize::MAX);
        // Make sure the pointer is actually over a glyph row, not past the end of a line.
        let row_hit = galley.rows.iter().any(|r| {
            let rr = r.rect().translate(rect.min.to_vec2());
            rr.contains(pos)
        });
        if row_hit && let Some((_, link)) = links.iter().find(|(r, _)| r.contains(&byte)) {
            over_link = true;
            let tip = match link {
                LinkTarget::Wiki(w) => w.clone(),
                LinkTarget::Url(u) => u.clone(),
                LinkTarget::Tag(tg) => format!("Search #{tg}"),
                LinkTarget::Footnote(_) => "Go to footnote".into(),
            };
            match link {
                // Note links show a preview of the note instead of a tooltip.
                LinkTarget::Wiki(w) if cx.previews => cx.hover_link = Some((w.clone(), pos)),
                _ => {
                    resp.clone().on_hover_text_at_pointer(tip);
                }
            }
            let ctrl = ui.input(|i| i.modifiers.command);
            if let LinkTarget::Footnote(label) = link {
                if resp.clicked() {
                    ui.ctx().data_mut(|d| d.insert_temp(jump_id(&cx.note), label.clone()));
                    ui.ctx().request_repaint();
                }
            } else if resp.middle_clicked() || (resp.clicked() && ctrl) {
                cx.action = Some(Action::OpenInTab((*link).clone()));
            } else if resp.clicked() {
                cx.action = Some(Action::Open((*link).clone()));
            }
        }
    }
    paint_find(ui, &galley, rect.min, cx);
    // Hover is decided from last frame's layout. On the first frame of another note, a paragraph
    // reusing the id of one that was under the pointer is "hovered" wherever it now is, and the
    // selection code would show the text cursor for it; keep whatever cursor was set before.
    let stale_hover = resp.hovered() && !resp.dragged() && resp.hover_pos().is_some_and(|p| !rect.contains(p));
    let cursor_before = ui.ctx().output(|o| o.cursor_icon);
    egui::text_selection::LabelSelectionState::label_text_selection(ui, &resp, rect.min, galley, color, Stroke::NONE);
    if stale_hover {
        ui.ctx().set_cursor_icon(cursor_before);
    }
    // After the selection code, which sets the text cursor over any selectable text.
    if over_link && !resp.dragged() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        let pass = ui.ctx().cumulative_pass_nr();
        ui.ctx().with_plugin(|p: &mut LinkCursor| p.pass = Some(pass));
    }
    resp
}

/// Keeps the hand cursor over a link while it's pressed. egui's text selection takes a press on
/// selectable text as the start of a drag, and at the end of the frame shows the text cursor for
/// it until the button is released, over the hand the link asked for. This plugin runs after
/// egui's (plugins run in the order they're added) and puts the hand back on frames where a link
/// was under the pointer and the press hadn't turned into a drag.
#[derive(Default)]
pub struct LinkCursor {
    /// The pass on which a link was last under the pointer.
    pass: Option<u64>,
}

impl egui::Plugin for LinkCursor {
    fn debug_name(&self) -> &'static str {
        "link-cursor"
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        if self.pass == Some(ui.ctx().cumulative_pass_nr()) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
    }
}

/// Highlights find matches in a laid-out galley at `origin`, counting them in reading order.
fn paint_find(ui: &Ui, galley: &Galley, origin: egui::Pos2, cx: &mut Ctx) {
    let Some(f) = &mut cx.find else { return };
    let text = galley.text();
    let mut chars = text.char_indices().map(|(b, _)| b).enumerate().peekable();
    let mut char_at = |byte: usize| {
        // Matches arrive in order, so one forward walk turns byte offsets into char indices.
        let mut last = 0;
        while let Some((ci, b)) = chars.peek().copied() {
            if b >= byte {
                return ci;
            }
            last = ci + 1;
            chars.next();
        }
        last
    };
    for m in f.re.find_iter(text) {
        if m.as_str().is_empty() {
            continue;
        }
        let (a, b) = (char_at(m.start()), char_at(m.end()));
        let pa = galley.pos_from_cursor(egui::text::CCursor::new(a));
        let pb = galley.pos_from_cursor(egui::text::CCursor::new(b));
        let rects = if (pa.top() - pb.top()).abs() < 1.0 {
            vec![Rect::from_min_max(pa.min, pos2(pb.left(), pa.bottom()))]
        } else {
            let row_end = galley.rect.right();
            vec![Rect::from_min_max(pa.min, pos2(row_end, pa.bottom())), Rect::from_min_max(pos2(0.0, pb.top()), pos2(pb.left(), pb.bottom()))]
        };
        let current = f.count == f.current;
        let t = cx.theme;
        for r in rects {
            let r = r.translate(origin.to_vec2()).expand2(egui::vec2(1.0, 0.0));
            if current {
                ui.painter().rect(r, 3.0, with_alpha(t.accent, 0.45), Stroke::new(1.5_f32, t.accent), egui::StrokeKind::Outside);
                if f.reveal {
                    ui.scroll_to_rect(r.expand(40.0), Some(Align::Center));
                    f.reveal = false;
                }
            } else {
                ui.painter().rect_filled(r, 3.0, t.highlight_bg);
            }
        }
        f.count += 1;
    }
}

/// A copy button in a code block's top-right corner, shown while the pointer is over the block.
fn copy_button(ui: &mut Ui, block: Rect, text: &str, t: &Theme) {
    let hovered = ui.rect_contains_pointer(block);
    let id = egui::Id::unique(("copy-code", block.min.x as i32, text.len(), text.get(..text.len().min(32))));
    let a = ui.ctx().animate_bool_with_time(id.with("show"), hovered, 0.12);
    if a <= 0.01 {
        return;
    }
    let r = Rect::from_min_size(pos2(block.right() - 34.0, block.top() + 6.0), egui::vec2(28.0, 26.0));
    let resp = ui.interact(r, id, Sense::click());
    let copied_at: Option<f64> = ui.ctx().data(|d| d.get_temp(id.with("copied")));
    let now = ui.input(|i| i.time);
    let copied = copied_at.is_some_and(|at| now - at < 1.5);
    let p = ui.painter();
    let fill = if resp.hovered() { t.card_hover } else { t.card };
    p.rect(r, crate::theme::R_SM, with_alpha(fill, a), Stroke::new(1.0_f32, with_alpha(t.border, a)), egui::StrokeKind::Inside);
    let glyph = if copied { ph::CHECK } else { ph::COPY };
    let color = if copied { t.accent } else { t.muted };
    crate::widgets::paint_glyph(p, r.center(), 15.0, glyph, with_alpha(color, a), 0.0);
    let resp = resp.on_hover_text(if copied { "Copied" } else { "Copy code" }).on_hover_cursor(CursorIcon::PointingHand);
    if resp.clicked() {
        ui.ctx().copy_text(text.to_string());
        ui.ctx().data_mut(|d| d.insert_temp(id.with("copied"), now));
    }
    if copied {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
}

/// Under select-all, paints `galley` selected and adds its text to what Ctrl+C copies.
fn select_whole(ui: &Ui, galley: &mut Arc<Galley>, cx: &mut Ctx) {
    let Some(text) = &mut cx.select_all else { return };
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(galley.text());
    let all = egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(galley.text().chars().count()));
    egui::text_selection::visuals::paint_text_selection(galley, ui.visuals(), &all, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws a note using every block type in a headless egui context, over several frames so
    /// images finish decoding. Catches panics in layout code that unit tests don't reach.
    #[test]
    fn renders_everything_headless() {
        let dir = std::env::temp_dir().join(format!("musubi-render-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("img")).unwrap();
        image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 30, 255])).save(dir.join("img/red.png")).unwrap();
        std::fs::write(dir.join("broken.png"), b"not a png").unwrap();
        std::fs::write(dir.join("Other.md"), "# Part\nembedded text ^blk\n\n## Next\nmore ![[Main]]\n").unwrap();
        let main = r#"---
tags: [one, two]
done: true
due: 2026-01-02
link: "[[Other]]"
---
# Title
A footnote[^n] and code:

```rust
fn main() { println!("hi"); } // text
```

[^n]: The **note** text.

> [!warning]- Folded **title**
> body with $x^2$
> > [!bug]
> > nested

![[red.png|20]] ![[broken.png]] ![[missing.png]] ![](img/red.png) ![[Other#Part]] ![[Other#^blk]] ![[Other]] ![[Nope]] ![[file.pdf]]

Inline $\frac{a+b}{c} \sqrt{x} \hat{y} \mathbb{R}$ and \(not math\).

$$
\sum_{i=1}^{n} \int_0^\infty e^{-x^2} dx = \left( \frac{\sqrt[3]{\pi}}{2} \right) \begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}
\begin{cases} a & x > 0 \\ b \end{cases} \vec{v} \bar{z} \tilde{n} \ddot{q} \underline{u} \binom{n}{k} \Big( \Bigg\{ \langle \lfloor \| \unknown
$$

$$\begin{aligned} a &= b + c \\ d &= e \end{aligned}$$
"#;
        std::fs::write(dir.join("Main.md"), main).unwrap();
        let vault = crate::vault::Vault::open(dir.clone()).unwrap();
        assert!(vault.files.contains("img/red.png"));
        assert_eq!(vault.resolve_file("red.png", "Main.md").as_deref(), Some("img/red.png"));
        assert_eq!(vault.resolve_file("../img/red.png", "sub/Note.md").as_deref(), Some("img/red.png"));

        let doc = crate::markdown::parse(main);
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut media = Media::default();
        let find = regex::Regex::new("(?i)text").unwrap();
        for dark in [true, false] {
            let theme = Theme::new(dark, crate::theme::Accent::default().color(), 15.0, None);
            for _ in 0..30 {
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    media.poll(&ui.ctx().clone());
                    egui::CentralPanel::default().show(ui, |ui| {
                        let mut cx = Ctx::new(&theme, &vault, &mut media, "Main.md".into());
                        cx.scroll_to_line = Some(0);
                        cx.find = Some(Find { re: find.clone(), current: 0, count: 0, reveal: true });
                        render_doc(ui, &doc, &mut cx);
                    });
                })
                .drop_without_applying_deltas();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        // The good image decoded, the broken one failed. Images are cached by the path drawing
        // asks for, under the vault's real root (`dir` may be another spelling of it, as on macOS).
        assert!(matches!(media.image(&ctx, &vault.abs("img/red.png")), Img::Ready(_, [40, 20])));
        assert!(matches!(media.image(&ctx, &vault.abs("broken.png")), Img::Failed(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
