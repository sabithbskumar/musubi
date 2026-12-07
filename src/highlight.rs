//! Markdown syntax highlighting for the source editor (headings sized up, markup dimmed).

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontFamily, FontId, Galley, Stroke, Ui};

use crate::theme::Theme;

struct Hl<'a> {
    job: LayoutJob,
    t: &'a Theme,
}

impl Hl<'_> {
    fn push(&mut self, s: &str, f: &TextFormat) {
        if !s.is_empty() {
            self.job.append(s, 0.0, f.clone());
        }
    }
}

fn fmt(font: FontId, color: Color32) -> TextFormat {
    TextFormat { font_id: font, color, ..Default::default() }
}

/// Where a line sits: inside the frontmatter or a code fence, which changes how it's colored.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct LineState {
    first: bool,
    fence: crate::markdown::Fence,
    in_front: bool,
}

impl LineState {
    fn start() -> Self {
        LineState { first: true, ..Default::default() }
    }
}

/// The formats every line uses, made once per pass.
struct Formats {
    body: FontId,
    base: TextFormat,
    faint: TextFormat,
    mono: TextFormat,
    mono_faint: TextFormat,
}

impl Formats {
    fn new(t: &Theme) -> Self {
        let body = t.body();
        Formats {
            base: fmt(body.clone(), t.text),
            faint: fmt(body.clone(), t.faint),
            mono: fmt(t.mono(), t.code),
            mono_faint: fmt(t.mono(), t.faint),
            body,
        }
    }
}

#[cfg(test)]
pub fn highlight(text: &str, t: &Theme) -> LayoutJob {
    let mut h = Hl { job: LayoutJob::default(), t };
    let f = Formats::new(t);
    let mut state = LineState::start();
    for line in text.split_inclusive('\n') {
        let (content, nl) = match line.strip_suffix('\n') {
            Some(c) => (c, "\n"),
            None => (line, ""),
        };
        highlight_line(&mut h, &f, content, nl, &mut state);
    }
    h.job
}

/// Highlights one line (`content`, then `nl`), moving `state` on to the next line.
fn highlight_line(h: &mut Hl, f: &Formats, content: &str, nl: &str, state: &mut LineState) {
    let t = h.t;
    let line = |h: &mut Hl, fmt: &TextFormat| {
        h.push(content, fmt);
        h.push(nl, fmt);
    };
    let first = std::mem::replace(&mut state.first, false);
    let trimmed = content.trim_start();
    let indent = &content[..content.len() - trimmed.len()];

    if first && content == "---" {
        state.in_front = true;
        return line(h, &f.mono_faint);
    }
    if state.in_front {
        if content == "---" {
            state.in_front = false;
        }
        return line(h, &f.mono_faint);
    }
    if state.fence.line(trimmed) {
        return line(h, &f.mono_faint);
    }
    if state.fence.inside() {
        return line(h, &f.mono);
    }

    // Headings
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let size = t.heading_size(hashes as u8);
        let hf = fmt(FontId::new(size, Theme::bold_family()), t.heading[hashes - 1]);
        let hfaint = fmt(FontId::new(size, Theme::bold_family()), t.faint);
        h.push(indent, &hfaint);
        h.push(&trimmed[..hashes + 1], &hfaint);
        inline(h, &trimmed[hashes + 1..], &hf);
        h.push(nl, &hf);
        return;
    }

    h.push(indent, &f.base);
    let mut rest = trimmed;
    let mut line_fmt = f.base.clone();

    // Block quote
    if let Some(r) = rest.strip_prefix('>') {
        h.push(">", &fmt(f.body.clone(), t.accent));
        rest = r;
        line_fmt.color = t.muted;
        line_fmt.italics = true;
    }
    // List markers
    let marker_len = list_marker_len(rest);
    if marker_len > 0 {
        h.push(&rest[..marker_len], &fmt(f.body.clone(), t.accent));
        rest = &rest[marker_len..];
        for (mark, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if let Some(r) = rest.strip_prefix(mark) {
                h.push(mark, &fmt(t.mono(), t.accent));
                rest = r;
                if done {
                    line_fmt.color = t.faint;
                    line_fmt.strikethrough = Stroke::new(1.0_f32, t.faint);
                }
                break;
            }
        }
    } else if rest == "---" || rest == "***" || rest == "___" {
        h.push(rest, &f.faint);
        h.push(nl, &f.faint);
        return;
    }
    inline(h, rest, &line_fmt);
    h.push(nl, &f.base);
}

