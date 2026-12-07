//! Hand-drawn vector icons and small animated widgets shared across the UI.

use egui::epaint::{CornerRadius, StrokeKind};
use std::sync::Arc;

use egui::{Color32, FontId, Galley, Id, Painter, Pos2, Rect, Response, Sense, Shadow, Shape, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::{R_LG, R_MD, R_SM, Theme, mix, with_alpha};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Home,
    Files,
    Search,
    Tag,
    Graph,
    Calendar,
    Plus,
    Sun,
    Moon,
    Palette,
    Command,
    Focus,
    File,
    Folder,
    Back,
    Forward,
    PanelLeft,
    PanelRight,
    Edit,
    Book,
    Split,
    Clock,
    Link,
    FolderPlus,
    Outline,
    Trash,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Bold,
    Italic,
    Code,
    OpenNote,
    ListBullets,
    ListNumbers,
    Task,
    Quote,
    H1,
    H2,
    H3,
    Table,
    CodeBlock,
    Callout,
    Divider,
    Strike,
    Highlight,
    Paragraph,
    Format,
    Insert,
    Keyboard,
    Settings,
    Close,
    Star,
    /// The star drawn solid, for a bookmarked note.
    StarFill,
    Pdf,
    Image,
    ArrowUp,
    ArrowDown,
    Replace,
    /// No icon: a segmented control made only of these shows text alone.
    None,
}

impl Icon {
    /// Glyph in the Phosphor icon font (regular weight).
    pub fn glyph(self) -> &'static str {
        use egui_phosphor::regular as ph;
        match self {
            Icon::Home => ph::HOUSE,
            Icon::Files => ph::FILES,
            Icon::Search => ph::MAGNIFYING_GLASS,
            Icon::Tag => ph::TAG,
            Icon::Graph => ph::GRAPH,
            Icon::Calendar => ph::CALENDAR_BLANK,
            Icon::Plus => ph::PLUS,
            Icon::Sun => ph::SUN,
            Icon::Moon => ph::MOON,
            Icon::Palette => ph::PALETTE,
            Icon::Command => ph::COMMAND,
            Icon::Focus => ph::CORNERS_OUT,
            Icon::File => ph::FILE_TEXT,
            Icon::Folder => ph::FOLDER,
            Icon::Back => ph::ARROW_LEFT,
            Icon::Forward => ph::ARROW_RIGHT,
            Icon::PanelLeft => ph::SIDEBAR,
            Icon::PanelRight => ph::SIDEBAR_SIMPLE,
            Icon::Edit => ph::PENCIL_SIMPLE,
            Icon::Book => ph::BOOK_OPEN,
            Icon::Split => ph::COLUMNS,
            Icon::Clock => ph::CLOCK,
            Icon::Link => ph::LINK_SIMPLE,
            Icon::FolderPlus => ph::FOLDER_PLUS,
            Icon::Outline => ph::LIST_BULLETS,
            Icon::Trash => ph::TRASH,
            Icon::Cut => ph::SCISSORS,
            Icon::Copy => ph::COPY,
            Icon::Paste => ph::CLIPBOARD,
            Icon::SelectAll => ph::SELECTION_ALL,
            Icon::Bold => ph::TEXT_B,
            Icon::Italic => ph::TEXT_ITALIC,
            Icon::Code => ph::CODE,
            Icon::OpenNote => ph::ARROW_SQUARE_OUT,
            Icon::ListBullets => ph::LIST_BULLETS,
            Icon::ListNumbers => ph::LIST_NUMBERS,
            Icon::Task => ph::CHECK_SQUARE,
            Icon::Quote => ph::QUOTES,
            Icon::H1 => ph::TEXT_H_ONE,
            Icon::H2 => ph::TEXT_H_TWO,
            Icon::H3 => ph::TEXT_H_THREE,
            Icon::Table => ph::TABLE,
            Icon::CodeBlock => ph::CODE_BLOCK,
            Icon::Callout => ph::INFO,
            Icon::Divider => ph::MINUS,
            Icon::Strike => ph::TEXT_STRIKETHROUGH,
            Icon::Highlight => ph::HIGHLIGHTER,
            Icon::Paragraph => ph::PARAGRAPH,
            Icon::Format => ph::TEXT_AA,
            Icon::Insert => ph::PLUS_SQUARE,
            Icon::Keyboard => ph::KEYBOARD,
            Icon::Settings => ph::GEAR_SIX,
            Icon::Close => ph::X,
            Icon::Star | Icon::StarFill => ph::STAR,
            Icon::Pdf => ph::FILE_PDF,
            Icon::Image => ph::IMAGE,
            Icon::ArrowUp => ph::ARROW_UP,
            Icon::ArrowDown => ph::ARROW_DOWN,
            Icon::Replace => ph::SWAP,
            Icon::None => "",
        }
    }
}

pub fn icon_font(size: f32) -> FontId {
    FontId::new(size, crate::theme::icon_family())
}

/// Paints `icon` centered in `rect`. Centering uses the glyph's visible bounds, not its
/// line box, so icons line up optically with text and with each other at every size.
pub fn paint_icon(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    if icon == Icon::StarFill {
        let font = FontId::new(rect.height(), crate::theme::icon_fill_family());
        let galley = p.layout_no_wrap(icon.glyph().to_string(), font, color);
        let pos = rect.center() - galley.mesh_bounds.center().to_vec2();
        p.galley(pos, galley, color);
        return;
    }
    paint_glyph(p, rect.center(), rect.height(), icon.glyph(), color, 0.0);
}

