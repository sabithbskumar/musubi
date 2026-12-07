//! Export a note to PDF. The note's block tree is laid out onto A4 pages here and written as a
//! PDF by hand: fonts are the system's TrueType fonts, embedded as subsets (only the glyphs the
//! note uses), so text stays selectable and searchable and files stay small. Images are embedded,
//! web links stay clickable, and pages are numbered.
//!
//! Math is shown as its LaTeX source in a monospaced font; the app's own math renderer draws to
//! the screen, not to PDF.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use egui::Color32;

use crate::markdown::{Block, Doc, Inlines, LinkTarget};
use crate::media::Media;
use crate::theme::{Theme, mix};
use crate::vault::Vault;

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN_X: f32 = 60.0;
const MARGIN_TOP: f32 = 56.0;
const MARGIN_BOTTOM: f32 = 64.0;
const BODY: f32 = 10.5;
const LINE: f32 = 1.5;
const BLOCK_GAP: f32 = 7.0;

type Rgb = [f32; 3];

fn rgb(c: Color32) -> Rgb {
    // Translucent theme colors (highlights) are flattened onto the white page.
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let a = a as f32 / 255.0;
    let f = |v: u8| (v as f32 / 255.0) * a + (1.0 - a);
    [f(r), f(g), f(b)]
}

// ---------- fonts ----------

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
}

struct Font {
    name: String,
    data: Vec<u8>,
    upem: f32,
    ascent: f32,
    descent: f32,
    bbox: [i16; 4],
    italic: bool,
    /// Glyphs used, with the text each stands for (for copy and search).
    used: BTreeMap<u16, char>,
}

impl Font {
    fn load(path: &str) -> Option<Font> {
        let data = std::fs::read(path).ok()?;
        let face = ttf_parser::Face::parse(&data, 0).ok()?;
        // Only TrueType outlines can be embedded as FontFile2.
        face.tables().glyf?;
        let bb = face.global_bounding_box();
        let upem = face.units_per_em() as f32;
        let (ascent, descent) = (face.ascender() as f32 / upem, face.descender() as f32 / upem);
        let italic = face.is_italic() || face.is_oblique();
        let name = std::path::Path::new(path).file_stem()?.to_string_lossy().replace([' ', '(', ')', '/'], "");
        Some(Font { name, data, upem, ascent, descent, bbox: [bb.x_min, bb.y_min, bb.x_max, bb.y_max], italic, used: BTreeMap::new() })
    }
}

const FONT_PATHS: [(Kind, &[&str]); 5] = [
    (
        Kind::Regular,
        &[
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ],
    ),
    (
        Kind::Bold,
        &[
            "/usr/share/fonts/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ],
    ),
    (
        Kind::Italic,
        &[
            "/usr/share/fonts/noto/NotoSans-Italic.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Italic.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Oblique.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf",
            "/usr/share/fonts/liberation/LiberationSans-Italic.ttf",
            "/System/Library/Fonts/Supplemental/Arial Italic.ttf",
            "C:\\Windows\\Fonts\\ariali.ttf",
        ],
    ),
    (
        Kind::BoldItalic,
        &[
            "/usr/share/fonts/noto/NotoSans-BoldItalic.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-BoldItalic.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-BoldOblique.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf",
            "/usr/share/fonts/liberation/LiberationSans-BoldItalic.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold Italic.ttf",
            "C:\\Windows\\Fonts\\arialbi.ttf",
        ],
    ),
    (
        Kind::Mono,
        &[
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
            "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
            "/System/Library/Fonts/Supplemental/Courier New.ttf",
            "C:\\Windows\\Fonts\\consola.ttf",
        ],
    ),
];

/// Wide-coverage fonts tried, in order, for characters the main fonts lack (symbols, arrows,
/// box drawing, other scripts).
const FALLBACK_PATHS: &[&str] = &[
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansMath-Regular.ttf",
    "/usr/share/fonts/gnu-free/FreeSerif.ttf",
    "C:\\Windows\\Fonts\\seguisym.ttf",
];

struct Fonts {
    list: Vec<Font>,
    by_kind: HashMap<Kind, usize>,
    fallbacks: Vec<usize>,
    /// (font, char) -> (glyph, advance in em)
    cache: HashMap<(usize, char), Option<(u16, f32)>>,
}

/// A glyph placed in a line: which font, which glyph, how wide (pt) and what character.
#[derive(Clone, Copy, Debug)]
struct G {
    font: usize,
    gid: u16,
    adv: f32,
    ch: char,
}

impl Fonts {
    fn load() -> Result<Fonts, String> {
        let mut list = Vec::new();
        let mut by_kind = HashMap::new();
        let mut loaded: HashMap<&str, usize> = HashMap::new();
        for (kind, paths) in FONT_PATHS {
            if let Some((path, f)) = paths.iter().find_map(|p| Font::load(p).map(|f| (*p, f))) {
                by_kind.insert(kind, list.len());
                loaded.insert(path, list.len());
                list.push(f);
            }
        }
        if !by_kind.contains_key(&Kind::Regular) {
            return Err("no TrueType font was found to embed (install Noto Sans or DejaVu Sans)".into());
        }
        let mut fallbacks = Vec::new();
        for p in FALLBACK_PATHS {
            if let Some(&i) = loaded.get(p) {
                fallbacks.push(i);
            } else if let Some(f) = Font::load(p) {
                loaded.insert(p, list.len());
                fallbacks.push(list.len());
                list.push(f);
            }
        }
        Ok(Fonts { list, by_kind, fallbacks, cache: HashMap::new() })
    }

    fn font_for(&self, kind: Kind) -> (usize, bool) {
        // Missing faces fall back to a related one; a missing italic is slanted instead.
        let order: &[Kind] = match kind {
            Kind::Regular => &[Kind::Regular],
            Kind::Bold => &[Kind::Bold, Kind::Regular],
            Kind::Italic => &[Kind::Italic, Kind::Regular],
            Kind::BoldItalic => &[Kind::BoldItalic, Kind::Bold, Kind::Italic, Kind::Regular],
            Kind::Mono => &[Kind::Mono, Kind::Regular],
        };
        let i = order.iter().find_map(|k| self.by_kind.get(k)).copied().unwrap_or(self.by_kind[&Kind::Regular]);
        let wants_italic = matches!(kind, Kind::Italic | Kind::BoldItalic);
        (i, wants_italic && !self.list[i].italic)
    }

    fn lookup(&mut self, font: usize, ch: char) -> Option<(u16, f32)> {
        if let Some(hit) = self.cache.get(&(font, ch)) {
            return *hit;
        }
        let f = &self.list[font];
        let face = ttf_parser::Face::parse(&f.data, 0).ok();
        let r = face.and_then(|face| {
            let g = face.glyph_index(ch)?;
            Some((g.0, face.glyph_hor_advance(g).unwrap_or(0) as f32 / f.upem))
        });
        self.cache.insert((font, ch), r);
        r
    }

    /// Glyphs for `text` in `kind` at `size`, each from the first font that has it.
    fn shape(&mut self, kind: Kind, size: f32, text: &str) -> (Vec<G>, bool) {
        let (main, slant) = self.font_for(kind);
        let mut out = Vec::with_capacity(text.len());
        for ch in text.chars() {
            let ch = if ch == '\t' { ' ' } else { ch };
            if ch.is_control() {
                continue;
            }
            let found = std::iter::once(main).chain(self.fallbacks.clone()).find_map(|f| self.lookup(f, ch).filter(|(g, _)| *g != 0).map(|r| (f, r)));
            let (font, (gid, adv)) = match found {
                Some(x) => x,
                None => (main, self.lookup(main, '?').unwrap_or((0, 0.5))),
            };
            self.list[font].used.insert(gid, ch);
            out.push(G { font, gid, adv: adv * size, ch });
        }
        (out, slant)
    }

    fn ascent(&self, kind: Kind) -> f32 {
        self.list[self.font_for(kind).0].ascent
    }
}

// ---------- page content ----------

#[derive(Clone, Debug)]
enum Op {
    /// Glyphs from one font on one baseline. `y` is the baseline, from the item's top.
    Text {
        x: f32,
        y: f32,
        font: usize,
        size: f32,
        color: Rgb,
        gids: Vec<u16>,
        slant: bool,
    },
    Fill {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: Rgb,
    },
    Stroke {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: Rgb,
    },
    Image {
        idx: usize,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
    },
    Link {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        uri: String,
    },
}

/// A container drawn beside or behind everything inside it (quote bars, callout and code
/// backgrounds), repeated on every line so it continues across page breaks.
#[derive(Clone, Debug)]
enum Deco {
    Bar { x: f32, w: f32, color: Rgb },
    Fill { x0: f32, x1: f32, color: Rgb },
}

/// One unbreakable strip of the page: a line of text, an image, a table row or a gap.
struct Item {
    h: f32,
    ops: Vec<Op>,
    deco: Vec<Deco>,
    /// Kept on the same page as the next item (headings).
    keep_with_next: bool,
}

struct Img {
    w: u32,
    h: u32,
    rgb: Vec<u8>,
    alpha: Option<Vec<u8>>,
}

#[derive(Clone)]
struct Style {
    kind: Kind,
    size: f32,
    color: Rgb,
    bg: Option<Rgb>,
    underline: bool,
    strike: bool,
    sup: bool,
    uri: Option<String>,
}

struct Piece {
    x: f32,
    glyphs: Vec<G>,
    style: usize,
    slant: bool,
}

struct Line {
    pieces: Vec<Piece>,
    width: f32,
}

struct Layout<'a> {
    fonts: &'a mut Fonts,
    t: Theme,
    vault: &'a Vault,
    media: &'a mut Media,
    note: String,
    items: Vec<Item>,
    images: Vec<Img>,
    deco: Vec<Deco>,
    left: f32,
    right: f32,
    /// Color for plain text (dimmed inside quotes, footnotes and done tasks).
    ink: Rgb,
    embed_depth: usize,
}

