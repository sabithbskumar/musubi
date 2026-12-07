//! Parses markdown once into a compact block tree that the preview renders every frame.

use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    Wiki(String),
    Url(String),
    Tag(String),
    /// A footnote reference: jumps to the footnote, by label.
    Footnote(String),
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub highlight: bool,
    /// An icon glyph inside text: drawn in the span's color, never underlined or slanted.
    pub icon: bool,
    /// `$...$`: the span's text is LaTeX.
    pub math: bool,
    /// Raised and smaller, for footnote numbers.
    pub sup: bool,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub text: String,
    pub style: Style,
    pub link: Option<LinkTarget>,
}

pub type Inlines = Vec<Span>;

#[derive(Debug)]
pub enum Block {
    Heading {
        level: u8,
        text: Inlines,
        line: usize,
    },
    Paragraph(Inlines),
    Code {
        lang: String,
        text: String,
    },
    Quote(Vec<Block>),
    List {
        start: Option<u64>,
        items: Vec<Item>,
    },
    Table {
        header: Vec<Inlines>,
        rows: Vec<Vec<Inlines>>,
    },
    Rule,
    /// `> [!kind]+ Title`: a callout. `fold` is None when it can't be folded, else
    /// whether it starts open. `offset` is where it starts in the source, a stable id for its state.
    Callout {
        kind: String,
        title: Inlines,
        fold: Option<bool>,
        blocks: Vec<Block>,
        offset: usize,
    },
    /// `![[file]]` or `![alt](path)`: an image, another note, or some other file shown in place.
    Embed(Embed),
    /// `$$...$$`: display math, as LaTeX.
    Math(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Embed {
    /// A wikilink's target as written, `#heading` included, without a size; a markdown image's
    /// path, percent-decoded and without a `#fragment` (a web image's address as written).
    pub target: String,
    /// Written as `![[...]]`, so resolved by name like a wikilink.
    pub wiki: bool,
    pub alt: String,
    pub width: Option<f32>,
    pub height: Option<f32>,
}

impl Embed {
    /// The file or note named, without a wikilink's `#heading` (a markdown image's path has
    /// none, and a `#` in it is part of a name).
    pub fn name(&self) -> &str {
        if self.wiki { self.target.split('#').next().unwrap_or(&self.target).trim() } else { self.target.trim() }
    }
}

#[derive(Debug, Default)]
pub struct Item {
    /// (checked, byte range of the "[ ]" marker in the source)
    pub task: Option<(bool, Range<usize>)>,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Default)]
pub struct Doc {
    pub blocks: Vec<Block>,
    /// Footnote texts, in number order.
    pub footnotes: Vec<Footnote>,
    /// The YAML frontmatter between the leading `---` lines, if any.
    pub front: Option<String>,
}

#[derive(Debug)]
pub struct Footnote {
    pub label: String,
    pub number: usize,
    pub blocks: Vec<Block>,
}

pub struct Heading {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

struct CalloutHead {
    kind: String,
    title: Inlines,
    fold: Option<bool>,
    offset: usize,
}

enum Container {
    Root(Vec<Block>),
    Quote(Vec<Block>, Option<CalloutHead>),
    List { start: Option<u64>, items: Vec<Item> },
    Item(Item),
    Footnote(String, Vec<Block>),
}

impl Container {
    fn blocks(&mut self) -> &mut Vec<Block> {
        match self {
            Container::Root(b) | Container::Quote(b, _) | Container::Footnote(_, b) => b,
            Container::Item(i) => &mut i.blocks,
            Container::List { .. } => unreachable!("blocks pushed directly into a list"),
        }
    }
}

struct Builder<'a> {
    src: &'a str,
    stack: Vec<Container>,
    inl: Inlines,
    style: Style,
    bold: u32,
    italic: u32,
    strike: u32,
    link: Vec<LinkTarget>,
    code: Option<(String, String)>,
    table_row: Vec<Inlines>,
    table_header: Vec<Inlines>,
    table_rows: Vec<Vec<Inlines>>,
    in_meta: bool,
    in_image: bool,
    /// An image becomes its own block unless it sits where only inline text can go.
    in_table: bool,
    in_heading: bool,
    /// The alt text of the image being read, when it will become an embed block.
    embed: Option<(Embed, String)>,
    /// Skipping the `[!kind] title` line of a callout, whose title was taken from the source.
    callout_header: bool,
    /// Footnote labels in the order they are first referenced; a footnote's number is its place here.
    fn_order: Vec<String>,
    footnotes: Vec<(String, Vec<Block>)>,
    front: Option<String>,
    /// Where `line_of` last counted to (byte offset, line), so counting resumes from there.
    line_mark: (usize, usize),
    /// Quotes, lists and items open past `MAX_NESTING`, which aren't nested (see there).
    flattened: usize,
}

/// How deep quotes, lists and items nest in a `Doc`. Deeper ones go into the deepest kept,
/// their text as paragraphs: drawing nests a UI per level, and a note thousands deep (a line of
/// `>`s, say) would run out of stack and bring the app down, at every start if it was open.
const MAX_NESTING: usize = 64;

impl Builder<'_> {
    fn footnote_number(&mut self, label: &str) -> usize {
        match self.fn_order.iter().position(|l| l == label) {
            Some(i) => i + 1,
            None => {
                self.fn_order.push(label.to_string());
                self.fn_order.len()
            }
        }
    }
}