pub fn paint_glyph(p: &Painter, center: Pos2, size: f32, glyph: &str, color: Color32, angle: f32) {
    let galley = p.layout_no_wrap(glyph.to_string(), icon_font(size), color);
    let vis = galley.mesh_bounds.center().to_vec2();
    let (s, c) = angle.sin_cos();
    let rotated = vec2(vis.x * c - vis.y * s, vis.x * s + vis.y * c);
    let pos = center - rotated;
    p.add(egui::epaint::TextShape::new(pos, galley, color).with_angle(angle));
}

/// Disclosure caret that rotates from right (closed) to down (open).
pub fn paint_chevron(p: &Painter, center: Pos2, size: f32, openness: f32, color: Color32) {
    paint_glyph(p, center, size + 2.0, egui_phosphor::regular::CARET_RIGHT, color, openness * std::f32::consts::FRAC_PI_2);
}

/// Task checkbox: a rounded *square* (round boxes read as radio buttons), filled with the
/// accent and a check mark when done. Its box, check and corners grow with the reading text
/// (`Theme::text_scale`); `size` is the space it takes.
pub fn checkbox(ui: &mut Ui, size: Vec2, checked: bool, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let c = anim(ui, resp.id.with("c"), checked);
    let k = t.text_scale();
    let bx = Rect::from_center_size(rect.center(), vec2(16.0, 16.0) * k);
    let p = ui.painter();
    p.rect_filled(bx, 4.0 * k, mix(mix(t.bg, t.card_hover, h), t.accent_solid, c));
    p.rect_stroke(bx, 4.0 * k, Stroke::new(1.5_f32, mix(mix(t.muted, t.accent, h), t.accent_solid, c)), StrokeKind::Inside);
    if c > 0.01 {
        paint_glyph(p, bx.center(), 13.0 * k, egui_phosphor::regular::CHECK, with_alpha(t.on_accent, c), 0.0);
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A left-to-right row with a fixed height whose items are all centered vertically.
/// Use it instead of `ui.horizontal` when an icon comes before something taller (a text
/// field, a button): `horizontal` centers each item against the row height *so far*, so a
/// leading icon would end up near the top.
pub fn row<R>(ui: &mut Ui, height: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(vec2(w, height), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_height(height);
        add(ui)
    })
    .inner
}

/// Hover shadow without stutter: shadow offset and blur are whole pixels, so animating them
/// moves in visible 1px steps. Instead both shadows have fixed geometry and only their
/// opacity crossfades with `t`.
pub fn soft_shadow(rect: Rect, radius: CornerRadius, rest: Shadow, hover: Shadow, t: f32) -> Vec<Shape> {
    let fade = |s: Shadow, a: f32| Shadow { color: s.color.gamma_multiply(a), ..s };
    let mut out = Vec::with_capacity(2);
    if t < 0.999 {
        out.push(fade(rest, 1.0 - t).as_shape(rect, radius).into());
    }
    if t > 0.001 {
        out.push(fade(hover, t).as_shape(rect, radius).into());
    }
    out
}

pub fn anim(ui: &Ui, id: Id, on: bool) -> f32 {
    ui.ctx().animate_bool_with_time(id, on, 0.14)
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Square icon button for the ribbon, with an animated hover pill and active indicator.
pub fn ribbon_button(ui: &mut Ui, icon: Icon, tip: &str, active: bool, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let a = anim(ui, resp.id.with("a"), active);
    let p = ui.painter();
    let pill = rect.shrink(3.0);
    let bg = with_alpha(t.accent, 0.12 * h + 0.18 * a);
    p.rect_filled(pill, R_MD as f32, bg);
    if a > 0.01 {
        let bar_h = 20.0 * a;
        let bar = Rect::from_center_size(pos2(ui.max_rect().left() + 1.5, rect.center().y), vec2(3.0, bar_h));
        p.rect_filled(bar, 2.0, t.accent);
    }
    let base = mix(t.muted, t.strong, h);
    let color = mix(base, t.accent, a);
    paint_icon(p, Rect::from_center_size(rect.center(), vec2(20.0, 20.0)), icon, color);
    resp.on_hover_text(tip)
}

/// Ribbon button for toggling a side panel. Unlike view buttons it has no side bar,
/// so only the current view carries the strong "you are here" marker.
pub fn ribbon_toggle(ui: &mut Ui, icon: Icon, tip: &str, active: bool, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let a = anim(ui, resp.id.with("a"), active);
    let p = ui.painter();
    p.rect_filled(rect.shrink(3.0), R_MD as f32, with_alpha(t.accent, 0.12 * h));
    let color = mix(mix(t.muted, t.strong, h), t.accent, a);
    paint_icon(p, Rect::from_center_size(rect.center(), vec2(20.0, 20.0)), icon, color);
    resp.on_hover_text(tip)
}

/// Small borderless icon button for toolbars.
/// The outline of buttons and fields. `t.border` is the card color in the dark theme, which
/// hides it on cards (the settings page), so it's lifted toward the muted text.
pub fn control_border(t: &Theme) -> Color32 {
    mix(t.border, t.muted, 0.45)
}

/// An `icon_button` with an outline, so it reads as a button before it's hovered: for rows of
/// controls (the settings page) rather than toolbars.
pub fn outline_icon_button(ui: &mut Ui, icon: Icon, tip: &str, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 28.0), Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    p.rect_filled(rect, R_SM as f32, mix(t.card, t.card_hover, h));
    p.rect_stroke(rect, R_SM as f32, Stroke::new(1.0_f32, mix(control_border(t), t.accent, 0.6 * h)), StrokeKind::Inside);
    paint_icon(p, Rect::from_center_size(rect.center(), vec2(16.0, 16.0)), icon, mix(t.muted, t.strong, h));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}

pub fn icon_button(ui: &mut Ui, icon: Icon, tip: &str, active: bool, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(30.0, 28.0), Sense::click());
    let enabled = ui.is_enabled();
    let h = anim(ui, resp.id.with("h"), resp.hovered() && enabled);
    let p = ui.painter();
    p.rect_filled(rect, R_SM as f32, with_alpha(t.accent, 0.13 * h + if active { 0.16 } else { 0.0 }));
    let mut color = if active { t.accent } else { mix(t.muted, t.strong, h) };
    if !enabled {
        color = with_alpha(t.faint, 0.6);
    }
    paint_icon(p, Rect::from_center_size(rect.center(), vec2(18.0, 18.0)), icon, color);
    resp.on_hover_text(tip)
}