impl Layout<'_> {
    fn push(&mut self, h: f32, ops: Vec<Op>) {
        self.items.push(Item { h, ops, deco: self.deco.clone(), keep_with_next: false });
    }

    fn gap(&mut self, h: f32) {
        if h > 0.0 {
            self.push(h, vec![]);
        }
    }

    fn style_of(&self, s: &crate::markdown::Span, size: f32, bold_all: bool, base: Rgb) -> Style {
        let st = &s.style;
        let bold = st.bold || bold_all;
        let mut kind = match (bold, st.italic) {
            (true, true) => Kind::BoldItalic,
            (true, false) => Kind::Bold,
            (false, true) => Kind::Italic,
            _ => Kind::Regular,
        };
        let mut style = Style { kind, size, color: base, bg: None, underline: false, strike: st.strike, sup: st.sup, uri: None };
        if st.code || st.math {
            kind = Kind::Mono;
            style.kind = kind;
            style.size = size * 0.9;
            style.color = rgb(self.t.code);
            style.bg = Some(rgb(self.t.code_bg));
            if st.math {
                style.color = base;
            }
        }
        if st.highlight {
            style.bg = Some(rgb(self.t.highlight_bg));
        }
        if st.sup {
            style.size = size * 0.7;
        }
        match &s.link {
            Some(LinkTarget::Url(u)) => {
                style.color = rgb(self.t.link);
                style.underline = true;
                style.uri = Some(u.clone());
            }
            Some(LinkTarget::Wiki(_)) | Some(LinkTarget::Footnote(_)) => style.color = rgb(self.t.link),
            Some(LinkTarget::Tag(tag)) => {
                let c = self.t.hashed_color(tag);
                style.color = rgb(crate::theme::ensure_contrast(c, Color32::WHITE, Color32::BLACK, 4.5));
                style.bg = Some(rgb(crate::theme::with_alpha(c, 0.12)));
            }
            None => {}
        }
        style
    }

    /// Wraps styled text into lines no wider than `width`, breaking at spaces (or anywhere in a
    /// word too long for a line) and at hard line breaks.
    fn wrap(&mut self, runs: &[(Style, String)], width: f32) -> Vec<Line> {
        let mut lines = vec![Line { pieces: vec![], width: 0.0 }];
        // Words: (style index, glyphs, trailing space glyphs); a newline is a word of its own.
        enum Word {
            Text(usize, Vec<G>, Vec<G>, bool),
            Break,
        }
        let mut words: Vec<Word> = Vec::new();
        for (si, (style, text)) in runs.iter().enumerate() {
            for (pi, part) in text.split('\n').enumerate() {
                if pi > 0 {
                    words.push(Word::Break);
                }
                let mut rest = part;
                while !rest.is_empty() {
                    let end = rest.find(' ').unwrap_or(rest.len());
                    let spaces = rest[end..].len() - rest[end..].trim_start_matches(' ').len();
                    let (g, slant) = self.fonts.shape(style.kind, style.size, &rest[..end]);
                    let (sp, _) = self.fonts.shape(style.kind, style.size, &rest[end..end + spaces]);
                    words.push(Word::Text(si, g, sp, slant));
                    rest = &rest[end + spaces..];
                }
            }
        }
        let mut x = 0.0_f32;
        let mut pending_space: Option<(usize, Vec<G>, bool)> = None;
        for w in words {
            match w {
                Word::Break => {
                    lines.push(Line { pieces: vec![], width: 0.0 });
                    x = 0.0;
                    pending_space = None;
                }
                Word::Text(si, glyphs, space, slant) => {
                    let ww: f32 = glyphs.iter().map(|g| g.adv).sum();
                    let sw: f32 = pending_space.as_ref().map_or(0.0, |(_, s, _)| s.iter().map(|g| g.adv).sum());
                    if x > 0.0 && x + sw + ww > width {
                        lines.push(Line { pieces: vec![], width: 0.0 });
                        x = 0.0;
                        pending_space = None;
                    } else if let Some((psi, sp, ps)) = pending_space.take()
                        && x > 0.0
                    {
                        let line = lines.last_mut().unwrap();
                        line.pieces.push(Piece { x, glyphs: sp, style: psi, slant: ps });
                        x += sw;
                    }
                    // A word longer than a whole line is split wherever it has to be.
                    let mut glyphs = glyphs;
                    while !glyphs.is_empty() {
                        let mut take = glyphs.len();
                        let mut wsum = 0.0;
                        if x + glyphs.iter().map(|g| g.adv).sum::<f32>() > width {
                            take = 0;
                            for g in &glyphs {
                                if x + wsum + g.adv > width && (take > 0 || x > 0.0) {
                                    break;
                                }
                                wsum += g.adv;
                                take += 1;
                            }
                        }
                        if take == 0 {
                            lines.push(Line { pieces: vec![], width: 0.0 });
                            x = 0.0;
                            continue;
                        }
                        let rest = glyphs.split_off(take);
                        let w: f32 = glyphs.iter().map(|g| g.adv).sum();
                        lines.last_mut().unwrap().pieces.push(Piece { x, glyphs, style: si, slant });
                        x += w;
                        glyphs = rest;
                        if !glyphs.is_empty() {
                            lines.push(Line { pieces: vec![], width: 0.0 });
                            x = 0.0;
                        }
                    }
                    lines.last_mut().unwrap().width = x;
                    if !space.is_empty() {
                        pending_space = Some((si, space, slant));
                    }
                }
            }
        }
        lines
    }

    /// Lays out a paragraph of styled runs from `self.left + indent`, one item per line.
    fn text(&mut self, runs: Vec<(Style, String)>, indent: f32, line_h: f32, align_center: bool) -> f32 {
        let width = (self.right - self.left - indent).max(20.0);
        let lines = self.wrap(&runs, width);
        let max_size = runs.iter().map(|(s, _)| if s.sup { 0.0 } else { s.size }).fold(0.0_f32, f32::max).max(1.0);
        let mut total = 0.0;
        for line in lines {
            let h = max_size * line_h;
            let asc = runs.iter().map(|(s, _)| self.fonts.ascent(s.kind) * s.size).fold(0.0_f32, f32::max);
            // Center the text's ascent and descent in the line box.
            let baseline = (h - max_size * 1.2) / 2.0 + asc.min(max_size * 1.05);
            let shift = if align_center { (width - line.width) / 2.0 } else { 0.0 };
            let mut ops = Vec::new();
            for p in &line.pieces {
                let st = &runs[p.style].0;
                let x = self.left + indent + shift + p.x;
                let w: f32 = p.glyphs.iter().map(|g| g.adv).sum();
                let only_space = p.glyphs.iter().all(|g| g.ch == ' ');
                if let Some(bg) = st.bg
                    && !only_space
                {
                    ops.push(Op::Fill { x: x - 1.5, y: baseline - st.size * 0.95, w: w + 3.0, h: st.size * 1.25, color: bg });
                }
                let y = if st.sup { baseline - max_size * 0.38 } else { baseline };
                // One text op per font run inside the piece (fallback glyphs switch fonts).
                let mut gx = x;
                let mut start = 0;
                for i in 1..=p.glyphs.len() {
                    if i == p.glyphs.len() || p.glyphs[i].font != p.glyphs[start].font {
                        let gids: Vec<u16> = p.glyphs[start..i].iter().map(|g| g.gid).collect();
                        if !only_space {
                            ops.push(Op::Text { x: gx, y, font: p.glyphs[start].font, size: st.size, color: st.color, gids, slant: p.slant });
                        }
                        gx += p.glyphs[start..i].iter().map(|g| g.adv).sum::<f32>();
                        start = i;
                    }
                }
                if st.underline && !only_space {
                    ops.push(Op::Stroke { x0: x, y0: y + st.size * 0.15, x1: x + w, y1: y + st.size * 0.15, width: 0.5, color: st.color });
                }
                if st.strike && !only_space {
                    ops.push(Op::Stroke { x0: x, y0: y - st.size * 0.3, x1: x + w, y1: y - st.size * 0.3, width: 0.6, color: st.color });
                }
                if let Some(uri) = &st.uri {
                    ops.push(Op::Link { x, y: baseline - st.size, w, h: st.size * 1.3, uri: uri.clone() });
                }
            }
            self.push(h, ops);
            total += h;
        }
        total
    }

    fn runs(&self, inl: &Inlines, size: f32, bold: bool, color: Rgb) -> Vec<(Style, String)> {
        inl.iter().map(|s| (self.style_of(s, size, bold, color), s.text.clone())).collect()
    }

    fn blocks(&mut self, blocks: &[Block], depth: usize) {
        for (i, b) in blocks.iter().enumerate() {
            if i > 0 {
                self.gap(if depth == 0 { BLOCK_GAP } else { 3.0 });
            }
            self.block(b, depth);
        }
    }

    fn block(&mut self, b: &Block, depth: usize) {
        let t = self.t.clone();
        match b {
            Block::Heading { level, text, .. } => {
                let size = [20.0, 16.5, 14.0, 12.5, 11.5, 11.0][(*level as usize - 1).min(5)];
                self.gap(if *level <= 2 { 9.0 } else { 5.0 });
                let runs = self.runs(text, size, true, rgb(t.strong));
                let start = self.items.len();
                self.text(runs, 0.0, 1.3, false);
                if *level <= 2 {
                    let (l, r) = (self.left, self.right);
                    self.push(6.0, vec![Op::Stroke { x0: l, y0: 3.0, x1: r, y1: 3.0, width: 0.6, color: rgb(t.border) }]);
                }
                for it in &mut self.items[start..] {
                    it.keep_with_next = true;
                }
            }
            Block::Paragraph(inl) => {
                let runs = self.runs(inl, BODY, false, self.ink);
                self.text(runs, 0.0, LINE, false);
            }
            Block::Code { lang, text } => self.code(lang, text),
            Block::Quote(blocks) => {
                let (left, ink) = (self.left, self.ink);
                self.deco.push(Deco::Bar { x: left, w: 2.5, color: rgb(mix(t.accent, Color32::WHITE, 0.3)) });
                self.left += 14.0;
                self.ink = rgb(t.muted);
                self.blocks(blocks, depth + 1);
                self.ink = ink;
                self.left = left;
                self.deco.pop();
            }
            Block::List { start, items } => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.gap(2.0);
                    }
                    let first = self.items.len();
                    let (left, ink) = (self.left, self.ink);
                    self.left += 18.0;
                    let done = item.task.as_ref().is_some_and(|(c, _)| *c);
                    if done {
                        self.ink = rgb(t.faint);
                    }
                    self.blocks(&item.blocks, depth + 1);
                    self.ink = ink;
                    self.left = left;
                    if item.blocks.is_empty() {
                        self.gap(BODY * LINE);
                    }
                    // The marker goes on the item's first line.
                    let line_h = self.items.get(first).map_or(BODY * LINE, |it| it.h);
                    let cy = line_h / 2.0;
                    let x = self.left + 3.0;
                    let ops = match (&item.task, start) {
                        (Some((checked, _)), _) => {
                            let s = 8.5;
                            let (bx, by) = (x, cy - s / 2.0);
                            let mut ops = Vec::new();
                            if *checked {
                                ops.push(Op::Fill { x: bx, y: by, w: s, h: s, color: rgb(t.accent_solid) });
                                ops.push(Op::Stroke { x0: bx + 1.8, y0: by + 4.4, x1: bx + 3.6, y1: by + 6.3, width: 1.2, color: [1.0; 3] });
                                ops.push(Op::Stroke { x0: bx + 3.6, y0: by + 6.3, x1: bx + 6.9, y1: by + 2.2, width: 1.2, color: [1.0; 3] });
                            } else {
                                let c = rgb(t.muted);
                                for (x0, y0, x1, y1) in
                                    [(bx, by, bx + s, by), (bx + s, by, bx + s, by + s), (bx + s, by + s, bx, by + s), (bx, by + s, bx, by)]
                                {
                                    ops.push(Op::Stroke { x0, y0, x1, y1, width: 0.8, color: c });
                                }
                            }
                            ops
                        }
                        (None, Some(n)) => {
                            let label = format!("{}.", n + i as u64);
                            let (g, _) = self.fonts.shape(Kind::Regular, BODY, &label);
                            let font = g.first().map_or(0, |g| g.font);
                            let gids = g.iter().map(|g| g.gid).collect();
                            let base = cy + BODY * 0.36;
                            vec![Op::Text { x: x - 2.0, y: base, font, size: BODY, color: rgb(t.muted), gids, slant: false }]
                        }
                        (None, None) => {
                            let r = if depth == 0 { 1.9 } else { 1.6 };
                            let c = rgb(t.muted);
                            if depth.is_multiple_of(2) {
                                vec![Op::Fill { x: x + 2.0, y: cy - r, w: r * 2.0, h: r * 2.0, color: c }]
                            } else {
                                vec![Op::Stroke { x0: x + 2.0, y0: cy, x1: x + 2.0 + r * 2.0, y1: cy, width: 0.8, color: c }]
                            }
                        }
                    };
                    if let Some(it) = self.items.get_mut(first) {
                        it.ops.extend(ops);
                    }
                }
            }
            Block::Table { header, rows } => self.table(header, rows),
            Block::Rule => {
                let (l, r) = (self.left, self.right);
                self.push(14.0, vec![Op::Stroke { x0: l, y0: 7.0, x1: r, y1: 7.0, width: 0.6, color: rgb(t.border) }]);
            }
            Block::Callout { kind, title, blocks, .. } => {
                let (base, _) = callout_color(kind);
                let fill = rgb(mix(Color32::WHITE, base, 0.08));
                let ink = rgb(crate::theme::ensure_contrast(base, Color32::WHITE, Color32::BLACK, 4.5));
                let (left, right) = (self.left, self.right);
                self.deco.push(Deco::Fill { x0: left, x1: right, color: fill });
                self.deco.push(Deco::Bar { x: left, w: 2.5, color: rgb(base) });
                self.left += 14.0;
                self.right -= 12.0;
                self.gap(7.0);
                let title_runs = if title.is_empty() {
                    let mut name = kind.clone();
                    if let Some(c) = name.get_mut(..1) {
                        c.make_ascii_uppercase();
                    }
                    let style = Style { kind: Kind::Bold, size: BODY, color: ink, bg: None, underline: false, strike: false, sup: false, uri: None };
                    vec![(style, name)]
                } else {
                    self.runs(title, BODY, true, ink)
                };
                self.text(title_runs, 0.0, LINE, false);
                if !blocks.is_empty() {
                    self.gap(3.0);
                    self.blocks(blocks, depth + 1);
                }
                self.gap(7.0);
                self.left = left;
                self.right = right;
                self.deco.pop();
                self.deco.pop();
            }
            Block::Embed(e) => self.embed(e, depth),
            Block::Math(src) => {
                let style =
                    Style { kind: Kind::Mono, size: BODY * 0.95, color: self.ink, bg: None, underline: false, strike: false, sup: false, uri: None };
                self.gap(3.0);
                self.text(vec![(style, src.clone())], 0.0, 1.45, true);
                self.gap(3.0);
            }
        }
    }

    fn code(&mut self, lang: &str, text: &str) {
        let t = self.t.clone();
        let (left, right) = (self.left, self.right);
        self.deco.push(Deco::Fill { x0: left, x1: right, color: rgb(t.code_bg) });
        self.left += 10.0;
        self.right -= 10.0;
        self.gap(7.0);
        if !lang.is_empty() {
            let style =
                Style { kind: Kind::Regular, size: 7.5, color: rgb(t.faint), bg: None, underline: false, strike: false, sup: false, uri: None };
            self.text(vec![(style, lang.to_string())], 0.0, 1.4, false);
        }
        let size = 8.8;
        // Syntax colors per token, one text call per source line so lines stay intact.
        let toks = crate::syntax::tokens(text, lang);
        let mut runs: Vec<(Style, String)> = Vec::new();
        for (r, kind) in toks {
            let color = rgb(crate::syntax::color(kind, &t, t.text));
            let style = Style { kind: Kind::Mono, size, color, bg: None, underline: false, strike: false, sup: false, uri: None };
            runs.push((style, text[r].to_string()));
        }
        if runs.is_empty() {
            self.gap(size * 1.4);
        } else {
            self.text(runs, 0.0, 1.4, false);
        }
        self.gap(7.0);
        self.left = left;
        self.right = right;
        self.deco.pop();
    }

    fn table(&mut self, header: &[Inlines], rows: &[Vec<Inlines>]) {
        let t = self.t.clone();
        let cols = header.len().max(rows.iter().map(Vec::len).max().unwrap_or(0)).max(1);
        let pad = 6.0;
        let avail = self.right - self.left;
        // Columns start at their natural width and share what's left over; when the table is too
        // wide, the widest columns give up room first.
        let mut natural = vec![30.0_f32; cols];
        for (ri, row) in std::iter::once(header).chain(rows.iter().map(Vec::as_slice)).enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let runs = self.runs(cell, BODY, ri == 0, self.ink);
                let w: f32 = runs.iter().map(|(s, text)| self.fonts.shape(s.kind, s.size, text).0.iter().map(|g| g.adv).sum::<f32>()).sum();
                natural[c] = natural[c].max(w + pad * 2.0 + 1.0);
            }
        }
        let total: f32 = natural.iter().sum();
        let widths: Vec<f32> = if total <= avail {
            natural.clone()
        } else {
            let mut w = natural.clone();
            let mut excess = total - avail;
            while excess > 0.5 {
                let max = w.iter().cloned().fold(0.0_f32, f32::max);
                let n = w.iter().filter(|x| (**x - max).abs() < 0.5).count() as f32;
                let second = w.iter().cloned().filter(|x| *x < max - 0.5).fold(0.0_f32, f32::max).max(40.0);
                let cut = ((max - second) * n).min(excess);
                for x in w.iter_mut().filter(|x| (**x - max).abs() < 0.5) {
                    *x -= cut / n;
                }
                excess -= cut;
                if max <= 40.5 {
                    break;
                }
            }
            w
        };
        let border = rgb(t.border);
        let all_rows: Vec<(bool, &[Inlines])> = std::iter::once((true, header)).chain(rows.iter().map(|r| (false, r.as_slice()))).collect();
        let table_w: f32 = widths.iter().sum();
        for (ri, (is_head, row)) in all_rows.iter().enumerate() {
            // Lay each cell out on its own, then merge the cells' lines into one row item.
            let mut cells: Vec<(f32, Vec<Item>)> = Vec::new();
            let mut x = self.left;
            for (c, w) in widths.iter().enumerate() {
                let saved = (std::mem::take(&mut self.items), self.left, self.right, std::mem::take(&mut self.deco));
                self.left = x + pad;
                self.right = x + w - pad;
                if let Some(cell) = row.get(c) {
                    let runs = self.runs(cell, BODY, *is_head, if *is_head { rgb(t.strong) } else { self.ink });
                    self.text(runs, 0.0, 1.4, false);
                }
                let items = std::mem::replace(&mut self.items, saved.0);
                (self.left, self.right, self.deco) = (saved.1, saved.2, saved.3);
                let h: f32 = items.iter().map(|i| i.h).sum();
                cells.push((h, items));
                x += w;
            }
            let h = cells.iter().map(|(h, _)| *h).fold(0.0_f32, f32::max) + pad;
            let mut ops = Vec::new();
            if *is_head {
                ops.push(Op::Fill { x: self.left, y: 0.0, w: table_w, h, color: rgb(t.table_header) });
            } else if ri % 2 == 0 {
                ops.push(Op::Fill { x: self.left, y: 0.0, w: table_w, h, color: rgb(t.table_stripe) });
            }
            for (_, items) in cells {
                let mut y = pad / 2.0;
                for it in items {
                    for op in it.ops {
                        ops.push(shift(op, y));
                    }
                    y += it.h;
                }
            }
            // Grid lines: a top edge for the first row, and every row's bottom and column edges.
            let (l, r) = (self.left, self.left + table_w);
            if ri == 0 {
                ops.push(Op::Stroke { x0: l, y0: 0.0, x1: r, y1: 0.0, width: 0.6, color: border });
            }
            ops.push(Op::Stroke { x0: l, y0: h, x1: r, y1: h, width: 0.6, color: border });
            let mut cx = l;
            ops.push(Op::Stroke { x0: cx, y0: 0.0, x1: cx, y1: h, width: 0.6, color: border });
            for w in &widths {
                cx += w;
                ops.push(Op::Stroke { x0: cx, y0: 0.0, x1: cx, y1: h, width: 0.6, color: border });
            }
            self.push(h, ops);
        }
    }

    fn embed(&mut self, e: &crate::markdown::Embed, depth: usize) {
        let t = self.t.clone();
        let name = e.name();
        if crate::media::is_image(name) && !name.contains("://") {
            if let Some(rel) = self.vault.resolve_file(name, &self.note)
                && let Some(img) = load_image(&self.vault.abs(&rel))
            {
                let avail = self.right - self.left;
                let (pw, ph) = (img.w as f32 * 0.75, img.h as f32 * 0.75);
                let mut w = match (e.width, e.height) {
                    (Some(w), _) => w * 0.75,
                    (None, Some(h)) => h * 0.75 * pw / ph,
                    (None, None) => pw,
                }
                .min(avail);
                // Never taller than a page.
                let max_h = PAGE_H - MARGIN_TOP - MARGIN_BOTTOM - 20.0;
                if w * ph / pw > max_h {
                    w = max_h * pw / ph;
                }
                let h = w * ph / pw;
                let idx = self.images.len();
                self.images.push(img);
                let x = self.left;
                self.push(h, vec![Op::Image { idx, x, y: 0.0, w, h }]);
                return;
            }
            let style =
                Style { kind: Kind::Italic, size: BODY, color: rgb(t.unresolved), bg: None, underline: false, strike: false, sup: false, uri: None };
            self.text(vec![(style, format!("[image: {name}]"))], 0.0, LINE, false);
            return;
        }
        let (n, section) = match e.target.split_once('#') {
            Some((n, s)) => (n.trim(), Some(s.trim())),
            None => (e.target.trim(), None),
        };
        let rel = if n.is_empty() { Some(self.note.clone()) } else { self.vault.resolve(n) };
        match rel {
            Some(rel) if e.wiki && self.embed_depth < 2 && !(rel == self.note && section.is_none()) && rel.ends_with(".md") => {
                let doc = self.media.doc(self.vault, &rel, section);
                let (left, note) = (self.left, std::mem::replace(&mut self.note, rel.clone()));
                self.deco.push(Deco::Bar { x: left, w: 2.0, color: rgb(mix(t.accent, Color32::WHITE, 0.4)) });
                self.left += 14.0;
                self.embed_depth += 1;
                let title = match section {
                    Some(s) => format!("{} › {}", crate::vault::stem_of(&rel), s.trim_start_matches('^')),
                    None => crate::vault::stem_of(&rel).to_string(),
                };
                let style = Style {
                    kind: Kind::Regular,
                    size: BODY - 1.5,
                    color: rgb(t.faint),
                    bg: None,
                    underline: false,
                    strike: false,
                    sup: false,
                    uri: None,
                };
                self.text(vec![(style, title)], 0.0, LINE, false);
                self.blocks(&doc.blocks, depth + 1);
                self.embed_depth -= 1;
                self.left = left;
                self.note = note;
                self.deco.pop();
            }
            _ => {
                let link = name.contains("://").then(|| name.to_string());
                let style = Style {
                    kind: Kind::Regular,
                    size: BODY,
                    color: rgb(t.link),
                    bg: None,
                    underline: link.is_some(),
                    strike: false,
                    sup: false,
                    uri: link,
                };
                self.text(vec![(style, e.target.clone())], 0.0, LINE, false);
            }
        }
    }

    fn properties(&mut self, front: &str) {
        let props = crate::props::parse_body(front);
        if props.is_empty() {
            return;
        }
        let t = self.t.clone();
        for p in props {
            let value = match &p.value {
                crate::props::Value::Text(s) => s.clone(),
                crate::props::Value::List(items) => items.join(", "),
                crate::props::Value::Bool(b) => if *b { "yes" } else { "no" }.to_string(),
            };
            let k = Style { kind: Kind::Regular, size: 9.0, color: rgb(t.muted), bg: None, underline: false, strike: false, sup: false, uri: None };
            let v = Style { color: rgb(t.text), ..k.clone() };
            let start = self.items.len();
            let left = self.left;
            self.left += 110.0;
            self.text(vec![(v, value)], 0.0, 1.45, false);
            self.left = left;
            // The key sits in its own column on the value's first line.
            let (g, _) = self.fonts.shape(Kind::Regular, 9.0, &p.key);
            if let Some(it) = self.items.get_mut(start) {
                let font = g.first().map_or(0, |g| g.font);
                let base = it.ops.iter().find_map(|o| if let Op::Text { y, .. } = o { Some(*y) } else { None }).unwrap_or(it.h * 0.7);
                it.ops.push(Op::Text { x: left, y: base, font, size: 9.0, color: k.color, gids: g.iter().map(|g| g.gid).collect(), slant: false });
            }
        }
        self.gap(6.0);
        let (l, r) = (self.left, self.right);
        self.push(10.0, vec![Op::Stroke { x0: l, y0: 2.0, x1: r, y1: 2.0, width: 0.6, color: rgb(t.border) }]);
    }

    fn footnotes(&mut self, notes: &[crate::markdown::Footnote]) {
        if notes.is_empty() {
            return;
        }
        let t = self.t.clone();
        self.gap(14.0);
        let (l, r) = (self.left, self.right);
        self.push(10.0, vec![Op::Stroke { x0: l, y0: 2.0, x1: l + (r - l) * 0.3, y1: 2.0, width: 0.6, color: rgb(t.border) }]);
        let ink = self.ink;
        self.ink = rgb(t.muted);
        for f in notes {
            let first = self.items.len();
            let left = self.left;
            self.left += 18.0;
            self.blocks(&f.blocks, 1);
            self.left = left;
            let (g, _) = self.fonts.shape(Kind::Regular, BODY, &format!("{}.", f.number));
            if let Some(it) = self.items.get_mut(first) {
                let font = g.first().map_or(0, |g| g.font);
                let base = it.ops.iter().find_map(|o| if let Op::Text { y, .. } = o { Some(*y) } else { None }).unwrap_or(it.h * 0.7);
                it.ops.push(Op::Text {
                    x: left,
                    y: base,
                    font,
                    size: BODY,
                    color: rgb(t.muted),
                    gids: g.iter().map(|g| g.gid).collect(),
                    slant: false,
                });
            }
            self.gap(2.0);
        }
        self.ink = ink;
    }
}

