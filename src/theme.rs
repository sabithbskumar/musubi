//! Colors, fonts and egui visuals. The palette is built from a dark/light base plus
//! one accent, so a single setting re-skins the whole app.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug, Default)]
pub enum Accent {
    #[default]
    Ruby,
    Forest,
    Amethyst,
    Ocean,
    Ember,
    Rose,
}

impl Accent {
    pub const ALL: [Accent; 6] = [Accent::Ruby, Accent::Forest, Accent::Amethyst, Accent::Ocean, Accent::Ember, Accent::Rose];

    pub fn name(self) -> &'static str {
        match self {
            Accent::Ruby => "Ruby",
            Accent::Amethyst => "Amethyst",
            Accent::Ocean => "Ocean",
            Accent::Forest => "Forest",
            Accent::Ember => "Ember",
            Accent::Rose => "Rose",
        }
    }

    /// Tailwind 500 shades: red, violet, blue, green, orange, rose.
    pub fn color(self) -> Color32 {
        hex(match self {
            Accent::Ruby => 0xef4444,
            Accent::Amethyst => 0x8b5cf6,
            Accent::Ocean => 0x3b82f6,
            Accent::Forest => 0x22c55e,
            Accent::Ember => 0xf97316,
            Accent::Rose => 0xf43f5e,
        })
    }
}

#[allow(dead_code)]
/// OKLCH to sRGB. Equal L and C give colors of equal perceived lightness and colorfulness.
pub fn oklch(l: f32, c: f32, hue_deg: f32) -> Color32 {
    let (sin, cos) = hue_deg.to_radians().sin_cos();
    let (a, b) = (c * cos, c * sin);
    let l_ = (l + 0.396_337_8 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_35 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let r = 4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_93 * s_;
    let g = -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_;
    let b = -0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_;
    let enc = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        let v = if x <= 0.003_130_8 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    };
    Color32::from_rgb(enc(r), enc(g), enc(b))
}

#[derive(Clone)]
pub struct Theme {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub ribbon: Color32,
    /// The expanded sidebars: a step between the icon ribbon and the page, so the two read as
    /// separate areas.
    pub sidebar: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub text: Color32,
    pub strong: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// Accent darkened so white text on it passes WCAG AA (4.5:1). Used for filled buttons.
    pub accent_solid: Color32,
    pub link: Color32,
    pub unresolved: Color32,
    pub code_bg: Color32,
    /// Table header band: a light accent tint, distinct from the row stripes.
    pub table_header: Color32,
    /// Alternate table row shading.
    pub table_stripe: Color32,
    pub code: Color32,
    pub highlight_bg: Color32,
    pub border: Color32,
    pub shadow: Color32,
    pub danger: Color32,
    pub heading: [Color32; 6],
    /// Code block syntax colors.
    pub syn_keyword: Color32,
    pub syn_string: Color32,
    pub syn_comment: Color32,
    pub syn_number: Color32,
    pub syn_type: Color32,
    pub syn_function: Color32,
    pub font_size: f32,
}

/// Corner radius scale, used everywhere so shapes feel like one family.
/// SM: rows, icon buttons, key caps. MD: buttons, inputs, segmented controls, content blocks.
/// LG: cards, popups, dialogs.
pub const R_SM: u8 = 6;
pub const R_MD: u8 = 8;
pub const R_LG: u8 = 12;

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}

fn luminance(c: Color32) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Move `c` toward `toward` until it reaches `ratio` contrast against `bg`.
pub fn ensure_contrast(c: Color32, bg: Color32, toward: Color32, ratio: f32) -> Color32 {
    let mut t = 0.0;
    let mut out = c;
    while contrast(out, bg) < ratio && t < 1.0 {
        t += 0.02;
        out = mix(c, toward, t);
    }
    out
}

fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Theme {
    /// The built-in palette for `dark`, re-tinted by `accent`, then any colors a custom theme sets.
    pub fn new(dark: bool, accent: Color32, font_size: f32, custom: Option<&ThemeFile>) -> Self {
        let mut t = Self::base(dark, accent, font_size);
        if let Some(file) = custom {
            t.apply_file(file);
        }
        t
    }

    fn base(dark: bool, accent: Color32, font_size: f32) -> Self {
        let accent_solid = ensure_contrast(accent, Color32::WHITE, Color32::BLACK, 4.6);
        if dark {
            let strong = hex(0xfafafa);
            Theme {
                dark,
                bg: hex(0x18181b),
                panel: hex(0x09090b),
                ribbon: hex(0x09090b),
                sidebar: hex(0x111113),
                card: hex(0x27272a),
                card_hover: hex(0x3f3f46),
                text: hex(0xd4d4d8),
                strong,
                muted: hex(0xa1a1aa),
                faint: hex(0xa1a1aa),
                accent,
                on_accent: Color32::WHITE,
                accent_solid,
                link: ensure_contrast(accent, hex(0x18181b), Color32::WHITE, 4.6),
                unresolved: mix(accent, hex(0x71717a), 0.55),
                code_bg: hex(0x27272a),
                table_header: hex(0x27272a),
                table_stripe: with_alpha(hex(0x27272a), 0.5),
                code: hex(0xf97316),
                highlight_bg: Color32::from_rgba_unmultiplied(0xea, 0xb3, 0x08, 0x50),
                border: hex(0x27272a),
                shadow: Color32::from_black_alpha(90),
                danger: hex(0xef4444),
                heading: [strong, strong, hex(0xf4f4f5), hex(0xe4e4e7), hex(0xd4d4d8), hex(0xd4d4d8)],
                syn_keyword: hex(0xc084fc),
                syn_string: hex(0x86efac),
                syn_comment: hex(0x8b8b94),
                syn_number: hex(0xfdba74),
                syn_type: hex(0x67e8f9),
                syn_function: hex(0x93c5fd),
                font_size,
            }
        } else {
            let strong = hex(0x09090b);
            Theme {
                dark,
                bg: hex(0xffffff),
                panel: hex(0xf4f4f5),
                ribbon: hex(0xf4f4f5),
                sidebar: hex(0xfafafa),
                card: hex(0xffffff),
                card_hover: hex(0xfafafa),
                text: hex(0x3f3f46),
                strong,
                muted: hex(0x71717a),
                faint: hex(0x71717a),
                accent,
                on_accent: Color32::WHITE,
                accent_solid,
                link: ensure_contrast(mix(accent, Color32::BLACK, 0.18), hex(0xffffff), Color32::BLACK, 4.6),
                unresolved: mix(accent, hex(0xa1a1aa), 0.5),
                code_bg: hex(0xf4f4f5),
                table_header: hex(0xe4e4e7),
                table_stripe: hex(0xf4f4f5),
                code: ensure_contrast(hex(0xf97316), hex(0xf4f4f5), Color32::BLACK, 4.6),
                highlight_bg: Color32::from_rgba_unmultiplied(0xea, 0xb3, 0x08, 0x70),
                border: hex(0xe4e4e7),
                shadow: Color32::from_black_alpha(28),
                danger: hex(0xef4444),
                heading: [strong; 6],
                syn_keyword: hex(0x9333ea),
                syn_string: hex(0x15803d),
                syn_comment: hex(0x6b7280),
                syn_number: hex(0xc2410c),
                syn_type: hex(0x0e7490),
                syn_function: hex(0x1d4ed8),
                font_size,
            }
        }
    }

    /// Sets the colors a theme file names. Setting only the background and text is enough: the
    /// panels, cards and borders are mixed from those two, and the accent-based colors from the
    /// accent, unless the file sets them too.
    fn apply_file(&mut self, file: &ThemeFile) {
        let get = |k: &str| file.color(k, self.dark);
        let away = if self.dark { Color32::WHITE } else { Color32::BLACK };
        if let Some(a) = get("accent") {
            self.accent = a;
            self.accent_solid = ensure_contrast(a, Color32::WHITE, Color32::BLACK, 4.6);
        }
        if let Some(bg) = get("background") {
            self.bg = bg;
            self.panel = mix(bg, Color32::BLACK, if self.dark { 0.45 } else { 0.04 });
            self.ribbon = self.panel;
            self.sidebar = mix(bg, self.panel, 0.55);
            self.card = mix(bg, away, if self.dark { 0.07 } else { 0.0 });
            self.card_hover = mix(bg, away, if self.dark { 0.14 } else { 0.03 });
            self.border = mix(bg, away, if self.dark { 0.1 } else { 0.11 });
            self.code_bg = mix(bg, away, if self.dark { 0.07 } else { 0.04 });
            self.table_header = mix(bg, away, if self.dark { 0.08 } else { 0.1 });
            self.table_stripe = mix(bg, away, 0.04);
        }
        if let Some(text) = get("text") {
            self.text = text;
            self.strong = mix(text, away, 0.45);
            self.muted = mix(text, self.bg, 0.3);
            self.faint = self.muted;
            self.heading = [self.strong; 6];
        }
        self.link = ensure_contrast(self.accent, self.bg, away, 4.6);
        self.unresolved = mix(self.accent, self.muted, 0.5);
        let set = |key: &str, field: &mut Color32| {
            if let Some(c) = get(key) {
                *field = c;
            }
        };
        set("panel", &mut self.panel);
        set("ribbon", &mut self.ribbon);
        set("sidebar", &mut self.sidebar);
        set("card", &mut self.card);
        set("card-hover", &mut self.card_hover);
        set("strong", &mut self.strong);
        set("muted", &mut self.muted);
        set("faint", &mut self.faint);
        set("link", &mut self.link);
        set("unresolved", &mut self.unresolved);
        set("border", &mut self.border);
        set("code-background", &mut self.code_bg);
        set("code", &mut self.code);
        set("highlight", &mut self.highlight_bg);
        set("danger", &mut self.danger);
        set("table-header", &mut self.table_header);
        set("table-stripe", &mut self.table_stripe);
        set("syntax-keyword", &mut self.syn_keyword);
        set("syntax-string", &mut self.syn_string);
        set("syntax-comment", &mut self.syn_comment);
        set("syntax-number", &mut self.syn_number);
        set("syntax-type", &mut self.syn_type);
        set("syntax-function", &mut self.syn_function);
        if let Some(h) = get("heading") {
            self.heading = [h; 6];
        }
        for (i, h) in self.heading.iter_mut().enumerate() {
            if let Some(c) = get(&format!("h{}", i + 1)) {
                *h = c;
            }
        }
    }

    pub fn body(&self) -> FontId {
        FontId::proportional(self.font_size)
    }

    pub fn mono(&self) -> FontId {
        FontId::monospace(self.font_size - 1.5)
    }

    pub fn bold_family() -> FontFamily {
        FontFamily::Name("bold".into())
    }

    pub fn bold(size: f32) -> FontId {
        FontId::new(size, Self::bold_family())
    }

    /// How much the reading text is scaled from the default size (16): for marks drawn next to
    /// it, like task boxes and list markers, so they grow and shrink with it.
    pub fn text_scale(&self) -> f32 {
        self.font_size / 16.0
    }

    pub fn heading_size(&self, level: u8) -> f32 {
        let s = self.font_size;
        match level {
            1 => s * 1.85,
            2 => s * 1.55,
            3 => s * 1.3,
            4 => s * 1.15,
            _ => s * 1.05,
        }
    }

    /// A stable, pleasant color for any string (tags, folders in the graph).
    pub fn hashed_color(&self, key: &str) -> Color32 {
        let mut h: u32 = 2166136261;
        for b in key.bytes() {
            h = (h ^ b as u32).wrapping_mul(16777619);
        }
        // Tailwind 500 shades.
        const COLORS: [u32; 10] = [0xef4444, 0xf97316, 0xf59e0b, 0x84cc16, 0x10b981, 0x06b6d4, 0x3b82f6, 0x8b5cf6, 0xd946ef, 0xf43f5e];
        hex(COLORS[(h % 10) as usize])
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.panel;
        v.window_fill = self.card;
        v.extreme_bg_color = self.bg;
        v.faint_bg_color = mix(self.card, self.accent, 0.04);
        v.code.bg_color = self.code_bg;
        v.hyperlink_color = self.link;
        v.override_text_color = None;
        v.selection.bg_fill = with_alpha(self.accent, 0.38);
        v.selection.stroke = Stroke::new(1.0_f32, self.strong);
        let r = CornerRadius::same(R_MD);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = r;
        }
        // No hover/press growth on stock widgets: it nudges neighbours by a pixel.
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, self.text);
        v.widgets.inactive.weak_bg_fill = mix(self.card, self.accent, 0.06);
        v.widgets.inactive.bg_fill = mix(self.card, self.accent, 0.08);
        v.widgets.hovered.weak_bg_fill = with_alpha(self.accent, 0.2);
        v.widgets.hovered.bg_fill = with_alpha(self.accent, 0.25);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, with_alpha(self.accent, 0.5));
        v.widgets.active.weak_bg_fill = with_alpha(self.accent, 0.32);
        v.widgets.active.bg_fill = self.accent;
        v.widgets.open.weak_bg_fill = with_alpha(self.accent, 0.2);
        v.window_stroke = Stroke::new(1.0_f32, self.border);
        v.window_corner_radius = CornerRadius::same(R_LG);
        v.menu_corner_radius = CornerRadius::same(R_LG);
        v.window_shadow = Shadow { offset: [0, 10], blur: 32, spread: 0, color: self.shadow };
        v.popup_shadow = Shadow { offset: [0, 6], blur: 20, spread: 0, color: self.shadow };
        v.text_cursor.stroke = Stroke::new(2.0_f32, self.accent);
        v.indent_has_left_vline = false;
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);
        ctx.set_visuals(v);
        ctx.global_style_mut(|s| {
            s.spacing.item_spacing = egui::vec2(6.0, 4.0);
            s.spacing.button_padding = egui::vec2(10.0, 4.0);
            s.spacing.menu_margin = egui::Margin::same(6);
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.0));
            s.text_styles.insert(egui::TextStyle::Monospace, self.mono());
            s.animation_time = 0.16;
            s.spacing.scroll = egui::style::ScrollStyle::floating();
            s.spacing.scroll.floating_width = 6.0;
            // Not shown just because the pointer is over the area: the app shows them while
            // the wheel scrolls (see `App::scroll_bar_visibility`).
            s.spacing.scroll.active_handle_opacity = 0.0;
            s.spacing.scroll.active_background_opacity = 0.0;
        });
    }
}