/// Sidebar inset: list content starts this far inside a row, and section headers use the
/// same inset, so everything in a panel lines up on one left edge.
pub const ROW_INSET: f32 = 8.0;
/// Width of the expand-arrow column, also reserved by files so their icons line up with
/// folder icons. Wide enough that the arrow doesn't touch the folder icon.
const CARET_W: f32 = 16.0;
/// Indent per nesting level, kept smaller than the arrow column so deep trees stay compact.
const INDENT: f32 = 12.0;
/// Icon column: label text starts this far after the icon's left edge.
pub const ICON_COL: f32 = 20.0;

pub enum RowKind {
    File,
    Folder {
        openness: f32,
    },
    /// A file outside a tree (search results): no caret gutter.
    Plain,
    /// A file that isn't a note, with its own icon.
    Attachment(Icon),
}

/// A file-tree row: hover glow, selected accent bar, chevron + icon + label.
/// `marked` is a row picked for a bulk action (Ctrl/Shift-click); `draggable` rows can be dragged to move them.
#[allow(clippy::too_many_arguments)]
pub fn tree_row(ui: &mut Ui, id: Id, depth: usize, kind: RowKind, label: &str, selected: bool, marked: bool, draggable: bool, t: &Theme) -> Response {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 27.0), Sense::hover());
    let resp = ui.interact(rect, id, if draggable { Sense::click_and_drag() } else { Sense::click() });
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let h = anim(ui, id.with("h"), resp.hovered());
    let s = anim(ui, id.with("s"), selected);
    let m = anim(ui, id.with("m"), marked);
    let p = ui.painter();
    let bg = with_alpha(t.accent, (0.09 * h + 0.2 * s + 0.16 * m).min(0.3));
    p.rect_filled(rect, R_SM as f32, bg);
    if s > 0.01 {
        let bar = Rect::from_min_size(pos2(rect.left() + 2.0, rect.center().y - 7.0 * s), vec2(3.0, 14.0 * s));
        p.rect_filled(bar, 2.0, t.accent);
    }
    let mut x = rect.left() + ROW_INSET + depth as f32 * INDENT;
    let cy = rect.center().y;
    let text_color = mix(mix(t.muted, t.text, h), t.strong, s.max(m));
    match kind {
        RowKind::Folder { openness } => {
            paint_chevron(p, pos2(x + 5.0, cy), 10.0, openness, mix(t.faint, t.muted, h));
            x += CARET_W;
            let c = mix(mix(t.faint, t.muted, h), t.accent, openness * 0.6);
            paint_icon(p, Rect::from_center_size(pos2(x + 7.0, cy), vec2(15.0, 15.0)), Icon::Folder, c);
            x += ICON_COL;
        }
        RowKind::File | RowKind::Plain | RowKind::Attachment(_) => {
            if !matches!(kind, RowKind::Plain) {
                x += CARET_W;
            }
            let icon = if let RowKind::Attachment(i) = kind { i } else { Icon::File };
            let c = mix(mix(t.faint, t.muted, h), t.accent, s);
            paint_icon(p, Rect::from_center_size(pos2(x + 7.0, cy), vec2(14.0, 14.0)), icon, c);
            x += ICON_COL;
        }
    }
    let font = if selected { Theme::bold(13.5) } else { FontId::proportional(13.5) };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
    let clip = Rect::from_min_max(pos2(x, rect.top()), pos2(rect.right() - 6.0, rect.bottom()));
    ui.painter().with_clip_rect(clip).galley(pos2(x, cy - galley.size().y / 2.0), galley, text_color);
    resp
}

/// Segmented control with a sliding highlight. Returns the newly clicked index.
pub fn segmented(ui: &mut Ui, id: Id, options: &[(Icon, &str)], selected: Option<usize>, t: &Theme) -> Option<usize> {
    segmented_sized(ui, id, options, selected, 0.0, t)
}