fn shift(op: Op, dy: f32) -> Op {
    match op {
        Op::Text { x, y, font, size, color, gids, slant } => Op::Text { x, y: y + dy, font, size, color, gids, slant },
        Op::Fill { x, y, w, h, color } => Op::Fill { x, y: y + dy, w, h, color },
        Op::Stroke { x0, y0, x1, y1, width, color } => Op::Stroke { x0, y0: y0 + dy, x1, y1: y1 + dy, width, color },
        Op::Image { idx, x, y, w, h } => Op::Image { idx, x, y: y + dy, w, h },
        Op::Link { x, y, w, h, uri } => Op::Link { x, y: y + dy, w, h, uri },
    }
}

fn callout_color(kind: &str) -> (Color32, ()) {
    let v = match kind {
        "abstract" | "summary" | "tldr" => 0x06b6d4,
        "info" | "todo" => 0x3b82f6,
        "tip" | "hint" | "important" => 0x14b8a6,
        "success" | "check" | "done" => 0x22c55e,
        "question" | "help" | "faq" => 0xeab308,
        "warning" | "caution" | "attention" => 0xf97316,
        "failure" | "fail" | "missing" | "danger" | "error" | "bug" => 0xef4444,
        "example" => 0x8b5cf6,
        "quote" | "cite" => 0x9ca3af,
        _ => 0x3b82f6,
    };
    (Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8), ())
}

