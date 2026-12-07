//! Note properties: the YAML frontmatter at the top of a note, read as a list of keys and values
//! and edited one key at a time. Only the simple YAML that notes use is understood (scalars,
//! `[a, b]` lists and `- item` lists); an edit rewrites just the lines of that key, so anything
//! else in the frontmatter (comments, nested maps) is left as written.

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    List(Vec<String>),
    Bool(bool),
}

impl Value {
    /// How the value reads in an edit field: lists as comma-separated items.
    pub fn to_input(&self) -> String {
        match self {
            Value::Text(s) => s.clone(),
            Value::List(items) => items.join(", "),
            Value::Bool(b) => b.to_string(),
        }
    }

    /// Reads an edit field back, keeping the kind the property had: a list stays a list.
    pub fn from_input(input: &str, like: &Value) -> Value {
        let input = input.trim();
        match like {
            Value::List(_) => Value::List(input.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()),
            Value::Bool(_) if input == "true" || input == "false" => Value::Bool(input == "true"),
            _ => Value::Text(input.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub key: String,
    pub value: Value,
}

/// Byte range of the frontmatter's body (between the `---` lines) and of the whole block, with
/// the closing line's line break. The block is the one the preview finds, so that what is edited
/// is what the property panel shows: a `---` followed by a blank line, for one, is a rule.
fn bounds(src: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let r = crate::markdown::frontmatter(src)?;
    let block = &src[r.clone()];
    let body_start = r.start + block.find('\n')? + 1;
    let body_end = r.start + block.trim_end_matches(['\r', '\n']).rfind('\n')? + 1;
    let rest = &src[r.end..];
    let end = r.end + if rest.starts_with("\r\n") { 2 } else { usize::from(rest.starts_with('\n')) };
    Some((body_start..body_end.max(body_start), r.start..end))
}

#[cfg(test)]
pub fn parse(src: &str) -> Vec<Prop> {
    let Some((body, _)) = bounds(src) else { return vec![] };
    parse_body(&src[body])
}

pub fn parse_body(body: &str) -> Vec<Prop> {
    let mut out: Vec<Prop> = Vec::new();
    for line in body.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with([' ', '\t']);
        if indented {
            // `  - item` under a key with no inline value.
            if let Some(item) = line.trim_start().strip_prefix("- ").or(line.trim_start().strip_prefix('-').filter(|r| r.is_empty()))
                && let Some(last) = out.last_mut()
            {
                let item = unquote(item.trim());
                match &mut last.value {
                    Value::List(items) => items.push(item),
                    Value::Text(t) if t.is_empty() => last.value = Value::List(vec![item]),
                    _ => {}
                }
            }
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else { continue };
        let rest = rest.trim();
        let value = if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            Value::List(inner.split(',').map(|s| unquote(s.trim())).filter(|s| !s.is_empty()).collect())
        } else if rest == "true" || rest == "false" {
            Value::Bool(rest == "true")
        } else {
            Value::Text(unquote(rest))
        };
        out.push(Prop { key: key.trim().to_string(), value });
    }
    out
}

/// A scalar as YAML reads it: a double-quoted one has its escapes (as `scalar` writes them)
/// undone, and a single-quoted one its doubled quotes.
fn unquote(s: &str) -> String {
    let q = |c| s.len() >= 2 && s.starts_with(c) && s.ends_with(c);
    if q('"') {
        let mut out = String::new();
        let mut chars = s[1..s.len() - 1].chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(e) => out.push(e),
                None => out.push('\\'),
            }
        }
        out
    } else if q('\'') {
        s[1..s.len() - 1].replace("''", "'")
    } else {
        s.to_string()
    }
}