/// Segments share one width (the widest label), per platform guidance. `min_width` lets a
/// container stretch the control edge to edge.
pub fn segmented_sized(ui: &mut Ui, id: Id, options: &[(Icon, &str)], selected: Option<usize>, min_width: f32, t: &Theme) -> Option<usize> {
    const PAD: f32 = 3.0;
    const ICON: f32 = 15.0;
    const GAP: f32 = 6.0;
    let font = FontId::proportional(13.0);
    let galleys: Vec<_> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), t.muted)).collect();
    // Text-only controls drop the icon slot so labels stay centered.
    let lead = if options.iter().all(|o| matches!(o.0, Icon::None)) { 0.0 } else { ICON + GAP };
    let content = |g: &Arc<Galley>| lead + g.size().x;
    let natural = galleys.iter().map(|g| content(g) + 20.0).fold(0.0, f32::max);
    let n = options.len().max(1) as f32;
    let seg_w = natural.max((min_width - PAD * 2.0) / n);
    let (rect, _) = ui.allocate_exact_size(vec2(seg_w * n + PAD * 2.0, 30.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect_filled(rect, R_MD as f32, mix(t.bg, t.accent, 0.04));
    p.rect_stroke(rect, R_MD as f32, Stroke::new(1.0_f32, t.border), StrokeKind::Inside);

    let seg_rects: Vec<Rect> = (0..options.len())
        .map(|i| Rect::from_min_size(pos2(rect.left() + PAD + seg_w * i as f32, rect.top() + PAD), vec2(seg_w, rect.height() - PAD * 2.0)))
        .collect();

    // If the control was hidden (closed popup, other view), jump to the current state
    // instead of replaying the slide from wherever it was last seen.
    let frame = ui.ctx().cumulative_frame_nr();
    let seen = ui.ctx().data_mut(|d| std::mem::replace(d.get_temp_mut_or(id.with("seen"), 0u64), frame));
    let fresh = seen + 1 < frame;

    // Animate which segment is lit, not its position on screen: the control itself can be
    // moving (a dialog opening), and an animated position would trail behind it.
    let hl = selected.map(|sel| {
        let target = sel as f32;
        let at = ui.ctx().animate_value_with_time(id.with("at"), target, if fresh { 0.0 } else { 0.2 });
        let at = if fresh { target } else { at };
        let x = rect.left() + PAD + seg_w * at;
        Rect::from_min_size(pos2(x, seg_rects[sel].top()), seg_rects[sel].size())
    });

    let mut clicked = None;
    for (i, ((icon, _), galley)) in options.iter().zip(galleys).enumerate() {
        let r = seg_rects[i];
        let resp = ui.interact(r, id.with(i), Sense::click());
        let is_sel = selected == Some(i);
        let h = anim(ui, id.with(("h", i)), resp.hovered() && !is_sel);
        if h > 0.0 {
            p.rect_filled(r, R_SM as f32, with_alpha(t.accent, 0.12 * h));
        }
        if resp.clicked() {
            clicked = Some(i);
        }
        let _ = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let left = r.center().x - content(&galley) / 2.0;
        let icon_rect = Rect::from_center_size(pos2(left + ICON / 2.0, r.center().y), vec2(ICON, ICON));
        let gp = pos2(left + lead, r.center().y - galley.size().y / 2.0);
        let draw = |painter: &egui::Painter, color: Color32| {
            paint_icon(painter, icon_rect, *icon, color);
            painter.galley_with_override_text_color(gp, galley.clone(), color);
        };
        draw(&p, mix(t.muted, t.strong, h));
    }
    // The highlight covers the labels, which are redrawn in the on-accent color clipped to it,
    // so text changes color exactly where the highlight passes under it.
    if let Some(hl) = hl {
        p.rect_filled(hl, R_SM as f32, t.accent_solid);
        for (i, (icon, label)) in options.iter().enumerate() {
            let r = seg_rects[i];
            if !hl.intersects(r) {
                continue;
            }
            let galley = p.layout_no_wrap(label.to_string(), font.clone(), t.on_accent);
            let left = r.center().x - content(&galley) / 2.0;
            let clip = p.with_clip_rect(hl.intersect(p.clip_rect()));
            paint_icon(&clip, Rect::from_center_size(pos2(left + ICON / 2.0, r.center().y), vec2(ICON, ICON)), *icon, t.on_accent);
            clip.galley(pos2(left + lead, r.center().y - galley.size().y / 2.0), galley, t.on_accent);
        }
    }
    clicked
}

/// Gives a menu its width and spacing. Call first inside every popup or context menu.
pub fn menu_setup(ui: &mut Ui) {
    ui.set_min_width(160.0);
    ui.spacing_mut().item_spacing.y = 0.0;
}

/// One menu row: icon column, label, and a right-aligned shortcut hint.
/// 32px tall with 10px side padding (12px after the shortcut), so menus match the sidebar rows.
pub fn menu_item(ui: &mut Ui, icon: Icon, label: &str, shortcut: &str, enabled: bool, danger: bool, t: &Theme) -> Response {
    // Width hugs the content: icon column, label, a 24px gap, then the shortcut.
    let label_w = ui.painter().layout_no_wrap(label.to_string(), FontId::proportional(13.5), t.text).size().x;
    let keys_w = if shortcut.is_empty() {
        0.0
    } else {
        24.0 + ui.painter().layout_no_wrap(shortcut.to_string(), FontId::proportional(12.0), t.faint).size().x
    };
    let natural = 10.0 + 16.0 + 10.0 + label_w + keys_w + 12.0;
    // Every row takes the widest row's width, remembered per menu, so hover fills line up.
    let key = ui.scope_id().with("menu-w");
    let w = ui.ctx().data_mut(|d| {
        let m = d.get_temp_mut_or(key, 160.0_f32);
        *m = m.max(natural);
        *m
    });
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    let h = anim(ui, resp.id.with("h"), resp.hovered() && enabled);
    let tone = if danger { t.danger } else { t.accent };
    if h > 0.0 {
        ui.painter().rect_filled(rect, R_SM as f32, with_alpha(tone, 0.14 * h));
    }
    let base = if !enabled {
        t.faint
    } else if danger {
        t.danger
    } else {
        t.text
    };
    let fg = if enabled && !danger { mix(base, t.strong, h) } else { base };
    let p = ui.painter();
    let icon_rect = Rect::from_center_size(pos2(rect.left() + 10.0 + 8.0, rect.center().y), vec2(16.0, 16.0));
    paint_icon(p, icon_rect, icon, if danger || !enabled { fg } else { mix(t.muted, t.strong, h) });
    let g = p.layout_no_wrap(label.to_string(), FontId::proportional(13.5), fg);
    p.galley(pos2(rect.left() + 10.0 + 16.0 + 10.0, rect.center().y - g.size().y / 2.0), g, fg);
    if !shortcut.is_empty() {
        let g = p.layout_no_wrap(shortcut.to_string(), FontId::proportional(12.0), t.faint);
        p.galley(pos2(rect.right() - 12.0 - g.size().x, rect.center().y - g.size().y / 2.0), g, t.faint);
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

/// An on/off switch with a sliding knob.
pub fn switch(ui: &mut Ui, id: Id, on: bool, t: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(38.0, 22.0), Sense::click());
    let a = ui.ctx().animate_bool_with_time(id, on, 0.12);
    let h = anim(ui, id.with("h"), resp.hovered());
    let p = ui.painter();
    let off = mix(t.border, t.faint, 0.35 + 0.25 * h);
    p.rect_filled(rect, CornerRadius::same(11), mix(off, t.accent_solid, a));
    let x = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, a);
    p.circle_filled(pos2(x, rect.center().y), 8.0, Color32::WHITE);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A menu row that opens a submenu to its right on hover.
pub fn submenu_item(ui: &mut Ui, icon: Icon, label: &str, t: &Theme, add: impl FnOnce(&mut Ui)) {
    let resp = menu_item(ui, icon, label, egui_phosphor::regular::CARET_RIGHT, true, false, t);
    egui::containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        menu_setup(ui);
        add(ui);
    });
}