fn load_image(path: &std::path::Path) -> Option<Img> {
    let img = image::open(path).ok()?;
    // Big photos are scaled down: print needs no more than this.
    let img = if img.width().max(img.height()) > 2000 { img.resize(2000, 2000, image::imageops::FilterType::Triangle) } else { img };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let has_alpha = rgba.pixels().any(|p| p[3] < 255);
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    let mut alpha = has_alpha.then(|| Vec::with_capacity((w * h) as usize));
    for p in rgba.pixels() {
        rgb.extend_from_slice(&p.0[..3]);
        if let Some(a) = &mut alpha {
            a.push(p[3]);
        }
    }
    Some(Img { w, h, rgb, alpha })
}

// ---------- pagination ----------

struct Page {
    ops: Vec<Op>,
}

fn paginate(items: Vec<Item>) -> Vec<Page> {
    let bottom = PAGE_H - MARGIN_BOTTOM;
    let mut pages = vec![Page { ops: vec![] }];
    let mut y = MARGIN_TOP;
    let n = items.len();
    for i in 0..n {
        let it = &items[i];
        // A heading moves to the next page with its first following line.
        let mut need = it.h;
        if it.keep_with_next {
            let mut j = i + 1;
            while j < n && items[j].keep_with_next {
                need += items[j].h;
                j += 1;
            }
            if let Some(next) = items.get(j) {
                need += next.h.min(40.0);
            }
        }
        let top_of_page = (y - MARGIN_TOP).abs() < 0.01;
        if !top_of_page && y + need > bottom {
            pages.push(Page { ops: vec![] });
            y = MARGIN_TOP;
        }
        // Gaps at the top of a page are dropped (except inside a container, to keep its padding).
        if it.ops.is_empty() && it.deco.is_empty() && (y - MARGIN_TOP).abs() < 0.01 {
            continue;
        }
        let page = pages.last_mut().unwrap();
        for d in &it.deco {
            match d {
                Deco::Fill { x0, x1, color } => page.ops.insert(0, Op::Fill { x: *x0, y, w: x1 - x0, h: it.h + 0.3, color: *color }),
                Deco::Bar { x, w, color } => page.ops.push(Op::Fill { x: *x, y, w: *w, h: it.h + 0.3, color: *color }),
            }
        }
        for op in &it.ops {
            page.ops.push(shift(op.clone(), y));
        }
        y += it.h;
    }
    pages
}