impl Builder<'_> {
    fn push_block(&mut self, b: Block) {
        // If the innermost container is a list (shouldn't happen), wrap in an item.
        if let Some(Container::List { items, .. }) = self.stack.last_mut() {
            items.push(Item { task: None, blocks: vec![b] });
            return;
        }
        self.stack.last_mut().unwrap().blocks().push(b);
    }

    /// Tight list items contain bare inline text; flush it as a paragraph.
    fn flush(&mut self) {
        let inl = std::mem::take(&mut self.inl);
        self.push_paragraph(inl);
    }

    /// Text around an embed can be just the space before or after it; that isn't a paragraph.
    fn push_paragraph(&mut self, inl: Inlines) {
        if inl.iter().any(|s| !s.text.trim().is_empty()) {
            self.push_block(Block::Paragraph(inl));
        }
    }

    fn cur_style(&self) -> Style {
        Style { bold: self.bold > 0, italic: self.italic > 0, strike: self.strike > 0, ..self.style }
    }

    fn text(&mut self, t: &str) {
        if self.callout_header {
            return;
        }
        if let Some((_, alt)) = &mut self.embed {
            alt.push_str(t);
            return;
        }
        let style = self.cur_style();
        let link = self.link.last().cloned();
        if link.is_some() || style.code {
            self.push_span(t.to_string(), style, link);
            return;
        }
        // Split out #tags and ==highlights==.
        let mut rest = t;
        while !rest.is_empty() {
            let tag_pos = find_tag(rest);
            let hl_pos = rest.find("==").and_then(|s| rest[s + 2..].find("==").map(|e| (s, s + 2 + e)));
            match (tag_pos, hl_pos) {
                (Some((ts, te)), hl) if hl.is_none_or(|(hs, _)| ts < hs) => {
                    self.push_span(rest[..ts].to_string(), style, None);
                    let tag = &rest[ts + 1..te];
                    self.push_span(rest[ts..te].to_string(), style, Some(LinkTarget::Tag(tag.to_string())));
                    rest = &rest[te..];
                }
                (_, Some((hs, he))) => {
                    self.push_span(rest[..hs].to_string(), style, None);
                    let s = Style { highlight: true, ..style };
                    self.push_span(rest[hs + 2..he].to_string(), s, None);
                    rest = &rest[he + 2..];
                }
                _ => {
                    self.push_span(rest.to_string(), style, None);
                    break;
                }
            }
        }
    }

    fn push_span(&mut self, text: String, style: Style, link: Option<LinkTarget>) {
        if text.is_empty() || self.callout_header || self.embed.is_some() {
            return;
        }
        if let Some(last) = self.inl.last_mut()
            && last.style == style
            && last.link == link
        {
            last.text.push_str(&text);
            return;
        }
        self.inl.push(Span { text, style, link });
    }

    /// Line number of a byte offset. Offsets come mostly in order, so this counts on from the
    /// last one asked for instead of from the start (which made long notes slow to parse).
    fn line_of(&mut self, offset: usize) -> usize {
        let offset = offset.min(self.src.len());
        let (at, line) = self.line_mark;
        let bytes = self.src.as_bytes();
        let count = |r: std::ops::Range<usize>| bytes[r].iter().filter(|b| **b == b'\n').count();
        let line = if offset >= at { line + count(at..offset) } else { line - count(offset..at) };
        self.line_mark = (offset, line);
        line
    }
}