/// A divider between menu groups, with 4px above and below.
pub fn menu_separator(ui: &mut Ui, t: &Theme) {
    let w = ui.ctx().data(|d| d.get_temp(ui.scope_id().with("menu-w")).unwrap_or(160.0_f32));
    let (r, _) = ui.allocate_exact_size(vec2(w, 9.0), Sense::hover());
    ui.painter().hline(r.x_range().shrink(6.0), r.center().y, Stroke::new(1.0_f32, t.border));
}

/// A card with a soft shadow that lifts and glows on hover. Clickable cards sense clicks on the whole area.
pub fn card<R>(ui: &mut Ui, id: Id, t: &Theme, clickable: bool, add: impl FnOnce(&mut Ui) -> R) -> (Response, R) {
    let bg = ui.painter().add(Shape::Noop);
    let inner = egui::Frame::new().inner_margin(egui::Margin::same(16)).show(ui, add);
    let rect = inner.response.rect;
    let resp = ui.interact(rect, id, if clickable { Sense::click() } else { Sense::hover() });
    let h = anim(ui, id.with("h"), resp.hovered());
    let lift = if clickable { h } else { h * 0.4 };
    let radius = CornerRadius::same(R_LG);
    let rest = Shadow { offset: [0, 3], blur: 10, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.28 } else { 0.05 }) };
    let hover = Shadow { offset: [0, 9], blur: 28, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.48 } else { 0.12 }) };
    let fill = mix(t.card, t.card_hover, lift);
    let border = mix(t.border, with_alpha(t.accent, 0.7), lift * 0.8);
    ui.painter().set(
        bg,
        Shape::Vec(vec![
            Shape::Vec(soft_shadow(rect, radius, rest, hover, lift)),
            Shape::rect_filled(rect, radius, fill),
            Shape::rect_stroke(rect, radius, Stroke::new(1.0_f32, border), StrokeKind::Inside),
        ]),
    );
    if clickable && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (resp, inner.inner)
}

/// Action button with an icon (radius R_MD); `primary` fills it with the accent.
pub fn button(ui: &mut Ui, icon: Icon, label: &str, primary: bool, t: &Theme) -> Response {
    let font = FontId::proportional(13.5);
    let text_color = if primary { t.on_accent } else { t.text };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
    let size = vec2(galley.size().x + 16.0 + 8.0 + 28.0, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let r = rect;
    let p = ui.painter();
    if primary {
        // A small neutral shadow that doesn't change on hover: the fill darkening is the feedback.
        let rest = Shadow { offset: [0, 1], blur: 3, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.3 } else { 0.12 }) };
        p.add(rest.as_shape(r, CornerRadius::same(R_MD)));
        p.rect_filled(r, R_MD as f32, mix(t.accent_solid, Color32::BLACK, 0.14 * h));
    } else {
        p.rect_filled(r, R_MD as f32, mix(t.card, t.card_hover, h));
        p.rect_stroke(r, R_MD as f32, Stroke::new(1.0_f32, mix(control_border(t), t.accent, 0.6 * h)), StrokeKind::Inside);
    }
    let icon_color = if primary { t.on_accent } else { mix(t.muted, t.accent, h) };
    paint_icon(p, Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(16.0, 16.0)), icon, icon_color);
    p.galley(pos2(r.left() + 36.0, r.center().y - galley.size().y / 2.0), galley, text_color);
    resp
}

/// An icon-only `button`: the same height, corners and hover, so the two line up side by side.
pub fn square_button(ui: &mut Ui, icon: Icon, tip: &str, t: &Theme) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    p.rect_filled(r, R_MD as f32, mix(t.card, t.card_hover, h));
    p.rect_stroke(r, R_MD as f32, Stroke::new(1.0_f32, mix(control_border(t), t.accent, 0.6 * h)), StrokeKind::Inside);
    paint_icon(p, Rect::from_center_size(r.center(), vec2(16.0, 16.0)), icon, mix(t.muted, t.accent, h));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip)
}