/// Quotes a scalar when YAML would read it as something else.
fn scalar(s: &str) -> String {
    let special = s.contains(": ")
        || s.contains(" #")
        || s.starts_with(['[', '{', '&', '*', '!', '|', '>', '%', '@', '`', '"', '\'', '#', '-', '?'])
        || s.ends_with(':')
        // Would read back as a yes/no, not text.
        || s == "true"
        || s == "false";
    if special { format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")) } else { s.to_string() }
}

fn lines_for(key: &str, value: &Value) -> String {
    match value {
        Value::Text(s) if s.is_empty() => format!("{key}:\n"),
        Value::Text(s) => format!("{key}: {}\n", scalar(s)),
        Value::Bool(b) => format!("{key}: {b}\n"),
        Value::List(items) if items.is_empty() => format!("{key}: []\n"),
        Value::List(items) => {
            let mut out = format!("{key}:\n");
            for i in items {
                out.push_str(&format!("  - {}\n", scalar(i)));
            }
            out
        }
    }
}

/// Byte range, within `body`, of the lines that belong to `key` (its line and indented ones after it).
fn key_range(body: &str, key: &str) -> Option<std::ops::Range<usize>> {
    let mut at = 0;
    let mut found: Option<usize> = None;
    for line in body.split_inclusive('\n') {
        let top = !line.starts_with([' ', '\t']) && !line.trim().is_empty();
        if let Some(start) = found {
            if top {
                return Some(start..at);
            }
        } else if top && line.split_once(':').is_some_and(|(k, _)| k.trim() == key) {
            found = Some(at);
        }
        at += line.len();
    }
    found.map(|s| s..body.len())
}

/// Sets `key` to `value`, adding the key (and the frontmatter itself) when missing.
pub fn set(src: &str, key: &str, value: &Value) -> String {
    let new_lines = lines_for(key, value);
    let Some((body, _)) = bounds(src) else {
        return format!("---\n{new_lines}---\n{src}");
    };
    let b = &src[body.clone()];
    match key_range(b, key) {
        Some(r) => format!("{}{}{}", &src[..body.start + r.start], new_lines, &src[body.start + r.end..]),
        None => {
            let sep = if b.is_empty() || b.ends_with('\n') { "" } else { "\n" };
            format!("{}{sep}{}{}", &src[..body.end], new_lines, &src[body.end..])
        }
    }
}

/// Removes `key`; drops the frontmatter when it was the last thing in it.
pub fn remove(src: &str, key: &str) -> String {
    let Some((body, whole)) = bounds(src) else { return src.to_string() };
    let b = &src[body.clone()];
    let Some(r) = key_range(b, key) else { return src.to_string() };
    let rest = format!("{}{}", &b[..r.start], &b[r.end..]);
    if rest.trim().is_empty() {
        return format!("{}{}", &src[..whole.start], &src[whole.end..]);
    }
    format!("{}{}{}", &src[..body.start + r.start], &b[r.end..], &src[body.end..])
}

/// Renames `from` to `to`, keeping its value and place.
pub fn rename(src: &str, from: &str, to: &str) -> String {
    let Some((body, _)) = bounds(src) else { return src.to_string() };
    let b = &src[body.clone()];
    let Some(r) = key_range(b, from) else { return src.to_string() };
    let lines = &b[r.clone()];
    let colon = lines.find(':').unwrap_or(0);
    format!("{}{}{}{}", &src[..body.start + r.start], to, &lines[colon..], &src[body.start + r.end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frontmatter edited is the one the preview shows.
    #[test]
    fn edits_the_frontmatter_the_preview_finds() {
        let v = Value::Text("1".into());
        // A blank line after the `---` makes it a rule, so a new frontmatter goes on top.
        assert_eq!(set("---\n\na: b\n---\nx", "k", &v), "---\nk: 1\n---\n---\n\na: b\n---\nx");
        // Blank lines may come before it.
        assert_eq!(set("\n---\na: b\n---\nx", "a", &v), "\n---\na: 1\n---\nx");
        assert_eq!(remove("\n---\na: b\n---\nx", "a"), "\nx");
        assert_eq!(set("---\r\na: b\r\n...\r\nx", "c", &v), "---\r\na: b\r\nc: 1\n...\r\nx");
        assert_eq!(parse("  ---\na: b\n---\n"), vec![]);
    }

    const NOTE: &str = "---\ntitle: Hello: world\ntags: [a, \"b c\"]\naliases:\n  - One\n  - Two\ndone: false\n# a comment\n---\n# Body\n";

    #[test]
    fn reads_scalars_inline_and_block_lists() {
        let p = parse(NOTE);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0], Prop { key: "title".into(), value: Value::Text("Hello: world".into()) });
        assert_eq!(p[1].value, Value::List(vec!["a".into(), "b c".into()]));
        assert_eq!(p[2].value, Value::List(vec!["One".into(), "Two".into()]));
        assert_eq!(p[3].value, Value::Bool(false));
        assert!(parse("# no frontmatter\n").is_empty());
    }

    #[test]
    fn edits_touch_only_their_key() {
        let s = set(NOTE, "aliases", &Value::List(vec!["Three".into()]));
        assert!(s.contains("aliases:\n  - Three\ndone: false\n# a comment\n---\n# Body"), "{s}");
        let s = set(&s, "status", &Value::Text("draft: 1".into()));
        assert!(s.contains("# a comment\nstatus: \"draft: 1\"\n---"), "{s}");
        assert_eq!(parse(&s).last().unwrap().value, Value::Text("draft: 1".into()));
        let s = remove(&s, "tags");
        assert!(!s.contains("tags"));
        let s = rename(&s, "title", "name");
        assert!(s.starts_with("---\nname: Hello: world\n"), "{s}");
    }

    #[test]
    fn adds_and_removes_the_whole_block() {
        let s = set("Body\n", "tags", &Value::List(vec!["x".into()]));
        assert_eq!(s, "---\ntags:\n  - x\n---\nBody\n");
        assert_eq!(remove(&s, "tags"), "Body\n");
    }

    /// What is written reads back the same, however often it is saved: quotes and backslashes
    /// aren't escaped once more each time, and text that looks like a yes/no stays text.
    #[test]
    fn values_read_back_as_written() {
        for v in ["\"quoted\" and C:\\dir", "a: b\\c", "true", "it's", "#x \\"] {
            for value in [Value::Text(v.into()), Value::List(vec![v.into()])] {
                let mut src = "---\nk: x\n---\n".to_string();
                for _ in 0..3 {
                    src = set(&src, "k", &value);
                    assert_eq!(parse(&src)[0].value, value, "{src:?}");
                }
            }
        }
        assert_eq!(parse("---\na: 'it''s'\nb: \"x\\ty\"\n---\n")[0].value, Value::Text("it's".into()));
        assert_eq!(parse("---\nb: \"x\\ty\"\n---\n")[0].value, Value::Text("x\ty".into()));
    }
}