// ---------- font subsetting ----------

/// Keeps only `keep` glyphs (and the parts composite glyphs are built from); the rest become
/// empty, so glyph ids don't change and the PDF can refer to them directly.
fn subset(data: &[u8], keep: &BTreeSet<u16>) -> Option<Vec<u8>> {
    let face = ttf_parser::RawFace::parse(data, 0).ok()?;
    let table = |tag: &[u8; 4]| face.table(ttf_parser::Tag::from_bytes(tag));
    let head = table(b"head")?;
    let loca = table(b"loca")?;
    let glyf = table(b"glyf")?;
    let maxp = table(b"maxp")?;
    let be16 = |b: &[u8], i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
    let be32 = |b: &[u8], i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let long = be16(head, 50) == 1;
    let n = be16(maxp, 4) as usize;
    let off = |g: usize| -> usize { if long { be32(loca, g * 4) as usize } else { be16(loca, g * 2) as usize * 2 } };
    let mut keep: BTreeSet<u16> = keep.clone();
    keep.insert(0);
    let mut stack: Vec<u16> = keep.iter().copied().collect();
    while let Some(g) = stack.pop() {
        if g as usize >= n {
            continue;
        }
        let (a, b) = (off(g as usize), off(g as usize + 1));
        if b <= a + 10 || b > glyf.len() || (be16(glyf, a) as i16) >= 0 {
            continue;
        }
        // Composite glyph: walk its components.
        let mut p = a + 10;
        loop {
            if p + 4 > b {
                break;
            }
            let flags = be16(glyf, p);
            let comp = be16(glyf, p + 2);
            if keep.insert(comp) {
                stack.push(comp);
            }
            p += 4 + if flags & 1 != 0 { 4 } else { 2 };
            p += if flags & 0x8 != 0 {
                2
            } else if flags & 0x40 != 0 {
                4
            } else if flags & 0x80 != 0 {
                8
            } else {
                0
            };
            if flags & 0x20 == 0 {
                break;
            }
        }
    }
    let mut new_glyf = Vec::new();
    let mut new_loca = Vec::with_capacity((n + 1) * 4);
    for g in 0..n {
        new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
        if keep.contains(&(g as u16)) {
            let (a, b) = (off(g), off(g + 1));
            if b > a && b <= glyf.len() {
                new_glyf.extend_from_slice(&glyf[a..b]);
                while new_glyf.len() % 4 != 0 {
                    new_glyf.push(0);
                }
            }
        }
    }
    new_loca.extend_from_slice(&(new_glyf.len() as u32).to_be_bytes());
    let mut new_head = head.to_vec();
    new_head[8..12].copy_from_slice(&[0; 4]);
    new_head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![(*b"head", new_head), (*b"loca", new_loca), (*b"glyf", new_glyf), (*b"maxp", maxp.to_vec())];
    for tag in [b"hhea", b"hmtx", b"cvt ", b"fpgm", b"prep", b"OS/2"] {
        if let Some(d) = table(tag) {
            tables.push((*tag, d.to_vec()));
        }
    }
    Some(sfnt(tables))
}