/// A one-line text box with a border and a leading icon, matching `button`'s look so it reads
/// as editable without being hovered.
pub fn text_field(ui: &mut Ui, icon: Icon, text: &mut String, hint: &str, width: f32, t: &Theme) -> Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    let bg = ui.painter().add(Shape::Noop);
    let inner = Rect::from_min_max(pos2(rect.left() + 32.0, rect.top()), pos2(rect.right() - 10.0, rect.bottom()));
    let resp = ui.put(
        inner,
        egui::TextEdit::singleline(text)
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .font(FontId::proportional(13.5))
            .text_color(t.strong)
            .hint_text(egui::RichText::new(hint).color(t.faint))
            .desired_width(inner.width()),
    );
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let f = anim(ui, resp.id.with("f"), resp.has_focus());
    let border = mix(mix(control_border(t), t.accent, 0.4 * h), t.accent, f);
    ui.painter().set(
        bg,
        Shape::Vec(vec![
            Shape::rect_filled(rect, R_SM as f32, t.bg),
            Shape::rect_stroke(rect, R_SM as f32, Stroke::new(1.0_f32, border), StrokeKind::Inside),
        ]),
    );
    paint_icon(ui.painter(), Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), vec2(15.0, 15.0)), icon, mix(t.muted, t.accent, f));
    resp
}

/// A stock `TextEdit` in the app's field style: `text_field`'s background and border, with
/// an accent outline while focused instead of egui's own (a white line in the dark theme).
/// `margin` pads the text inside the field.
pub fn edit(ui: &mut Ui, edit: egui::TextEdit<'_>, margin: egui::Margin, t: &Theme) -> Response {
    let bg = ui.painter().add(Shape::Noop);
    let resp = ui.add(edit.frame(egui::Frame::NONE.inner_margin(margin)));
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let f = anim(ui, resp.id.with("f"), resp.has_focus());
    let border = mix(mix(control_border(t), t.accent, 0.4 * h), t.accent, f);
    ui.painter().set(
        bg,
        Shape::Vec(vec![
            Shape::rect_filled(resp.rect, R_SM as f32, t.bg),
            Shape::rect_stroke(resp.rect, R_SM as f32, Stroke::new(1.0_f32, border), StrokeKind::Inside),
        ]),
    );
    resp
}

/// On/off button: same shape as `button`, but "on" is shown with an accent tint and border
/// instead of a solid fill, so it never reads as the screen's main action.
pub fn toggle_button(ui: &mut Ui, icon: Icon, label: &str, on: bool, t: &Theme) -> Response {
    let font = FontId::proportional(13.5);
    let o = anim(ui, ui.next_auto_id().with("on"), on);
    let text_color = mix(t.text, t.strong, o);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
    let size = vec2(galley.size().x + 16.0 + 8.0 + 28.0, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let h = anim(ui, resp.id.with("h"), resp.hovered());
    let p = ui.painter();
    let r = R_MD as f32;
    p.rect_filled(rect, r, mix(mix(t.card, t.card_hover, h), mix(t.card, t.accent, 0.18), o));
    p.rect_stroke(rect, r, Stroke::new(1.0_f32, mix(mix(control_border(t), t.accent, 0.6 * h), t.accent, o)), StrokeKind::Inside);
    let icon_color = mix(mix(t.muted, t.accent, h), t.accent, o);
    paint_icon(p, Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(16.0, 16.0)), icon, icon_color);
    p.galley(pos2(rect.left() + 36.0, rect.center().y - galley.size().y / 2.0), galley, text_color);
    resp
}