/// Use nicer system fonts when available (including a real bold face); fall back to egui's built-ins.
pub fn icon_family() -> FontFamily {
    FontFamily::Name("icons".into())
}

/// Phosphor's filled variant, for the few icons that show an "on" state by filling in.
pub fn icon_fill_family() -> FontFamily {
    FontFamily::Name("icons-fill".into())
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let read = |paths: &[&str]| paths.iter().find_map(|p| std::fs::read(p).ok());

    // Bundled, so the app looks the same on every system (Noto, SIL Open Font License: see
    // assets/fonts/OFL.txt).
    let regular = Some(include_bytes!("../assets/fonts/NotoSans-Regular.ttf").to_vec());
    let bold = Some(include_bytes!("../assets/fonts/NotoSans-SemiBold.ttf").to_vec());
    let mono = Some(include_bytes!("../assets/fonts/NotoSansMono-Regular.ttf").to_vec());

    let prop = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    if let Some(data) = regular {
        fonts.font_data.insert("sys-regular".into(), FontData::from_owned(data).into());
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "sys-regular".into());
    }
    let mut bold_list = prop.clone();
    if let Some(data) = bold {
        fonts.font_data.insert("sys-bold".into(), FontData::from_owned(data).into());
        bold_list.insert(0, "sys-bold".into());
    } else if fonts.font_data.contains_key("sys-regular") {
        bold_list.insert(0, "sys-regular".into());
    }
    fonts.families.insert(Theme::bold_family(), bold_list);
    // Phosphor icon font in its own family for icon widgets.
    fonts.font_data.insert("phosphor".into(), egui_phosphor::Variant::Regular.font_data().into());
    fonts.families.insert(icon_family(), vec!["phosphor".into()]);
    fonts.font_data.insert("phosphor-fill".into(), egui_phosphor::Variant::Fill.font_data().into());
    fonts.families.insert(icon_fill_family(), vec!["phosphor-fill".into()]);
    // Also the last fallback for text, so an icon glyph inside a text span (image placeholders,
    // key hints) renders from the same set. Phosphor only uses private-use codepoints.
    for fam in [FontFamily::Proportional, Theme::bold_family(), FontFamily::Monospace] {
        fonts.families.entry(fam).or_default().push("phosphor".into());
    }

    // Symbol fallbacks (arrows, math, box drawing) for both UI and note text.
    let fallbacks: [(&str, &[&str]); 2] = [
        ("sys-symbols2", &["/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf", "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"]),
        (
            "sys-math",
            &[
                "/usr/share/fonts/noto/NotoSansMath-Regular.ttf",
                "/usr/share/fonts/truetype/noto/NotoSansMath-Regular.ttf",
                "C:\\Windows\\Fonts\\seguisym.ttf",
            ],
        ),
    ];
    for (name, paths) in fallbacks {
        if let Some(data) = read(paths) {
            fonts.font_data.insert(name.into(), FontData::from_owned(data).into());
            for fam in [FontFamily::Proportional, Theme::bold_family(), FontFamily::Monospace] {
                fonts.families.entry(fam).or_default().push(name.into());
            }
        }
    }
    // Math: a TeX-style font first, for its math italic letters and operators.
    let tex = read(&[
        "/usr/share/fonts/TTF/DejaVuMathTeXGyre.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuMathTeXGyre.ttf",
        "/usr/share/fonts/OTF/latinmodern-math.otf",
        "/usr/share/fonts/opentype/stix/STIXTwoMath-Regular.otf",
        "/usr/share/fonts/stix/STIXTwoMath-Regular.otf",
        "/System/Library/Fonts/Supplemental/STIXTwoMath.otf",
        "C:\\Windows\\Fonts\\cambria.ttc",
    ]);
    let mut math = Vec::new();
    if let Some(data) = tex {
        fonts.font_data.insert("tex-math".into(), FontData::from_owned(data).into());
        math.push("tex-math".to_string());
    }
    if fonts.font_data.contains_key("sys-math") {
        math.push("sys-math".to_string());
    }
    crate::math::HAS_MATH_FONT.store(!math.is_empty(), std::sync::atomic::Ordering::Relaxed);
    math.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(crate::math::family(), math);
    if let Some(data) = mono {
        fonts.font_data.insert("sys-mono".into(), FontData::from_owned(data).into());
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "sys-mono".into());
    }
    ctx.set_fonts(fonts);
}