fn sfnt(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|(tag, _)| *tag);
    let n = tables.len() as u16;
    let pow = 1u16 << (15 - n.leading_zeros() as u16);
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&n.to_be_bytes());
    out.extend_from_slice(&(pow * 16).to_be_bytes());
    out.extend_from_slice(&(pow.trailing_zeros() as u16).to_be_bytes());
    out.extend_from_slice(&(n * 16 - pow * 16).to_be_bytes());
    let mut offset = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let mut sum = 0u32;
        for chunk in data.chunks(4) {
            let mut w = [0u8; 4];
            w[..chunk.len()].copy_from_slice(chunk);
            sum = sum.wrapping_add(u32::from_be_bytes(w));
        }
        out.extend_from_slice(tag);
        out.extend_from_slice(&sum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + 16 * tables.len() + body.len();
    }
    out.extend_from_slice(&body);
    out
}

// ---------- PDF writing ----------

struct Writer {
    out: Vec<u8>,
    offsets: Vec<usize>,
}

impl Writer {
    fn reserve(&mut self) -> usize {
        self.offsets.push(0);
        self.offsets.len()
    }

    fn obj(&mut self, id: usize, body: &[u8]) {
        self.offsets[id - 1] = self.out.len();
        self.out.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        self.out.extend_from_slice(body);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn stream(&mut self, id: usize, dict: &str, data: &[u8]) {
        let z = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
        let mut body = format!("<< {dict} /Filter /FlateDecode /Length {} >>\nstream\n", z.len()).into_bytes();
        body.extend_from_slice(&z);
        body.extend_from_slice(b"\nendstream");
        self.obj(id, &body);
    }
}

fn pdf_string(s: &str) -> String {
    // UTF-16BE with a byte order mark, as a hex string: safe for any text.
    let mut out = String::from("<FEFF");
    for u in s.encode_utf16() {
        let _ = write!(out, "{u:04X}");
    }
    out.push('>');
    out
}

fn uri_string(s: &str) -> String {
    let mut out = String::from("(");
    for b in s.bytes() {
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7e => out.push(b as char),
            _ => {
                let _ = write!(out, "\\{b:03o}");
            }
        }
    }
    out.push(')');
    out
}