/// Finds the first `#tag` (preceded by start or whitespace). Returns (start of '#', end).
fn find_tag(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut from = 0;
    while let Some(p) = s[from..].find('#') {
        let i = from + p;
        if i == 0 || bytes[i - 1].is_ascii_whitespace() {
            let len: usize = s[i + 1..].chars().take_while(|c| crate::vault::is_tag_char(*c)).map(|c| c.len_utf8()).sum();
            if len > 0 && s[i + 1..i + 1 + len].chars().any(|c| !c.is_ascii_digit()) {
                return Some((i, i + 1 + len));
            }
        }
        from = i + 1;
    }
    None
}

/// The parser options the preview reads notes with.
pub const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_WIKILINKS)
    .union(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
    .union(Options::ENABLE_MATH)
    .union(Options::ENABLE_FOOTNOTES);

/// What the preview doesn't read as text, as byte ranges of `src`.
#[derive(Default, Debug, PartialEq)]
pub struct Hidden {
    /// The frontmatter, from its opening `---` to the end of its closing line (without the
    /// line break).
    pub front: Option<std::ops::Range<usize>>,
    /// Code blocks, code spans, math and HTML blocks (shown as code), in order; none overlap.
    pub code: Vec<std::ops::Range<usize>>,
}

/// Finds what [`Hidden`] holds with the preview's own parser, so that whatever reads notes
/// another way (the index, the property editor) agrees with what the preview shows.
pub fn hidden(src: &str) -> Hidden {
    let mut h = Hidden::default();
    for (ev, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        match ev {
            Event::Start(Tag::MetadataBlock(_)) if h.front.is_none() && h.code.is_empty() => h.front = Some(range),
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock) | Event::Code(_) | Event::InlineMath(_) | Event::DisplayMath(_) => h.code.push(range),
            _ => {}
        }
    }
    h
}

/// The frontmatter's range as [`Hidden::front`] gives it, without looking further.
pub fn frontmatter(src: &str) -> Option<std::ops::Range<usize>> {
    match Parser::new_ext(src, OPTIONS).into_offset_iter().next() {
        Some((Event::Start(Tag::MetadataBlock(_)), range)) => Some(range),
        _ => None,
    }
}

pub fn parse(src: &str) -> Doc {
    parse_with(src, true)
}