/// "5 min ago", "yesterday", "3 weeks ago".
pub fn relative_time(t: std::time::SystemTime) -> String {
    let secs = std::time::SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
    match secs {
        0..=44 => "just now".into(),
        45..=89 => "a minute ago".into(),
        90..=3599 => format!("{} min ago", secs / 60),
        3600..=7199 => "an hour ago".into(),
        7200..=86_399 => format!("{} hours ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        172_800..=604_799 => format!("{} days ago", secs / 86_400),
        604_800..=1_209_599 => "last week".into(),
        1_209_600..=2_591_999 => format!("{} weeks ago", secs / 604_800),
        2_592_000..=31_535_999 => format!("{} months ago", (secs / 2_592_000).max(1)),
        _ => format!("{} years ago", secs / 31_536_000),
    }
}

/// How close (in points) a dragged panel edge must come to its default width to snap to it.
const SNAP: f32 = 14.0;

/// A side panel whose contents slide with it. egui's `show_animated` paints an empty stand-in
/// while animating, so the contents pop in or out, and the stand-in can't get narrower than
/// its margins, so the last frame jumps. Here the contents keep their full width and are clipped
/// by the moving edge. The width is ours (persisted) and the resize handle sits on a layer above
/// the page, because egui's own handle loses the hit test to the page's drag-to-scroll area.
#[allow(clippy::too_many_arguments)]
pub fn sliding_panel(
    ui: &mut Ui,
    id: &str,
    left: bool,
    open: bool,
    fill: Color32,
    accent: Color32,
    margin: egui::Margin,
    default_w: f32,
    range: std::ops::RangeInclusive<f32>,
    add: impl FnOnce(&mut Ui),
) {
    let ctx = &ui.ctx().clone();
    let pid = egui::Id::unique(id);
    let how = ctx.animate_bool_with_easing(pid.with("slide"), open, egui::emath::easing::cubic_out);
    if how <= 0.0 {
        return;
    }
    // Only a width the user dragged to is stored; until then the default follows the layout.
    let wid = pid.with("user-width");
    let full = ctx.data_mut(|d| d.get_persisted::<f32>(wid)).unwrap_or(default_w).clamp(*range.start(), *range.end());
    let panel = if left { egui::Panel::left(pid) } else { egui::Panel::right(pid) };
    let resp =
        panel.resizable(false).exact_size((full * how).round()).show_separator_line(false).frame(egui::Frame::new().fill(fill)).show(ui, |ui| {
            let panel = ui.max_rect();
            let x0 = if left { panel.right() - full } else { panel.left() };
            let inner = egui::Rect::from_min_size(egui::pos2(x0, panel.top()), egui::vec2(full, panel.height())) - margin;
            let clip = panel.intersect(ui.clip_rect());
            let mut child = ui.new_child(egui::UiBuilder::new().scope_id(pid.with("content")).max_rect(inner));
            child.set_clip_rect(clip);
            add(&mut child);
            // The child doesn't advance the panel's cursor; claim the full rect so the panel keeps its width.
            ui.expand_to_include_rect(panel);
        });
    if how < 1.0 {
        return;
    }
    let rect = resp.response.rect;
    let edge = if left { rect.right() } else { rect.left() };
    let grab = egui::Rect::from_x_y_ranges(edge - 4.0..=edge + 4.0, rect.y_range());
    egui::Area::new(pid.with("resize")).order(egui::Order::Middle).fixed_pos(grab.min).show(ctx, |ui| {
        // Allocate, so the area has a size: egui picks the layer under the pointer by area rect.
        let r = ui.allocate_rect(grab, Sense::drag());
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let mut snapped = false;
        if r.dragged()
            && let Some(p) = r.interact_pointer_pos()
        {
            let w = if left { p.x - rect.left() } else { rect.right() - p.x };
            let w = w.clamp(*range.start(), *range.end());
            // Near the default width the edge clicks into place, lined up with the tabs or the
            // toolbar; there no width is stored, so it keeps following the layout.
            snapped = (w - default_w).abs() <= SNAP;
            ui.ctx().data_mut(|d| if snapped { d.remove::<f32>(wid) } else { d.insert_persisted(wid, w) });
        }
        // A line along the edge while resizing, in the accent color once it has snapped.
        let a = ui.ctx().animate_bool_with_time(pid.with("snap"), snapped, 0.12);
        let shown = ui.ctx().animate_bool_with_time(pid.with("grab"), r.dragged(), 0.12);
        if shown > 0.0 {
            let base = ui.visuals().widgets.noninteractive.bg_stroke.color;
            let color = base.lerp_to_gamma(accent, a).gamma_multiply(shown);
            ui.painter().vline(edge, rect.y_range(), egui::Stroke::new(1.0 + a, color));
        }
    });
}

/// Rounds a sharp corner by painting `color` into it as a quarter-circle fillet. `corner` is the
/// corner point and `into` points from it into the area being covered (each component ±1), so
/// the fillet fills the `r`-square `corner..corner + into * r` outside a circle of radius `r`
/// centered at its far corner.
pub fn fillet(p: &egui::Painter, corner: egui::Pos2, into: egui::Vec2, r: f32, color: Color32) {
    let far = corner + into * r;
    // Half a point of overlap back over the corner hides seams between the two fills.
    let square = egui::Rect::from_two_pos(corner - into * 0.5, far);
    // egui strokes circles on their outside, so a stroke as wide as r covers radius r..2r.
    p.with_clip_rect(square.intersect(p.clip_rect())).circle_stroke(far, r, egui::Stroke::new(r, color));
}

/// While text is being drag-selected inside a scroll area, holding the pointer near or past the
/// top or bottom edge keeps scrolling, faster the further out it is. Call inside the scroll
/// area's contents.
pub fn drag_autoscroll(ui: &mut Ui) {
    let view = ui.clip_rect();
    let (origin, pos, down, dt) = ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos(), i.pointer.primary_down(), i.stable_dt));
    let (Some(origin), Some(pos)) = (origin, pos) else { return };
    // Only for a drag that started on this area's text (not a panel edge, tab or scrollbar).
    if !down || !view.contains(origin) || ui.ctx().dragged_id().is_none() {
        return;
    }
    const ZONE: f32 = 24.0;
    let over = if pos.y < view.top() + ZONE {
        pos.y - (view.top() + ZONE)
    } else if pos.y > view.bottom() - ZONE {
        pos.y - (view.bottom() - ZONE)
    } else {
        return;
    };
    let speed = (over.abs() * 14.0).min(3000.0) * over.signum();
    ui.scroll_with_delta(egui::vec2(0.0, -speed * dt.min(0.05)));
    ui.ctx().request_repaint();
}