/// Puts every smaller font on a line on the baseline of the line's largest one. egui places
/// each section at the bottom of its row, so smaller text (inline code, task boxes) sits lower
/// than the text around it, by the difference in the fonts' descents. A section's explicit line
/// height is centered on its text, which can move it up by any amount up to that difference:
/// that sets the line height. Sections already given a line height or alignment (superscripts)
/// are left alone.
pub fn align_baselines(fonts: &mut egui::epaint::text::FontsView<'_>, job: &mut egui::text::LayoutJob) {
    let mut metrics = |font: &FontId| {
        let g = fonts.layout_no_wrap("x".into(), font.clone(), Color32::WHITE);
        g.rows.first().and_then(|r| r.row.glyphs.first()).map(|g| (g.font_ascent, g.font_height))
    };
    let free = |f: &egui::TextFormat| f.line_height.is_none() && f.valign == egui::Align::BOTTOM;
    let Some(base) = job.sections.iter().filter(|s| free(&s.format)).map(|s| &s.format.font_id).max_by(|a, b| a.size.total_cmp(&b.size)).cloned()
    else {
        return;
    };
    let Some((asc_b, h_b)) = metrics(&base) else { return };
    for s in &mut job.sections {
        if !free(&s.format) || s.format.font_id == base {
            continue;
        }
        let Some((asc, h)) = metrics(&s.format.font_id) else { continue };
        if h >= h_b {
            continue;
        }
        // How much higher its ascent and its descent reach, compared with the base font.
        let (up, down) = (asc_b - asc, (h_b - asc_b) - (h - asc));
        if down <= up {
            // Bottom-aligned, it is `down` too low: a line height of h + 2 * down lifts it that far.
            s.format.line_height = Some(h + 2.0 * down.max(0.0));
        } else {
            // Top-aligned, it is `up` too high: a line height of h + 2 * up lowers it that far.
            s.format.valign = egui::Align::TOP;
            s.format.line_height = Some(h + 2.0 * up.max(0.0));
        }
    }
}