/// `parse`, finding callouts or not. A callout's title is parsed without: only a paragraph is
/// used as one, and finding callouts in it would parse its title in turn, as deep as a line of
/// `> [!a] > [!a] …` goes, until the stack ran out.
fn parse_with(src: &str, callouts: bool) -> Doc {
    let mut b = Builder {
        src,
        stack: vec![Container::Root(vec![])],
        inl: vec![],
        style: Style::default(),
        bold: 0,
        italic: 0,
        strike: 0,
        link: vec![],
        code: None,
        table_row: vec![],
        table_header: vec![],
        table_rows: vec![],
        in_meta: false,
        in_image: false,
        in_table: false,
        in_heading: false,
        embed: None,
        callout_header: false,
        fn_order: vec![],
        footnotes: vec![],
        front: None,
        line_mark: (0, 0),
        flattened: 0,
    };

    for (ev, range) in Parser::new_ext(src, OPTIONS).into_offset_iter() {
        match ev {
            // (A list that is kept keeps its items: blocks can't go in a list itself.)
            Event::Start(Tag::BlockQuote(_) | Tag::List(_)) | Event::Start(Tag::Item)
                if b.flattened > 0 || (b.stack.len() >= MAX_NESTING && !matches!(ev, Event::Start(Tag::Item))) =>
            {
                b.flush();
                b.flattened += 1;
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::Item) if b.flattened > 0 => {
                b.callout_header = false;
                b.flush();
                b.flattened -= 1;
            }
            Event::Start(tag) => match tag {
                Tag::Paragraph => b.flush(),
                Tag::Heading { .. } => {
                    b.flush();
                    b.in_heading = true;
                }
                Tag::BlockQuote(_) => {
                    b.flush();
                    let line = src[range.start..].lines().next().unwrap_or("");
                    let head = callout_head(line).filter(|_| callouts).map(|(kind, fold, title)| {
                        let title = match parse_with(&title, false).blocks.into_iter().next() {
                            Some(Block::Paragraph(inl)) => inl,
                            _ => vec![],
                        };
                        CalloutHead { kind, title, fold, offset: range.start }
                    });
                    b.callout_header = head.is_some();
                    b.stack.push(Container::Quote(vec![], head));
                }
                Tag::CodeBlock(kind) => {
                    b.flush();
                    let lang = match kind {
                        CodeBlockKind::Fenced(l) => l.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    b.code = Some((lang, String::new()));
                }
                Tag::List(start) => {
                    b.flush();
                    b.stack.push(Container::List { start, items: vec![] });
                }
                Tag::Item => b.stack.push(Container::Item(Item::default())),
                Tag::Table(_) => {
                    b.flush();
                    b.in_table = true;
                    b.table_header.clear();
                    b.table_rows.clear();
                }
                Tag::TableHead | Tag::TableRow => b.table_row.clear(),
                Tag::TableCell => b.inl.clear(),
                Tag::Emphasis => b.italic += 1,
                Tag::Strong => b.bold += 1,
                Tag::Strikethrough => b.strike += 1,
                Tag::Link { link_type, dest_url, .. } => {
                    let t = match link_type {
                        LinkType::WikiLink { .. } => LinkTarget::Wiki(dest_url.to_string()),
                        _ => LinkTarget::Url(dest_url.to_string()),
                    };
                    b.link.push(t);
                }
                Tag::Image { link_type, dest_url, .. } if !b.in_table && !b.in_heading && !b.callout_header => {
                    b.flush();
                    let wiki = matches!(link_type, LinkType::WikiLink { .. });
                    let target = dest_url.to_string();
                    // A file's path, decoded, without a `#fragment`; a web image's address as it is.
                    let target = if wiki || target.contains("://") { target } else { crate::vault::md_link_path(&target) };
                    b.embed = Some((Embed { target, wiki, alt: String::new(), width: None, height: None }, String::new()));
                    b.in_image = true;
                }
                Tag::Image { dest_url, .. } => {
                    b.in_image = true;
                    let style = Style { icon: true, ..b.cur_style() };
                    b.push_span(format!("{} ", egui_phosphor::regular::IMAGE), style, Some(LinkTarget::Url(dest_url.to_string())));
                    b.link.push(LinkTarget::Url(dest_url.to_string()));
                }
                Tag::MetadataBlock(_) => {
                    b.in_meta = true;
                    if range.start == 0 {
                        b.front = Some(String::new());
                    }
                }
                Tag::FootnoteDefinition(label) => {
                    b.flush();
                    b.stack.push(Container::Footnote(label.to_string(), vec![]));
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => {
                    b.callout_header = false;
                    let inl = std::mem::take(&mut b.inl);
                    b.push_paragraph(inl);
                }
                TagEnd::Heading(level) => {
                    let text = std::mem::take(&mut b.inl);
                    let level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    let line = b.line_of(range.start);
                    b.in_heading = false;
                    b.push_block(Block::Heading { level, text, line });
                }
                TagEnd::BlockQuote(_) => {
                    b.callout_header = false;
                    b.flush();
                    match b.stack.pop() {
                        Some(Container::Quote(blocks, None)) => b.push_block(Block::Quote(blocks)),
                        Some(Container::Quote(blocks, Some(h))) => {
                            b.push_block(Block::Callout { kind: h.kind, title: h.title, fold: h.fold, blocks, offset: h.offset })
                        }
                        _ => {}
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, mut text)) = b.code.take() {
                        if text.ends_with('\n') {
                            text.pop();
                        }
                        b.push_block(Block::Code { lang, text });
                    }
                }
                TagEnd::List(_) => {
                    if let Some(Container::List { start, items }) = b.stack.pop() {
                        b.push_block(Block::List { start, items });
                    }
                }
                TagEnd::Item => {
                    b.flush();
                    if let Some(Container::Item(item)) = b.stack.pop()
                        && let Some(Container::List { items, .. }) = b.stack.last_mut()
                    {
                        items.push(item);
                    }
                }
                TagEnd::TableCell => {
                    let cell = std::mem::take(&mut b.inl);
                    b.table_row.push(cell);
                }
                TagEnd::TableHead => b.table_header = std::mem::take(&mut b.table_row),
                TagEnd::TableRow => {
                    let row = std::mem::take(&mut b.table_row);
                    b.table_rows.push(row);
                }
                TagEnd::Table => {
                    let header = std::mem::take(&mut b.table_header);
                    let rows = std::mem::take(&mut b.table_rows);
                    b.in_table = false;
                    b.push_block(Block::Table { header, rows });
                }
                TagEnd::Emphasis => b.italic = b.italic.saturating_sub(1),
                TagEnd::Strong => b.bold = b.bold.saturating_sub(1),
                TagEnd::Strikethrough => b.strike = b.strike.saturating_sub(1),
                TagEnd::Link => {
                    b.link.pop();
                }
                TagEnd::Image => {
                    b.in_image = false;
                    if let Some((mut e, alt)) = b.embed.take() {
                        let (alt, width, height) = split_size(&alt, e.wiki);
                        e.alt = alt;
                        e.width = width;
                        e.height = height;
                        b.push_block(Block::Embed(e));
                    } else {
                        b.link.pop();
                    }
                }
                TagEnd::MetadataBlock(_) => b.in_meta = false,
                TagEnd::FootnoteDefinition => {
                    b.flush();
                    if let Some(Container::Footnote(label, blocks)) = b.stack.pop() {
                        b.footnotes.push((label, blocks));
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if b.in_meta {
                    if let Some(f) = &mut b.front {
                        f.push_str(&t);
                    }
                    continue;
                }
                if let Some((_, code)) = &mut b.code {
                    code.push_str(&t);
                } else {
                    b.text(&t);
                }
            }
            Event::Code(t) => {
                if b.embed.is_some() || b.callout_header {
                    continue;
                }
                let style = Style { code: true, ..b.cur_style() };
                let link = b.link.last().cloned();
                b.push_span(t.to_string(), style, link);
            }
            Event::DisplayMath(t) if !b.in_table && !b.in_heading && !b.callout_header && b.embed.is_none() => {
                b.flush();
                b.push_block(Block::Math(t.trim().to_string()));
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                // Each formula is its own span, even next to another one.
                let style = Style { math: true, ..Style::default() };
                if !b.callout_header && b.embed.is_none() {
                    b.inl.push(Span { text: t.to_string(), style, link: None });
                }
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                let style = Style { code: true, ..b.cur_style() };
                b.push_span(t.trim_end_matches('\n').to_string(), style, None);
            }
            Event::SoftBreak | Event::HardBreak if b.callout_header => b.callout_header = false,
            Event::SoftBreak => b.text(" "),
            Event::HardBreak => b.text("\n"),
            Event::Rule => {
                b.flush();
                b.push_block(Block::Rule);
            }
            Event::TaskListMarker(checked) => {
                if b.flattened == 0
                    && let Some(Container::Item(item)) = b.stack.last_mut()
                {
                    item.task = Some((checked, range));
                }
            }
            Event::FootnoteReference(t) => {
                let n = b.footnote_number(&t);
                let style = Style { sup: true, ..b.cur_style() };
                // Its own span, so two references in a row stay two links.
                if !b.callout_header && b.embed.is_none() {
                    b.inl.push(Span { text: n.to_string(), style, link: Some(LinkTarget::Footnote(t.to_string())) });
                }
            }
        }
    }
    b.flush();
    // Close anything left open (shouldn't happen with a well-formed event stream).
    while b.stack.len() > 1 {
        b.flush();
        match b.stack.pop().unwrap() {
            Container::Quote(blocks, _) => b.push_block(Block::Quote(blocks)),
            Container::List { start, items } => b.push_block(Block::List { start, items }),
            Container::Item(item) => b.push_block(Block::List { start: None, items: vec![item] }),
            Container::Footnote(label, blocks) => b.footnotes.push((label, blocks)),
            Container::Root(_) => unreachable!(),
        }
    }
    let Some(Container::Root(blocks)) = b.stack.pop() else { unreachable!() };
    // Numbered by first reference; footnotes nothing refers to come last, in written order.
    let mut footnotes: Vec<Footnote> = std::mem::take(&mut b.footnotes)
        .into_iter()
        .map(|(label, blocks)| {
            let number = b.footnote_number(&label);
            Footnote { label, number, blocks }
        })
        .collect();
    footnotes.sort_by_key(|f| f.number);
    Doc { blocks, footnotes, front: b.front }
}

/// Reads `> [!kind]+ title` from a quote's first line: (kind in lowercase, fold, title).
fn callout_head(line: &str) -> Option<(String, Option<bool>, String)> {
    let l = line.trim_start().strip_prefix('>')?.trim_start().strip_prefix("[!")?;
    let end = l.find(']')?;
    let kind = &l[..end];
    if kind.is_empty() || !kind.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let rest = &l[end + 1..];
    let (fold, rest) = match rest.as_bytes().first() {
        Some(b'+') => (Some(true), &rest[1..]),
        Some(b'-') => (Some(false), &rest[1..]),
        _ => (None, rest),
    };
    Some((kind.to_lowercase(), fold, rest.trim().to_string()))
}

/// Takes a size off an embed's alt text: `![[img.png|300]]`, `![[img.png|300x200]]` or
/// `![caption|300](img.png)`. Returns (alt, width, height).
fn split_size(alt: &str, wiki: bool) -> (String, Option<f32>, Option<f32>) {
    let (text, size) = match alt.rsplit_once('|') {
        Some((a, s)) => (a, s),
        None if wiki => ("", alt),
        None => (alt, ""),
    };
    let size = size.trim();
    let (w, h) = match size.split_once('x') {
        Some((w, h)) => (w, Some(h)),
        None => (size, None),
    };
    match (w.parse::<f32>(), h.map(str::parse::<f32>)) {
        (Ok(w), None) => (text.to_string(), Some(w), None),
        (Ok(w), Some(Ok(h))) => (text.to_string(), Some(w), Some(h)),
        _ => (alt.to_string(), None, None),
    }
}

/// Tracks fenced code blocks line by line. A fence closes only with the same character
/// (backtick or tilde), at least as many of them, and nothing else on the line, so a `~~~`
/// inside a ```` ``` ```` block (or a shorter run) is code, not the end of the block.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash, Debug)]
pub struct Fence(Option<(u8, usize)>);

impl Fence {
    /// Feeds one line (leading whitespace already trimmed). True when it opens or closes a
    /// fence: a line of the fence itself, not of its contents.
    pub fn line(&mut self, t: &str) -> bool {
        let Some(&c) = t.as_bytes().first().filter(|c| matches!(c, b'`' | b'~')) else { return false };
        let n = t.bytes().take_while(|b| *b == c).count();
        if n < 3 {
            return false;
        }
        match self.0 {
            None => {
                self.0 = Some((c, n));
                true
            }
            Some((open, len)) if open == c && n >= len && t[n..].trim().is_empty() => {
                self.0 = None;
                true
            }
            Some(_) => false,
        }
    }

    pub fn inside(&self) -> bool {
        self.0.is_some()
    }
}

/// Fast outline extraction straight from the source (ATX headings outside code fences).
pub fn headings(src: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut fence = Fence::default();
    for (i, line) in src.lines().enumerate() {
        let t = line.trim_start();
        if fence.line(t) || fence.inside() || !t.starts_with('#') {
            continue;
        }
        let level = t.bytes().take_while(|b| *b == b'#').count();
        if level > 6 || !t[level..].starts_with(' ') {
            continue;
        }
        out.push(Heading { level: level as u8, text: t[level..].trim().trim_end_matches('#').trim().to_string(), line: i });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_close_with_their_own_marker() {
        let inside = |src: &str| {
            let mut f = Fence::default();
            src.lines()
                .map(|l| {
                    let edge = f.line(l.trim_start());
                    edge || f.inside()
                })
                .collect::<Vec<_>>()
        };
        // Opening, a tilde run, a shorter run and one with text after it are all inside.
        assert_eq!(inside("````\n~~~\n```\n```` x\n````\nafter"), [true, true, true, true, true, false]);
        assert_eq!(inside("~~~py\n```\n~~~~\nafter"), [true, true, true, false]);
        // Two backticks aren't a fence.
        assert_eq!(inside("``\nx"), [false, false]);
        let hs = headings("```\n~~~\n# not\n```\n# yes");
        assert_eq!(hs.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(), ["yes"]);
    }

    #[test]
    fn footnotes_are_numbered_by_first_reference_and_frontmatter_is_kept() {
        let d = parse("---\ntags: [a, b]\n---\nOne[^b] two[^a] again[^b].\n\n[^a]: Alpha.\n[^b]: Beta.\n[^c]: Unused.\n");
        assert_eq!(d.front.as_deref().map(str::trim), Some("tags: [a, b]"));
        let Block::Paragraph(inl) = &d.blocks[0] else { panic!("{:?}", d.blocks) };
        let refs: Vec<&str> = inl.iter().filter(|s| s.style.sup).map(|s| s.text.as_str()).collect();
        assert_eq!(refs, ["1", "2", "1"]);
        let order: Vec<(&str, usize)> = d.footnotes.iter().map(|f| (f.label.as_str(), f.number)).collect();
        assert_eq!(order, [("b", 1), ("a", 2), ("c", 3)]);
        assert_eq!(d.blocks.len(), 1, "definitions don't show in the body");
    }

    #[test]
    fn parses_basic() {
        let d = parse("---\ntitle: x\n---\n# Hi\n\n- [ ] task [[Link|alias]]\n- item #tag\n\n| a | b |\n|---|---|\n| 1 | 2 |\n");
        assert!(matches!(d.blocks[0], Block::Heading { level: 1, .. }));
        let Block::List { items, .. } = &d.blocks[1] else { panic!() };
        assert!(items[0].task.is_some());
        let Block::Paragraph(p) = &items[0].blocks[0] else { panic!() };
        assert!(p.iter().any(|s| s.link == Some(LinkTarget::Wiki("Link".into())) && s.text == "alias"));
        let Block::Paragraph(p) = &items[1].blocks[0] else { panic!() };
        assert!(p.iter().any(|s| s.link == Some(LinkTarget::Tag("tag".into()))));
        assert!(matches!(d.blocks[2], Block::Table { .. }));
    }

    fn text_of(inl: &Inlines) -> String {
        inl.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn callouts() {
        let d = parse("> [!warning]- Be **careful**\n> body line\n> more\n\n> plain quote\n\n> [!tip]\n> - item\n");
        let Block::Callout { kind, title, fold, blocks, offset } = &d.blocks[0] else { panic!("{:?}", d.blocks[0]) };
        assert_eq!(kind, "warning");
        assert_eq!(*fold, Some(false));
        assert_eq!(*offset, 0);
        assert_eq!(text_of(title), "Be careful");
        assert!(title.iter().any(|s| s.style.bold));
        let Block::Paragraph(p) = &blocks[0] else { panic!() };
        assert_eq!(text_of(p), "body line more");
        assert!(matches!(d.blocks[1], Block::Quote(_)));
        let Block::Callout { kind, title, fold, blocks, .. } = &d.blocks[2] else { panic!() };
        assert_eq!((kind.as_str(), title.is_empty(), *fold), ("tip", true, None));
        assert!(matches!(blocks[0], Block::List { .. }));
    }

    #[test]
    fn nested_callout_and_single_line() {
        let d = parse("> [!note] Outer\n> > [!bug] Inner\n> > text\n\n> [!info] Only a title\n");
        let Block::Callout { blocks, .. } = &d.blocks[0] else { panic!("{:?}", d.blocks[0]) };
        let Block::Callout { kind, blocks: inner, .. } = &blocks[0] else { panic!("{:?}", blocks) };
        assert_eq!(kind, "bug");
        assert_eq!(inner.len(), 1);
        let Block::Callout { blocks, title, .. } = &d.blocks[1] else { panic!() };
        assert!(blocks.is_empty());
        assert_eq!(text_of(title), "Only a title");
    }

    #[test]
    fn embeds() {
        let d = parse("Look ![[cat.png|300]] here\n\n![a cat|200x100](img/my%20cat.jpg)\n\n![[Other note#Part]]\n\n| ![x](y.png) |\n|---|\n| a |\n");
        let Block::Paragraph(p) = &d.blocks[0] else { panic!() };
        assert_eq!(text_of(p), "Look ");
        let Block::Embed(e) = &d.blocks[1] else { panic!("{:?}", d.blocks[1]) };
        assert_eq!(e, &Embed { target: "cat.png".into(), wiki: true, alt: String::new(), width: Some(300.0), height: None });
        assert!(matches!(&d.blocks[2], Block::Paragraph(p) if text_of(p) == " here"));
        let Block::Embed(e) = &d.blocks[3] else { panic!() };
        assert_eq!((e.target.as_str(), e.alt.as_str(), e.width, e.height, e.wiki), ("img/my cat.jpg", "a cat", Some(200.0), Some(100.0), false));
        let Block::Embed(e) = &d.blocks[4] else { panic!() };
        assert_eq!((e.target.as_str(), e.alt.as_str(), e.width), ("Other note#Part", "Other note#Part", None));
        // In a table the image stays inline.
        assert!(matches!(d.blocks[5], Block::Table { .. }));
    }

    #[test]
    fn math() {
        let d = parse("Energy $E=mc^2$ and $5 or $10.\n\n$$\n\\frac{a}{b}\n$$\n");
        let Block::Paragraph(p) = &d.blocks[0] else { panic!() };
        assert!(p.iter().any(|s| s.style.math && s.text == "E=mc^2"));
        // Prices aren't formulas.
        assert!(text_of(p).contains("$5 or $10"));
        assert!(matches!(&d.blocks[1], Block::Math(m) if m == "\\frac{a}{b}"));
    }

    /// How deep blocks nest in a doc.
    fn depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|b| match b {
                Block::Quote(bs) | Block::Callout { blocks: bs, .. } => 1 + depth(bs),
                Block::List { items, .. } => 1 + items.iter().map(|i| 1 + depth(&i.blocks)).max().unwrap_or(0),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    /// However deep a note nests, its doc doesn't (drawing it would run out of stack), and
    /// the text deeper down is still there.
    #[test]
    fn nesting_is_capped() {
        let quotes = ">".repeat(5000) + " deep";
        let lists: String = (0..3000).map(|i| format!("{}- [x] item {i}\n", "  ".repeat(i))).collect();
        let callouts = "> [!a] ".repeat(5000);
        for src in [quotes, lists, callouts] {
            let d = parse(&src);
            assert!(depth(&d.blocks) <= MAX_NESTING + 1, "{}", depth(&d.blocks));
        }
        let d = parse(&(">".repeat(5000) + " deep"));
        let mut b = &d.blocks;
        while let [Block::Quote(inner)] = b.as_slice() {
            b = inner;
        }
        assert!(matches!(b.as_slice(), [Block::Paragraph(p)] if text_of(p) == "deep"));
        // Wherever the cap falls, after a quote or right on a list: a kept list keeps its items.
        for k in MAX_NESTING - 4..MAX_NESTING + 2 {
            let q = ">".repeat(k);
            let d = parse(&format!("{q}- a\n{q}  - [ ] b\n{q}    > c\n"));
            assert!(depth(&d.blocks) <= MAX_NESTING + 1);
        }
    }
}