/// Lays out the editor's text one line at a time and keeps each line's layout, so a keystroke
/// highlights and lays out only the line it changed. egui would otherwise hash the whole note's
/// formatting on every frame and lay it out again on every edit: about 25 ms a keystroke in a
/// 250 KB note.
#[derive(Default)]
pub struct EditorLayout {
    /// Theme and wrap width the kept lines were laid out for.
    key: u64,
    lines: HashMap<(u64, LineState), Line>,
    last: Option<(u64, Arc<Galley>)>,
}

impl EditorLayout {
    /// Forget everything, e.g. after the theme changed.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn layout(&mut self, ui: &Ui, text: &str, t: &Theme, wrap_width: f32) -> Arc<Galley> {
        let mut h = DefaultHasher::new();
        (t.dark, t.accent.to_array(), t.text.to_array(), t.font_size.to_bits(), wrap_width.to_bits()).hash(&mut h);
        let key = h.finish();
        if key != self.key {
            self.lines.clear();
            self.last = None;
            self.key = key;
        }
        let mut th = DefaultHasher::new();
        text.hash(&mut th);
        let text_hash = th.finish();
        if let Some((k, g)) = &self.last
            && *k == text_hash
        {
            return g.clone();
        }
        let f = Formats::new(t);
        let wrap = egui::text::TextWrapping { max_width: wrap_width, ..Default::default() };
        let galley = if text.is_empty() {
            let job = LayoutJob { wrap, ..Default::default() };
            ui.fonts_mut(|fo| fo.layout_job(job))
        } else {
            // Split into paragraphs the way egui does: without their newline, except that a
            // trailing newline stays on the last one (so the empty last line gets a row).
            let mut state = LineState::start();
            let mut kept = HashMap::with_capacity(self.lines.len());
            let mut galleys = Vec::new();
            let mut start = 0;
            while start < text.len() {
                let mut end = text[start..].find('\n').map_or(text.len(), |i| start + i);
                if end == text.len() - 1 {
                    end += 1;
                }
                let para = &text[start..end];
                let mut lh = DefaultHasher::new();
                para.hash(&mut lh);
                let k = (lh.finish(), state);
                let (content, nl) = match para.strip_suffix('\n') {
                    Some(c) => (c, "\n"),
                    None => (para, ""),
                };
                let mut hl = Hl { job: LayoutJob::default(), t };
                let g = match self.lines.remove(&k).or_else(|| kept.get(&k).cloned()) {
                    Some(g) => {
                        // Still move the state along; that only needs the line's kind.
                        highlight_state(content, &mut state);
                        g
                    }
                    None => {
                        highlight_line(&mut hl, &f, content, nl, &mut state);
                        let mut job = hl.job;
                        if job.sections.is_empty() {
                            job.append("", 0.0, f.base.clone());
                        }
                        job.wrap = wrap;
                        Line::new(ui.fonts_mut(|fo| {
                            crate::theme::align_baselines(fo, &mut job);
                            fo.layout_job(job)
                        }))
                    }
                };
                kept.insert(k, g.clone());
                galleys.push(g);
                start = end + 1;
            }
            self.lines = kept;
            let mut job = LayoutJob::single_section(text.to_owned(), f.base.clone());
            job.wrap = wrap;
            Arc::new(join(Arc::new(job), &galleys, ui.ctx().pixels_per_point()))
        };
        self.last = Some((text_hash, galley.clone()));
        galley
    }
}

/// One laid-out line, and a copy of its last row marked as ending in a newline (as it does
/// inside the note), made once so joining the lines doesn't copy rows.
#[derive(Clone)]
struct Line {
    galley: Arc<Galley>,
}

impl Line {
    fn new(galley: Arc<Galley>) -> Self {
        Line { galley }
    }
}