#[cfg(test)]
mod baseline_tests {
    use super::*;

    /// Task boxes and inline code, in a smaller monospace font, sit on the body text's baseline.
    #[test]
    fn smaller_fonts_share_the_baseline() {
        let ctx = egui::Context::default();
        // At 2x, where the gap is a whole pixel (at 1x it can round away).
        ctx.set_pixels_per_point(2.0);
        install_fonts(&ctx);
        let t = Theme::new(true, Accent::default().color(), 15.0, None);
        ctx.run_pass(egui::RawInput::default(), |_| {}).drop_without_applying_deltas();
        ctx.fonts_mut(|fonts| {
            let body = |c| egui::TextFormat { font_id: t.body(), color: c, ..Default::default() };
            let mono = |size: f32| egui::TextFormat { font_id: FontId::monospace(size), ..Default::default() };
            let mut job = egui::text::LayoutJob::default();
            job.append("[ ] ", 0.0, mono(t.mono().size));
            job.append("Press ", 0.0, body(Color32::WHITE));
            job.append("`Ctrl`", 0.0, mono(t.body().size * 0.9));
            let baselines = |job: egui::text::LayoutJob, fonts: &mut egui::epaint::text::FontsView<'_>| {
                let g = fonts.layout_job(job);
                let row = &g.rows[0];
                [0usize, 4, 10].map(|i| row.row.glyphs[i].pos.y)
            };
            let before = baselines(job.clone(), fonts);
            assert!(before[0] > before[1], "egui alone puts the smaller font lower: {before:?}");
            let height = fonts.layout_job(job.clone()).rows[0].height();
            align_baselines(fonts, &mut job);
            let after = baselines(job.clone(), fonts);
            assert!(after.iter().all(|y| (y - after[1]).abs() <= 0.5), "{before:?} -> {after:?}");
            assert_eq!(fonts.layout_job(job).rows[0].height(), height, "the row keeps its height");
        });
    }
}

