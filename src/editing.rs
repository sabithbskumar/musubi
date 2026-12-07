//! Markdown-aware text edits shared by the editor and vim mode: list continuation,
//! indenting, line-prefix toggles and block inserts. Positions are byte offsets.

/// The list or quote marker at the start of a line.
#[derive(Debug, Clone, PartialEq)]
pub struct Prefix {
    /// Leading whitespace.
    pub indent: String,
    pub kind: Marker,
    /// Byte length of indent + marker + the space after it.
    pub len: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Marker {
    Bullet(char),
    Task(char),
    Number(u64, char),
    Quote,
}

impl Prefix {
    /// The marker a new item after this one starts with.
    fn next(&self) -> String {
        let m = match &self.kind {
            Marker::Bullet(c) => format!("{c} "),
            Marker::Task(c) => format!("{c} [ ] "),
            Marker::Number(n, d) => format!("{}{d} ", n + 1),
            Marker::Quote => "> ".to_string(),
        };
        format!("{}{m}", self.indent)
    }
}

pub fn line_start(text: &str, byte: usize) -> usize {
    text[..byte].rfind('\n').map(|p| p + 1).unwrap_or(0)
}

pub fn line_end(text: &str, byte: usize) -> usize {
    text[byte..].find('\n').map(|p| byte + p).unwrap_or(text.len())
}

pub fn parse_prefix(line: &str) -> Option<Prefix> {
    let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = line[..indent_len].to_string();
    let rest = &line[indent_len..];
    let mk = |kind, len: usize| Some(Prefix { indent: indent.clone(), kind, len: indent_len + len });
    if let Some(r) = rest.strip_prefix("> ").or(if rest == ">" { Some("") } else { None }) {
        let _ = r;
        return mk(Marker::Quote, if rest == ">" { 1 } else { 2 });
    }
    let mut chars = rest.chars();
    match chars.next()? {
        c @ ('-' | '*' | '+') => {
            let after = &rest[1..];
            if !(after.starts_with(' ') || after.is_empty()) {
                return None;
            }
            let body = after.strip_prefix(' ').unwrap_or(after);
            for task in ["[ ] ", "[x] ", "[X] "] {
                if body.starts_with(task) {
                    return mk(Marker::Task(c), 2 + task.len());
                }
            }
            if ["[ ]", "[x]", "[X]"].contains(&body) {
                return mk(Marker::Task(c), 2 + 3);
            }
            mk(Marker::Bullet(c), if after.is_empty() { 1 } else { 2 })
        }
        '0'..='9' => {
            let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
            if digits > 9 {
                return None;
            }
            let delim = rest[digits..].chars().next()?;
            if delim != '.' && delim != ')' {
                return None;
            }
            let after = &rest[digits + 1..];
            if !(after.starts_with(' ') || after.is_empty()) {
                return None;
            }
            let n = rest[..digits].parse().ok()?;
            mk(Marker::Number(n, delim), digits + 1 + usize::from(!after.is_empty()))
        }
        _ => None,
    }
}

/// Enter inside a list item: start the next item, or end the list when the item is empty.
/// Returns the new text and cursor, or None when Enter should insert a plain newline.
pub fn continue_list(text: &str, cursor: usize) -> Option<(String, usize)> {
    let ls = line_start(text, cursor);
    let le = line_end(text, cursor);
    let line = &text[ls..le];
    let p = parse_prefix(line)?;
    if cursor < ls + p.len {
        return None;
    }
    let mut out = text.to_string();
    if line[p.len..].trim().is_empty() {
        // An empty item ends the list; a nested one moves out a level first.
        if !p.indent.is_empty() {
            let (new, _, _) = indent_lines(text, ls, ls, true);
            let removed = text.len() - new.len();
            return Some((new, cursor - removed));
        }
        out.replace_range(ls..le, "");
        return Some((out, ls));
    }
    let next = p.next();
    let insert = format!("\n{next}");
    out.insert_str(cursor, &insert);
    let new_cursor = cursor + insert.len();
    if matches!(p.kind, Marker::Number(..)) {
        out = renumber_after(&out, new_cursor);
    }
    Some((out, new_cursor))
}

/// Renumbers the numbered items that follow the line holding `byte`, at the same indent,
/// so inserting an item in the middle keeps the sequence.
pub fn renumber_after(text: &str, byte: usize) -> String {
    let ls = line_start(text, byte);
    let le = line_end(text, byte);
    let Some(Prefix { indent, kind: Marker::Number(mut n, _), .. }) = parse_prefix(&text[ls..le]) else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(&text[..le]);
    let mut pos = le;
    let mut done = false;
    while pos < text.len() {
        // pos sits on the '\n' ending the previous line.
        let start = pos + 1;
        let end = line_end(text, start);
        let line = &text[start..end];
        out.push('\n');
        if !done {
            match parse_prefix(line) {
                Some(p) if p.indent == indent => match p.kind {
                    Marker::Number(_, d) => {
                        n += 1;
                        out.push_str(&format!("{indent}{n}{d} "));
                        out.push_str(&line[p.len..]);
                        pos = end;
                        continue;
                    }
                    _ => done = true,
                },
                Some(p) if p.indent.len() > indent.len() => {}
                _ if line.starts_with([' ', '\t']) && !line.trim().is_empty() => {}
                _ => done = true,
            }
        }
        out.push_str(line);
        pos = end;
    }
    out
}

/// Indents (or outdents) every line touched by `a..b` by one tab.
/// Returns the new text and the adjusted range.
pub fn indent_lines(text: &str, a: usize, b: usize, outdent: bool) -> (String, usize, usize) {
    let first = line_start(text, a);
    let last_end = line_end(text, b);
    let mut out = String::with_capacity(text.len() + 16);
    out.push_str(&text[..first]);
    let (mut na, mut nb) = (a, b);
    let mut pos = first;
    loop {
        let end = line_end(text, pos);
        let line = &text[pos..end];
        let line_out = out.len();
        // Old offsets on this line map to new ones: `added` bytes inserted, or `cut` removed, at its start.
        let (added, cut) = if outdent {
            let cut = if line.starts_with('\t') { 1 } else { line.bytes().take(4).take_while(|c| *c == b' ').count() };
            out.push_str(&line[cut..]);
            (0, cut)
        } else if line.is_empty() && pos != first {
            out.push_str(line);
            (0, 0)
        } else {
            out.push('\t');
            out.push_str(line);
            (1, 0)
        };
        let map = |x: usize| line_out + added + (x - pos).saturating_sub(cut);
        if (pos..=end).contains(&a) {
            na = map(a);
        }
        if (pos..=end).contains(&b) {
            nb = map(b);
        }
        if end >= last_end {
            out.push_str(&text[end..]);
            break;
        }
        out.push('\n');
        pos = end + 1;
    }
    (out, na, nb)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    Bullet,
    Numbered,
    Task,
    Quote,
    Heading(u8),
}

/// Turns every line in `a..b` into the given kind, or back to plain text when they all are already.
pub fn toggle_lines(text: &str, a: usize, b: usize, kind: LineKind) -> (String, usize, usize) {
    let first = line_start(text, a);
    let last_end = line_end(text, b);
    let lines: Vec<&str> = text[first..last_end].split('\n').collect();
    let is_kind = |l: &str| match (kind, parse_prefix(l).map(|p| p.kind)) {
        (LineKind::Bullet, Some(Marker::Bullet(_))) => true,
        (LineKind::Numbered, Some(Marker::Number(..))) => true,
        (LineKind::Task, Some(Marker::Task(_))) => true,
        (LineKind::Quote, Some(Marker::Quote)) => true,
        (LineKind::Heading(n), _) => heading_level(l) == n,
        _ => false,
    };
    let content: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let all = !content.is_empty() && lines.iter().filter(|l| !l.trim().is_empty()).all(|l| is_kind(l));
    let mut n = 0;
    let rewritten: Vec<String> = lines
        .iter()
        .map(|l| {
            if l.trim().is_empty() && lines.len() > 1 {
                return l.to_string();
            }
            let (indent, body) = strip_marker(l);
            if all {
                return format!("{indent}{body}");
            }
            n += 1;
            let m = match kind {
                LineKind::Bullet => "- ".to_string(),
                LineKind::Numbered => format!("{n}. "),
                LineKind::Task => "- [ ] ".to_string(),
                LineKind::Quote => "> ".to_string(),
                LineKind::Heading(h) => format!("{} ", "#".repeat(h as usize)),
            };
            let indent = if matches!(kind, LineKind::Heading(_)) { "" } else { indent };
            format!("{indent}{m}{body}")
        })
        .collect();
    let joined = rewritten.join("\n");
    let mut out = String::with_capacity(text.len() + joined.len());
    out.push_str(&text[..first]);
    out.push_str(&joined);
    out.push_str(&text[last_end..]);
    // A single line keeps the caret at the end of its text; a range keeps covering the lines.
    if a == b && lines.len() == 1 {
        let c = first + joined.len() - (lines[0].len() - (a - first)).min(joined.len());
        let body_start = first + joined.len() - strip_marker(&joined).1.len();
        return (out, c.max(body_start), c.max(body_start));
    }
    (out, first, first + joined.len())
}

fn heading_level(line: &str) -> u8 {
    let n = line.bytes().take_while(|c| *c == b'#').count();
    if (1..=6).contains(&n) && line[n..].starts_with(' ') { n as u8 } else { 0 }
}

/// Splits a line into its indent and its text without any list, quote or heading marker.
fn strip_marker(line: &str) -> (&str, &str) {
    let h = heading_level(line);
    if h > 0 {
        return ("", &line[h as usize + 1..]);
    }
    match parse_prefix(line) {
        Some(p) => (&line[..p.indent.len()], &line[p.len..]),
        None => {
            let i = line.len() - line.trim_start_matches([' ', '\t']).len();
            (&line[..i], &line[i..])
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlockKind {
    CodeBlock,
    Table,
    Divider,
    Callout,
}

/// Inserts a block on its own lines at the cursor. Returns the new text and where the caret goes.
pub fn insert_block(text: &str, a: usize, b: usize, kind: BlockKind) -> (String, usize) {
    let selected = &text[a..b];
    let (body, caret_off) = match kind {
        BlockKind::CodeBlock => {
            let s = format!("```\n{selected}\n```");
            (s, 3)
        }
        BlockKind::Table => ("| Column 1 | Column 2 |\n| --- | --- |\n|  |  |".to_string(), 2),
        BlockKind::Divider => ("---".to_string(), 3),
        BlockKind::Callout => {
            // Every line of the selection goes in, not just the first.
            let s = format!("> [!note] \n> {}", selected.replace('\n', "\n> "));
            (s, 10)
        }
    };
    let ls = line_start(text, a);
    let le = line_end(text, b);
    let before_blank = text[ls..a].trim().is_empty();
    let after_blank = text[b..le].trim().is_empty();
    let mut out = String::with_capacity(text.len() + body.len() + 4);
    let lead = if before_blank { "" } else { "\n\n" };
    let start = if before_blank { ls } else { a };
    out.push_str(&text[..start]);
    out.push_str(lead);
    let block_at = out.len();
    out.push_str(&body);
    let mut tail = if after_blank { &text[le..] } else { &text[b..] };
    if kind == BlockKind::Divider {
        out.push('\n');
        if tail.starts_with('\n') {
            tail = &tail[1..];
        }
        let caret = out.len();
        if !tail.is_empty() {
            out.push('\n');
        }
        out.push_str(tail);
        return (out, caret);
    }
    if !after_blank {
        out.push_str("\n\n");
    }
    out.push_str(tail);
    (out, block_at + caret_off)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(text: &str) -> String {
        let c = text.find('|').unwrap();
        let t = text.replacen('|', "", 1);
        let (mut out, nc) = continue_list(&t, c).unwrap_or_else(|| (t.clone(), usize::MAX));
        if nc != usize::MAX {
            out.insert(nc, '|');
        }
        out
    }

    #[test]
    fn continues_lists() {
        assert_eq!(enter("- one|"), "- one\n- |");
        assert_eq!(enter("* one|"), "* one\n* |");
        assert_eq!(enter("- [x] done|"), "- [x] done\n- [ ] |");
        assert_eq!(enter("3. three|"), "3. three\n4. |");
        assert_eq!(enter("> quote|"), "> quote\n> |");
        assert_eq!(enter("\t- nested|"), "\t- nested\n\t- |");
        assert_eq!(enter("- sp|lit"), "- sp\n- |lit");
        assert_eq!(enter("plain|"), "plain");
    }

    #[test]
    fn empty_item_ends_list() {
        assert_eq!(enter("- one\n- |"), "- one\n|");
        assert_eq!(enter("- one\n\t- |"), "- one\n- |");
        assert_eq!(enter("1. a\n2. |"), "1. a\n|");
    }

    #[test]
    fn renumbers_following_items() {
        assert_eq!(enter("1. a|\n2. b\n3. c\n\nafter"), "1. a\n2. |\n3. b\n4. c\n\nafter");
        assert_eq!(enter("1. a|\n\t- sub\n2. b"), "1. a\n2. |\n\t- sub\n3. b");
    }

    #[test]
    fn indents_and_outdents() {
        let (s, a, b) = indent_lines("- a\n- b", 6, 6, false);
        assert_eq!((s.as_str(), a, b), ("- a\n\t- b", 7, 7));
        let (s, a, _) = indent_lines("- a\n\t- b", 7, 7, true);
        assert_eq!((s.as_str(), a), ("- a\n- b", 6));
        let (s, _, _) = indent_lines("x\ny", 0, 3, false);
        assert_eq!(s, "\tx\n\ty");
        let (s, _, _) = indent_lines("    x", 4, 4, true);
        assert_eq!(s, "x");
    }

    #[test]
    fn toggles_line_kinds() {
        assert_eq!(toggle_lines("a\nb", 0, 3, LineKind::Bullet).0, "- a\n- b");
        assert_eq!(toggle_lines("- a\n- b", 0, 6, LineKind::Bullet).0, "a\nb");
        assert_eq!(toggle_lines("- a\n- b", 0, 6, LineKind::Numbered).0, "1. a\n2. b");
        assert_eq!(toggle_lines("a", 1, 1, LineKind::Task).0, "- [ ] a");
        assert_eq!(toggle_lines("- a", 3, 3, LineKind::Heading(2)).0, "## a");
        let (s, c, _) = toggle_lines("hello", 5, 5, LineKind::Bullet);
        assert_eq!((s.as_str(), c), ("- hello", 7));
    }

    #[test]
    fn inserts_blocks() {
        let (s, c) = insert_block("text", 4, 4, BlockKind::Divider);
        assert_eq!(s, "text\n\n---\n");
        assert_eq!(c, s.len());
        let (s, c) = insert_block("", 0, 0, BlockKind::CodeBlock);
        assert_eq!((s.as_str(), c), ("```\n\n```", 3));
        // Every selected line goes in the callout.
        let (s, _) = insert_block("a\n\n- b", 0, 6, BlockKind::Callout);
        assert_eq!(s, "> [!note] \n> a\n> \n> - b");
    }
}