/// Stacks the lines into one galley, as `Galley::concat` does, but reusing each line's rows
/// instead of copying the last row of every line (the slow part of a keystroke in a long note).
fn join(job: Arc<LayoutJob>, lines: &[Line], pixels_per_point: f32) -> Galley {
    use egui::emath::GuiRounding as _;
    use egui::epaint::text::PlacedRow;
    // Galley has a private field, so start from a copy of the first line's (cheap) and replace
    // the rest. That field is the unwrapped size, which only labels use.
    let mut out = (*lines[0].galley).clone();
    out.job = job;
    out.rows = Vec::with_capacity(lines.iter().map(|l| l.galley.rows.len()).sum());
    out.elided = false;
    out.rect = egui::Rect::ZERO;
    out.mesh_bounds = egui::Rect::NOTHING;
    out.num_vertices = 0;
    out.num_indices = 0;
    out.pixels_per_point = pixels_per_point;
    for (i, line) in lines.iter().enumerate() {
        let g = &line.galley;
        let y = out.rect.height();
        let last_line = i + 1 == lines.len();
        for (r, placed) in g.rows.iter().enumerate() {
            let pos = (placed.pos + y * egui::Vec2::Y).round_to_pixels(pixels_per_point);
            out.mesh_bounds |= placed.visuals.mesh_bounds.translate(pos.to_vec2());
            out.rect |= egui::Rect::from_min_size(pos, placed.size);
            // Every line but the last ends in a newline, which its own galley doesn't know about.
            let ends_with_newline = placed.ends_with_newline || !last_line && r + 1 == g.rows.len();
            out.rows.push(PlacedRow { pos, row: placed.row.clone(), ends_with_newline });
        }
        out.num_vertices += g.num_vertices;
        out.num_indices += g.num_indices;
    }
    // As `Galley::round_output_to_gui` does (the rows' sizes are already rounded).
    let wide = out.rect.width() > out.job.wrap.max_width + 1.0;
    out.rect = out.rect.round_ui();
    if !wide {
        out.rect.max.x = out.rect.max.x.min(out.rect.min.x + out.job.wrap.max_width).floor_ui();
    }
    out
}

/// Moves `state` past one line without highlighting it. Must agree with `highlight_line`.
fn highlight_state(content: &str, state: &mut LineState) {
    let first = std::mem::replace(&mut state.first, false);
    if first && content == "---" {
        state.in_front = true;
    } else if state.in_front {
        if content == "---" {
            state.in_front = false;
        }
    } else {
        let trimmed = content.trim_start();
        state.fence.line(trimmed);
    }
}

fn list_marker_len(s: &str) -> usize {
    let b = s.as_bytes();
    if b.len() >= 2 && matches!(b[0], b'-' | b'*' | b'+') && b[1] == b' ' {
        return 2;
    }
    let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits < 10 && b.len() > digits + 1 && matches!(b[digits], b'.' | b')') && b[digits + 1] == b' ' {
        return digits + 2;
    }
    0
}

/// Finds closing markers in one span of text, remembering each search: a line with many
/// openers and no closer would otherwise scan to its end once per opener.
struct Closes<'a> {
    s: &'a str,
    /// Per marker: where the last search started, and the first match at or after it.
    memo: Vec<(&'a str, usize, Option<usize>)>,
}

impl<'a> Closes<'a> {
    fn new(s: &'a str) -> Self {
        Closes { s, memo: Vec::new() }
    }

    /// Find `close` starting at `from`, returning its byte index (never `from` itself: the span
    /// between the markers can't be empty).
    fn find(&mut self, from: usize, close: &'a str) -> Option<usize> {
        let found = match self.memo.iter_mut().find(|(m, ..)| *m == close) {
            // Searches only move forward: nothing lies between the last start and its match.
            Some((_, start, hit)) if *start <= from && hit.is_none_or(|p| from <= p) => *hit,
            Some((_, start, hit)) => {
                *start = from;
                *hit = Self::scan(self.s, from, close);
                *hit
            }
            None => {
                let hit = Self::scan(self.s, from, close);
                self.memo.push((close, from, hit));
                hit
            }
        };
        found.filter(|&p| p > from)
    }

    fn scan(s: &str, from: usize, close: &str) -> Option<usize> {
        s.get(from..)?.find(close).map(|p| p + from)
    }
}