fn n(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

fn to_unicode(used: &BTreeMap<u16, char>) -> String {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<_> = used.iter().collect();
    for chunk in entries.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (gid, ch) in chunk {
            let mut buf = [0u16; 2];
            let hex: String = ch.encode_utf16(&mut buf).iter().map(|u| format!("{u:04X}")).collect();
            let _ = writeln!(s, "<{gid:04X}> <{hex}>");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

fn write_pdf(title: &str, pages: &[Page], fonts: &Fonts, images: &[Img]) -> Vec<u8> {
    let mut w = Writer { out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: vec![] };
    let catalog = w.reserve();
    let pages_id = w.reserve();
    let info = w.reserve();
    // Fonts actually used.
    let mut font_refs: BTreeMap<usize, usize> = BTreeMap::new();
    for (i, f) in fonts.list.iter().enumerate() {
        if f.used.is_empty() {
            continue;
        }
        let type0 = w.reserve();
        let cid = w.reserve();
        let desc = w.reserve();
        let file = w.reserve();
        let tounicode = w.reserve();
        font_refs.insert(i, type0);
        let keep: BTreeSet<u16> = f.used.keys().copied().collect();
        let data = subset(&f.data, &keep).unwrap_or_else(|| f.data.clone());
        // A subset's name starts with six capital letters and a plus sign.
        let tag: String = (0..6).map(|k| (b'A' + ((i * 7 + k * 3) % 26) as u8) as char).collect();
        let name = format!("{tag}+{}", f.name);
        let widths: String = f
            .used
            .keys()
            .map(|g| {
                let adv = ttf_parser::Face::parse(&f.data, 0).ok().and_then(|face| face.glyph_hor_advance(ttf_parser::GlyphId(*g))).unwrap_or(0);
                format!("{g} [{}]", (adv as f32 * 1000.0 / f.upem).round())
            })
            .collect::<Vec<_>>()
            .join(" ");
        w.obj(
            type0,
            format!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {tounicode} 0 R >>"
            )
            .as_bytes(),
        );
        w.obj(
            cid,
            format!(
                "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc} 0 R /CIDToGIDMap /Identity /DW 500 /W [{widths}] >>"
            )
            .as_bytes(),
        );
        let s = 1000.0 / f.upem;
        let bb = f.bbox.map(|v| (v as f32 * s).round());
        w.obj(
            desc,
            format!(
                "<< /Type /FontDescriptor /FontName /{name} /Flags {} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /FontFile2 {file} 0 R >>",
                if f.italic { 32 | 64 } else { 32 },
                bb[0],
                bb[1],
                bb[2],
                bb[3],
                if f.italic { -12 } else { 0 },
                (f.ascent * 1000.0).round(),
                (f.descent * 1000.0).round(),
                (f.ascent * 700.0).round(),
            )
            .as_bytes(),
        );
        w.stream(file, &format!("/Length1 {}", data.len()), &data);
        w.stream(tounicode, "", to_unicode(&f.used).as_bytes());
    }
    let mut image_refs = Vec::new();
    for img in images {
        let id = w.reserve();
        let smask = img.alpha.as_ref().map(|a| {
            let sid = w.reserve();
            w.stream(
                sid,
                &format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8", img.w, img.h),
                a,
            );
            sid
        });
        let mask = smask.map_or(String::new(), |s| format!(" /SMask {s} 0 R"));
        w.stream(
            id,
            &format!("/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8{mask}", img.w, img.h),
            &img.rgb,
        );
        image_refs.push(id);
    }
    let font_dict: String = font_refs.iter().map(|(i, r)| format!("/F{i} {r} 0 R ")).collect();
    let image_dict: String = image_refs.iter().enumerate().map(|(i, r)| format!("/Im{i} {r} 0 R ")).collect();
    let total = pages.len();
    let mut kids = Vec::new();
    let footer_font = fonts.by_kind.get(&Kind::Regular).copied().filter(|f| font_refs.contains_key(f));
    for (pi, page) in pages.iter().enumerate() {
        let page_id = w.reserve();
        let content = w.reserve();
        kids.push(page_id);
        let mut c = String::new();
        let mut annots = Vec::new();
        for op in &page.ops {
            match op {
                Op::Fill { x, y, w: ww, h, color } => {
                    let _ =
                        writeln!(c, "{} {} {} rg {} {} {} {} re f", n(color[0]), n(color[1]), n(color[2]), n(*x), n(PAGE_H - y - h), n(*ww), n(*h));
                }
                Op::Stroke { x0, y0, x1, y1, width, color } => {
                    let _ = writeln!(
                        c,
                        "{} {} {} RG {} w {} {} m {} {} l S",
                        n(color[0]),
                        n(color[1]),
                        n(color[2]),
                        n(*width),
                        n(*x0),
                        n(PAGE_H - y0),
                        n(*x1),
                        n(PAGE_H - y1)
                    );
                }
                Op::Text { x, y, font, size, color, gids, slant } => {
                    let hex: String = gids.iter().map(|g| format!("{g:04X}")).collect();
                    let skew = if *slant { "0.21" } else { "0" };
                    let _ = writeln!(
                        c,
                        "BT /F{font} {} Tf {} {} {} rg 1 0 {skew} 1 {} {} Tm <{hex}> Tj ET",
                        n(*size),
                        n(color[0]),
                        n(color[1]),
                        n(color[2]),
                        n(*x),
                        n(PAGE_H - y)
                    );
                }
                Op::Image { idx, x, y, w: iw, h } => {
                    let _ = writeln!(c, "q {} 0 0 {} {} {} cm /Im{idx} Do Q", n(*iw), n(*h), n(*x), n(PAGE_H - y - h));
                }
                Op::Link { x, y, w: lw, h, uri } => {
                    annots.push(format!(
                        "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] /A << /Type /Action /S /URI /URI {} >> >>",
                        n(*x),
                        n(PAGE_H - y - h),
                        n(x + lw),
                        n(PAGE_H - y),
                        uri_string(uri)
                    ));
                }
            }
        }
        // Page number, centered at the bottom.
        if let Some(f) = footer_font
            && total > 1
        {
            let label = format!("{} / {total}", pi + 1);
            let face = ttf_parser::Face::parse(&fonts.list[f].data, 0).ok();
            if let Some(face) = face {
                let size = 8.5;
                let gids: Vec<u16> = label.chars().map(|ch| face.glyph_index(ch).map_or(0, |g| g.0)).collect();
                let width: f32 =
                    gids.iter().map(|g| face.glyph_hor_advance(ttf_parser::GlyphId(*g)).unwrap_or(0) as f32 / fonts.list[f].upem * size).sum();
                let hex: String = gids.iter().map(|g| format!("{g:04X}")).collect();
                let _ = writeln!(
                    c,
                    "BT /F{f} {} Tf 0.55 0.55 0.6 rg 1 0 0 1 {} {} Tm <{hex}> Tj ET",
                    n(size),
                    n((PAGE_W - width) / 2.0),
                    n(MARGIN_BOTTOM / 2.0)
                );
            }
        }
        w.stream(content, "", c.as_bytes());
        let annots = if annots.is_empty() { String::new() } else { format!(" /Annots [{}]", annots.join(" ")) };
        w.obj(
            page_id,
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources << /Font << {font_dict}>> /XObject << {image_dict}>> >> /Contents {content} 0 R{annots} >>",
                n(PAGE_W),
                n(PAGE_H)
            )
            .as_bytes(),
        );
    }
    let kids_s: String = kids.iter().map(|k| format!("{k} 0 R ")).collect();
    w.obj(pages_id, format!("<< /Type /Pages /Kids [{kids_s}] /Count {} >>", kids.len()).as_bytes());
    w.obj(catalog, format!("<< /Type /Catalog /Pages {pages_id} 0 R >>").as_bytes());
    w.obj(info, format!("<< /Title {} /Producer (Musubi) >>", pdf_string(title)).as_bytes());
    let xref = w.out.len();
    let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", w.offsets.len() + 1);
    for o in &w.offsets {
        let _ = writeln!(tail, "{o:010} 00000 n ");
    }
    let _ = write!(tail, "trailer\n<< /Size {} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n", w.offsets.len() + 1);
    w.out.extend_from_slice(tail.as_bytes());
    w.out
}

/// The note as PDF bytes: its title, properties, body and footnotes, in the theme's light
/// colors with `accent`.
pub fn export(doc: &Doc, title: &str, note: &str, vault: &Vault, media: &mut Media, accent: Color32) -> Result<Vec<u8>, String> {
    let mut fonts = Fonts::load()?;
    let t = Theme::new(false, accent, BODY, None);
    let ink = rgb(t.text);
    let mut l = Layout {
        fonts: &mut fonts,
        t: t.clone(),
        vault,
        media,
        note: note.to_string(),
        items: Vec::new(),
        images: Vec::new(),
        deco: Vec::new(),
        left: MARGIN_X,
        right: PAGE_W - MARGIN_X,
        ink,
        embed_depth: 0,
    };
    let title_style = Style { kind: Kind::Bold, size: 24.0, color: rgb(t.strong), bg: None, underline: false, strike: false, sup: false, uri: None };
    l.text(vec![(title_style, title.to_string())], 0.0, 1.3, false);
    l.gap(10.0);
    if let Some(front) = &doc.front {
        l.properties(front);
    }
    l.blocks(&doc.blocks, 0);
    l.footnotes(&doc.footnotes);
    let (items, images) = (std::mem::take(&mut l.items), std::mem::take(&mut l.images));
    drop(l);
    // The page numbers' glyphs must survive subsetting too.
    fonts.shape(Kind::Regular, 8.5, "0123456789 /");
    let pages = paginate(items);
    Ok(write_pdf(title, &pages, &fonts, &images))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_a_valid_looking_pdf() {
        let dir = std::env::temp_dir().join(format!("rn-pdf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 30, 128])).save(dir.join("red.png")).unwrap();
        std::fs::write(dir.join("Other.md"), "# Part\nEmbedded text.\n").unwrap();
        let mut long = String::new();
        for i in 0..80 {
            long.push_str(&format!("Paragraph {i} with **bold**, *italic*, `code`, ==mark== and a [link](https://example.com/a(b)) → ✓.\n\n"));
        }
        let src = format!(
            "---\ntags: [a, b]\n---\n# Heading\n\n- [x] done\n- [ ] todo\n  1. nested\n\n> [!tip] Title\n> body\n\n| a | b |\n|---|---|\n| 1 | a very long cell that has to wrap because the column is narrow |\n\n```rust\nfn main() {{}}\n```\n\n$$x^2$$\n\n![[red.png|30]] ![[Other#Part]]\n\nNote[^1].\n\n[^1]: Foot.\n\n{long}"
        );
        let vault = Vault::open(dir.clone()).unwrap();
        let doc = crate::markdown::parse(&src);
        let mut media = Media::default();
        let pdf = match export(&doc, "Test note", "Main.md", &vault, &mut media, Color32::from_rgb(139, 92, 246)) {
            Ok(p) => p,
            Err(e) if e.contains("no TrueType font") => return,
            Err(e) => panic!("{e}"),
        };
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.starts_with("%PDF-1.7"));
        assert!(text.trim_end().ends_with("%%EOF"));
        assert!(text.matches("/Type /Page ").count() >= 2, "long note spans pages");
        assert!(text.contains("/URI (https://example.com/a\\(b\\))"));
        assert!(text.contains("/SMask"));
        // Every xref offset points at the start of its object.
        let xref = pdf.windows(6).rposition(|w| w == b"\nxref\n").unwrap() + 1;
        let table = String::from_utf8_lossy(&pdf[xref..]).into_owned();
        let mut checked = 0;
        for (i, line) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let off: usize = line[..10].parse().unwrap();
            assert!(pdf[off..].starts_with(format!("{} 0 obj", i + 1).as_bytes()), "object {}", i + 1);
            checked += 1;
        }
        assert!(checked > 10);
        // Subsetting keeps fonts small.
        assert!(pdf.len() < 400_000, "{} bytes", pdf.len());
        if let Some(out) = std::env::var_os("RN_PDF_OUT") {
            std::fs::write(out, &pdf).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