#[cfg(test)]
mod contrast_tests {
    #[test]
    fn oklch_matches_reference() {
        // Reference values from the published OKLab matrices.
        assert_eq!(super::oklch(0.70, 0.14, 245.0), egui::Color32::from_rgb(0x46, 0xa6, 0xef));
        assert_eq!(super::oklch(1.0, 0.0, 0.0), egui::Color32::WHITE);
    }

    use super::*;

    #[test]
    fn text_meets_aa() {
        for dark in [true, false] {
            for a in Accent::ALL {
                let t = Theme::new(dark, a.color(), 15.0, None);
                for (name, c) in [("text", t.text), ("muted", t.muted), ("faint", t.faint), ("link", t.link)] {
                    let r = contrast(c, t.bg);
                    assert!(r >= 4.5, "{name} {r:.2} dark={dark} {:?}", a);
                }
                assert!(contrast(t.on_accent, t.accent_solid) >= 4.5, "button {:?} dark={dark}", a);
            }
        }
    }
}

/// A custom theme: a `.theme` file of `key = #rrggbb` lines in the themes folder. Lines under a
/// `[dark]` or `[light]` header apply only in that mode; the rest apply in both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeFile {
    pub name: String,
    shared: Vec<(String, Color32)>,
    dark: Vec<(String, Color32)>,
    light: Vec<(String, Color32)>,
    /// Lines that couldn't be read, for the settings page to point out.
    pub problems: Vec<String>,
}

impl ThemeFile {
    pub fn parse(name: &str, text: &str) -> ThemeFile {
        let mut f = ThemeFile { name: name.to_string(), ..Default::default() };
        let mut section = 0; // 0 shared, 1 dark, 2 light
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split(" # ").next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match line.to_ascii_lowercase().as_str() {
                "[dark]" => {
                    section = 1;
                    continue;
                }
                "[light]" => {
                    section = 2;
                    continue;
                }
                _ => {}
            }
            let parsed = line.split_once('=').and_then(|(k, v)| Some((k.trim().to_ascii_lowercase(), parse_color(v.trim())?)));
            match parsed {
                Some(kv) => [&mut f.shared, &mut f.dark, &mut f.light][section].push(kv),
                None => f.problems.push(format!("line {}: {}", n + 1, raw.trim())),
            }
        }
        f
    }

    pub fn color(&self, key: &str, dark: bool) -> Option<Color32> {
        let mode = if dark { &self.dark } else { &self.light };
        let find = |list: &Vec<(String, Color32)>| list.iter().rev().find(|(k, _)| k == key).map(|(_, c)| *c);
        find(mode).or_else(|| find(&self.shared))
    }

    /// Whether the theme changes anything in this mode (a dark-only theme leaves light mode alone).
    pub fn covers(&self, dark: bool) -> bool {
        !self.shared.is_empty() || !(if dark { &self.dark } else { &self.light }).is_empty()
    }
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
pub fn parse_color(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    let v = |i: usize, len: usize| u8::from_str_radix(h.get(i..i + len)?, 16).ok();
    match h.len() {
        3 => Some(Color32::from_rgb(v(0, 1)? * 17, v(1, 1)? * 17, v(2, 1)? * 17)),
        6 => Some(Color32::from_rgb(v(0, 2)?, v(2, 2)?, v(4, 2)?)),
        8 => Some(Color32::from_rgba_unmultiplied(v(0, 2)?, v(2, 2)?, v(4, 2)?, v(6, 2)?)),
        _ => None,
    }
}