/// A dropdown: a trigger the height of `icon_button`, so it lines up with them in a row, drawn
/// like a secondary `button`, and a menu of `items` under it, as wide as the trigger. Returns the
/// item clicked, if any (the menu closes then).
pub fn dropdown(ui: &mut Ui, id: Id, items: &[String], selected: Option<usize>, width: f32, t: &Theme) -> Option<usize> {
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    let popup_id = id.with("menu");
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let h = anim(ui, id.with("h"), resp.hovered() || open);
    let p = ui.painter();
    p.rect_filled(rect, R_SM as f32, mix(t.card, t.card_hover, h));
    p.rect_stroke(rect, R_SM as f32, Stroke::new(1.0_f32, mix(control_border(t), t.accent, 0.6 * h)), StrokeKind::Inside);
    // The label, cut short with an ellipsis when it doesn't fit beside the arrow.
    let label = selected.and_then(|i| items.get(i)).map_or("", |s| s.as_str());
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_string(), FontId::proportional(13.5), t.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width - 34.0);
    let galley = ui.painter().layout_job(job);
    p.galley(pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0), galley, t.text);
    // A chevron, pointing up while the menu is open.
    let c = pos2(rect.right() - 14.0, rect.center().y);
    let dy = if open { -2.0 } else { 2.0 };
    let stroke = Stroke::new(1.5_f32, mix(t.muted, t.strong, h));
    p.line_segment([c + vec2(-4.0, -dy), c + vec2(0.0, dy)], stroke);
    p.line_segment([c + vec2(0.0, dy), c + vec2(4.0, -dy)], stroke);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);

    const PAD: f32 = 4.0;
    let frame = egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0_f32, control_border(t)))
        .corner_radius(R_MD)
        .inner_margin(PAD)
        .shadow(Shadow { offset: [0, 6], blur: 18, spread: 0, color: with_alpha(Color32::BLACK, if t.dark { 0.4 } else { 0.12 }) });
    let mut picked = None;
    egui::Popup::from_toggle_button_response(&resp)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0)
        .frame(frame)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // Rows as wide as the trigger, less the frame's padding and border.
            let row_w = width - 2.0 * (PAD + 1.0);
            for (i, item) in items.iter().enumerate() {
                let (r, row) = ui.allocate_exact_size(vec2(row_w, 30.0), Sense::click());
                let hover = anim(ui, popup_id.with(("row", i)), row.hovered());
                let sel = selected == Some(i);
                let p = ui.painter();
                let fill = if sel { with_alpha(t.accent, 0.16 + 0.06 * hover) } else { with_alpha(t.card_hover, hover) };
                p.rect_filled(r, R_SM as f32, fill);
                // Text starts where the trigger's does: 10 in from the outer edge.
                let mut job = egui::text::LayoutJob::simple_singleline(item.clone(), FontId::proportional(13.5), if sel { t.strong } else { t.text });
                job.wrap = egui::text::TextWrapping::truncate_at_width(row_w - 34.0);
                let g = ui.painter().layout_job(job);
                p.galley(pos2(r.left() + 10.0 - PAD - 1.0, r.center().y - g.size().y / 2.0), g, t.text);
                if sel {
                    // A check mark where the trigger's chevron is.
                    let c = pos2(r.right() - 14.0 + PAD + 1.0, r.center().y);
                    let s = Stroke::new(1.75_f32, t.accent);
                    p.line_segment([c + vec2(-4.5, 0.0), c + vec2(-1.5, 3.0)], s);
                    p.line_segment([c + vec2(-1.5, 3.0), c + vec2(4.5, -3.5)], s);
                }
                if row.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    picked = Some(i);
                }
            }
        });
    if picked.is_some() {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    picked
}

/// A round swatch for picking any color, the size of the preset accent swatches it sits beside.
/// It shows a hue ring, filled with `color` when that color is the one in use (`picked`).
/// Clicking opens a color picker; the response is marked changed when the color changes.
pub fn color_swatch(ui: &mut Ui, color: &mut Color32, picked: bool, tip: &str, t: &Theme) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
    let popup_id = resp.id.with("picker");
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let h = anim(ui, resp.id.with("h"), resp.hovered() || open);
    let c = rect.center();
    let p = ui.painter();
    if picked {
        p.circle_stroke(c, 13.5, Stroke::new(2.0_f32, *color));
    }
    let outer = if picked { 9.5 } else { 10.5 + h };
    let inner = outer - if picked { 3.0 } else { 4.0 };
    // The hue ring and the center as one mesh, with a color at each vertex. A mesh isn't
    // anti-aliased the way egui's own shapes are, so the outside edge fades out over one
    // physical pixel, and the inside edge blends into the center color over one pixel (drawing
    // the center separately would leave a dark seam where the two soft edges overlap).
    let center = if picked { *color } else { t.bg };
    let mut mesh = egui::Mesh::default();
    let px = 1.0 / ui.ctx().pixels_per_point();
    let radii = [outer + px / 2.0, outer - px / 2.0, inner + px / 2.0, inner - px / 2.0];
    mesh.colored_vertex(c, center);
    const N: u32 = 96;
    for i in 0..=N {
        let f = i as f32 / N as f32;
        let a = f * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let dir = vec2(a.cos(), a.sin());
        let hue: Color32 = egui::ecolor::Hsva::new(f, 0.7, 0.95, 1.0).into();
        for (j, r) in radii.into_iter().enumerate() {
            let col = match j {
                0 => Color32::TRANSPARENT,
                3 => center,
                _ => hue,
            };
            mesh.colored_vertex(c + dir * r, col);
        }
        if i > 0 {
            let k = 1 + i * 4;
            // Outer fringe, ring, inner blend: each a quad between this angle and the last.
            for j in 0..3 {
                let (a0, a1, b0, b1) = (k - 4 + j, k - 4 + j + 1, k + j, k + j + 1);
                mesh.add_triangle(a0, a1, b0);
                mesh.add_triangle(a1, b1, b0);
            }
            // The center, as a fan.
            mesh.add_triangle(0, k - 1, k + 3);
        }
    }
    p.add(Shape::mesh(mesh));
    if !picked {
        // A small plus in the middle: this adds a color rather than being one.
        let s = Stroke::new(1.5_f32, mix(t.muted, t.strong, h));
        p.line_segment([c - vec2(3.0, 0.0), c + vec2(3.0, 0.0)], s);
        p.line_segment([c - vec2(0.0, 3.0), c + vec2(0.0, 3.0)], s);
    }
    resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    let mut changed = false;
    egui::Popup::menu(&resp).id(popup_id).gap(6.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.spacing_mut().slider_width = 240.0;
        changed = egui::widgets::color_picker::color_picker_color32(ui, color, egui::widgets::color_picker::Alpha::Opaque);
    });
    if changed {
        resp.mark_changed();
    }
    resp
}