fn inline(h: &mut Hl, s: &str, base: &TextFormat) {
    let t = h.t;
    let faint = TextFormat { color: t.faint, ..base.clone() };
    let bytes = s.as_bytes();
    let mut closes = Closes::new(s);
    // The last `]]` found for a `[[`, and where its innermost `[[` starts: `[[ a [[B]]` links
    // only `B`, as the preview reads it. Kept so each `]]` is searched back from once.
    let mut innermost: Option<(usize, usize)> = None;
    let mut plain_start = 0;
    let mut i = 0;

    macro_rules! flush {
        () => {
            h.push(&s[plain_start..i], base);
        };
    }

    while i < bytes.len() {
        let c = bytes[i];
        let rest = &s[i..];
        // `code`
        if c == b'`'
            && let Some(end) = closes.find(i + 1, "`")
        {
            flush!();
            let mut code = base.clone();
            code.font_id = FontId::monospace(base.font_id.size * 0.9);
            code.color = t.code;
            code.background = t.code_bg;
            h.push(&s[i..=end], &code);
            i = end + 1;
            plain_start = i;
            continue;
        }
        // [[wikilink]]
        if rest.starts_with("[[")
            && let Some(end) = closes.find(i + 2, "]]")
            && i == {
                if innermost.is_none_or(|(e, _)| e != end) {
                    innermost = Some((end, s[i + 2..end].rfind("[[").map_or(i, |k| i + 2 + k)));
                }
                innermost.map_or(i, |(_, open)| open)
            }
        {
            flush!();
            h.push("[[", &faint);
            let inner = &s[i + 2..end];
            let link = TextFormat { color: t.link, ..base.clone() };
            if let Some(p) = inner.find('|') {
                h.push(&inner[..p], &TextFormat { color: t.unresolved, ..base.clone() });
                h.push("|", &faint);
                h.push(&inner[p + 1..], &link);
            } else {
                h.push(inner, &link);
            }
            h.push("]]", &faint);
            i = end + 2;
            plain_start = i;
            continue;
        }
        // [text](url)
        if c == b'['
            && let Some(close) = closes.find(i + 1, "]")
            && s[close + 1..].starts_with('(')
            && let Some(paren) = closes.find(close + 2, ")")
        {
            flush!();
            h.push("[", &faint);
            h.push(&s[i + 1..close], &TextFormat { color: t.link, ..base.clone() });
            h.push(&s[close..=paren], &faint);
            i = paren + 1;
            plain_start = i;
            continue;
        }
        // **bold** / __bold__
        if rest.starts_with("**") || rest.starts_with("__") {
            let m = &rest[..2];
            if let Some(end) = closes.find(i + 2, m) {
                flush!();
                let mut b = base.clone();
                if b.font_id.family == FontFamily::Proportional {
                    b.font_id.family = Theme::bold_family();
                }
                if b.color == t.text {
                    b.color = t.strong;
                }
                h.push(m, &faint);
                inline(h, &s[i + 2..end], &b);
                h.push(m, &faint);
                i = end + 2;
                plain_start = i;
                continue;
            }
        }
        // ~~strike~~ and ==highlight==
        if rest.starts_with("~~") || rest.starts_with("==") {
            let m = &rest[..2];
            if let Some(end) = closes.find(i + 2, m) {
                flush!();
                let mut f = base.clone();
                if m == "~~" {
                    f.strikethrough = Stroke::new(1.0_f32, base.color);
                } else {
                    f.background = t.highlight_bg;
                }
                h.push(m, &faint);
                inline(h, &s[i + 2..end], &f);
                h.push(m, &faint);
                i = end + 2;
                plain_start = i;
                continue;
            }
        }
        // *italic* / _italic_ (needs a non-space right after the opener)
        if (c == b'*' || (c == b'_' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())))
            && bytes.get(i + 1).is_some_and(|n| !n.is_ascii_whitespace() && *n != c)
        {
            let m = &rest[..1];
            if let Some(end) = closes.find(i + 1, m)
                && !bytes[end - 1].is_ascii_whitespace()
            {
                flush!();
                let f = TextFormat { italics: true, ..base.clone() };
                h.push(m, &faint);
                inline(h, &s[i + 1..end], &f);
                h.push(m, &faint);
                i = end + 1;
                plain_start = i;
                continue;
            }
        }
        // #tag
        if c == b'#' && (i == 0 || bytes[i - 1].is_ascii_whitespace()) {
            let len: usize = s[i + 1..].chars().take_while(|ch| crate::vault::is_tag_char(*ch)).map(|ch| ch.len_utf8()).sum();
            if len > 0 && s[i + 1..i + 1 + len].chars().any(|ch| !ch.is_ascii_digit()) {
                flush!();
                let c = t.hashed_color(&s[i + 1..i + 1 + len]);
                let f = TextFormat { color: c, background: crate::theme::with_alpha(c, 0.13), ..base.clone() };
                h.push(&s[i..i + 1 + len], &f);
                i += 1 + len;
                plain_start = i;
                continue;
            }
        }
        // advance one UTF-8 char
        i += s[i..].chars().next().map(|ch| ch.len_utf8()).unwrap_or(1);
    }
    h.push(&s[plain_start..], base);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long line of openers that never close is laid out in linear time, and keeps its text.
    #[test]
    fn unclosed_markers_highlight_quickly() {
        let t = Theme::new(true, crate::theme::Accent::default().color(), 15.0, None);
        for src in ["[[".repeat(100_000), "[a](".repeat(50_000), format!("[[x]] {} **b**", "[[".repeat(100_000))] {
            let start = std::time::Instant::now();
            let job = highlight(&src, &t);
            assert_eq!(job.text, src);
            assert!(start.elapsed() < std::time::Duration::from_secs(1), "took {:?}", start.elapsed());
        }
    }

    /// `[[ a [[B]]` links only `B`, as the preview and the vault's index read it.
    #[test]
    fn only_the_innermost_wikilink_is_a_link() {
        let t = Theme::new(true, crate::theme::Accent::default().color(), 15.0, None);
        let src = "[[ foo [[Bar]] z";
        let job = highlight(src, &t);
        assert_eq!(job.text, src);
        let linked: Vec<&str> =
            job.sections.iter().filter(|s| s.format.color == t.link).map(|s| &src[s.byte_range.start.0..s.byte_range.end.0]).collect();
        assert_eq!(linked, ["Bar"]);
    }

    #[test]
    fn preserves_text() {
        let src = "---\na: b\n---\n# Title\n> quote **b** *i*\n- [ ] task [[x|y]] #t `c`\n```rs\nfn x(){}\n```\nend [l](u) ~~s~~ ==h== _u_ ünï";
        let job = highlight(src, &Theme::new(true, crate::theme::Accent::default().color(), 15.0, None));
        assert_eq!(job.text, src);
    }

    /// The line-by-line layout gives the same rows as laying out the whole text at once, also
    /// after edits that change how later lines are colored (opening a code fence).
    #[test]
    fn editor_layout_matches_whole_layout() {
        let t = Theme::new(true, crate::theme::Accent::default().color(), 15.0, None);
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut cache = EditorLayout::default();
        let texts = [
            "---\ntags: [a]\n---\n# Title\n\nSome text that is long enough to wrap around at the given width, twice over perhaps.\n- [ ] task\n",
            "---\ntags: [a]\n---\n# Title\n```\nSome text that is long enough to wrap around at the given width, twice over perhaps.\n- [ ] task\n",
            "---\ntags: [a]\n---\n# Title\n```\nSome text\n```\n- [ ] task",
            "",
            "\n\n",
            "x",
        ];
        for text in texts {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let mine = cache.layout(ui, text, &t, 200.0);
                    let mut job = highlight(text, &t);
                    job.wrap.max_width = 200.0;
                    let whole = ui.fonts_mut(|f| f.layout_job(job));
                    let rows = |g: &Galley| g.rows.iter().map(|r| (r.char_count_excluding_newline(), r.ends_with_newline)).collect::<Vec<_>>();
                    assert_eq!(rows(&mine), rows(&whole), "{text:?}");
                    assert_eq!(mine.text(), text);
                    assert_eq!(mine.rect, whole.rect, "{text:?}");
                    assert_eq!(mine.mesh_bounds, whole.mesh_bounds, "{text:?}");
                    assert_eq!((mine.num_vertices, mine.num_indices), (whole.num_vertices, whole.num_indices), "{text:?}");
                    let pos = |g: &Galley| g.rows.iter().map(|r| r.pos).collect::<Vec<_>>();
                    assert_eq!(pos(&mine), pos(&whole), "{text:?}");
                    // Colors follow the fence state: the fenced line is code-colored.
                    let color_of = |g: &Galley, needle: &str| {
                        let row = g.rows.iter().find(|r| r.text().starts_with(needle))?;
                        Some(row.visuals.mesh.vertices.first()?.color)
                    };
                    assert_eq!(color_of(&mine, "Some"), color_of(&whole, "Some"), "{text:?}");
                });
            })
            .drop_without_applying_deltas();
        }
    }
}