pub fn themes_dir() -> Option<std::path::PathBuf> {
    crate::config_dir().map(|d| d.join("musubi").join("themes"))
}

/// Starter themes, written once when the themes folder is first created, so there is something
/// to pick and an example to copy.
const STARTERS: [(&str, &str); 3] = [
    (
        "Dusk",
        "# Dusk: deep blue-violet evenings, soft lavender paper by day.\n\
         # Any color can be set; background and text alone are enough, the rest is mixed from them.\n\
         \n\
         [dark]\n\
         background = #1e1b2e\n\
         text = #d9d4ec\n\
         accent = #a78bfa\n\
         syntax-string = #f9c97c\n\
         \n\
         [light]\n\
         background = #faf8ff\n\
         text = #3b3551\n\
         accent = #7c3aed\n",
    ),
    (
        "Sepia",
        "# Sepia: warm paper and brown ink, easy on the eyes for long reading.\n\
         \n\
         [light]\n\
         background = #f6efe2\n\
         text = #4a3f35\n\
         accent = #b45309\n\
         highlight = #f5c54266\n\
         \n\
         [dark]\n\
         background = #221d17\n\
         text = #e6dccb\n\
         accent = #e0a458\n",
    ),
    (
        "Frost",
        "# Frost: cool blue-grays with a clear blue accent.\n\
         \n\
         [dark]\n\
         background = #1b222c\n\
         text = #d3dbe6\n\
         accent = #60a5fa\n\
         \n\
         [light]\n\
         background = #f3f6fa\n\
         text = #2e3a4b\n\
         accent = #2563eb\n",
    ),
];

/// Every `.theme` file in the themes folder, sorted by name. Creates the folder with the starter
/// themes the first time.
pub fn load_themes() -> Vec<ThemeFile> {
    let Some(dir) = themes_dir() else { return vec![] };
    if !dir.exists() && std::fs::create_dir_all(&dir).is_ok() {
        for (name, text) in STARTERS {
            let _ = crate::vault::write_atomic(&dir.join(format!("{name}.theme")), text.as_bytes());
        }
    }
    let mut out: Vec<ThemeFile> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            if path.extension()? != "theme" {
                return None;
            }
            let name = path.file_stem()?.to_string_lossy().into_owned();
            Some(ThemeFile::parse(&name, &std::fs::read_to_string(&path).ok()?))
        })
        .collect();
    out.sort_by_key(|f| f.name.to_lowercase());
    out
}

#[cfg(test)]
mod theme_file_tests {
    use super::*;

    #[test]
    fn sections_and_mixing() {
        let f = ThemeFile::parse("T", "accent = #f00\n[dark]\nbackground = #102030 # night\nnope = 12\n[light]\ntext = #000000\n");
        assert_eq!(f.problems.len(), 1);
        let d = Theme::new(true, Color32::BLUE, 15.0, Some(&f));
        assert_eq!(d.accent, Color32::from_rgb(255, 0, 0));
        assert_eq!(d.bg, Color32::from_rgb(0x10, 0x20, 0x30));
        assert_ne!(d.card, Theme::new(true, Color32::BLUE, 15.0, None).card, "derived from the new background");
        let l = Theme::new(false, Color32::BLUE, 15.0, Some(&f));
        assert_eq!(l.bg, Color32::WHITE, "dark-only background leaves light mode alone");
        assert_eq!(l.text, Color32::BLACK);
        assert!(contrast(l.link, l.bg) >= 4.5);
        for (name, text) in STARTERS {
            let f = ThemeFile::parse(name, text);
            assert!(f.problems.is_empty(), "{name}: {:?}", f.problems);
            assert!(f.covers(true) && f.covers(false));
        }
    }
}
