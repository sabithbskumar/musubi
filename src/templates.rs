//! Templates: notes in a templates folder, inserted with
//! `{{title}}`, `{{date}}`, `{{time}}` and `{{date:FORMAT}}` filled in (moment.js formats).

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};

/// Fills in a template's variables.
pub fn expand<Tz: TimeZone>(tpl: &str, title: &str, now: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    let mut out = String::with_capacity(tpl.len());
    let mut rest = tpl;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = after[..end].trim();
        let (name, fmt) = match inner.split_once(':') {
            Some((n, f)) => (n.trim(), Some(f.trim())),
            None => (inner, None),
        };
        match name.to_ascii_lowercase().as_str() {
            "title" => out.push_str(title),
            "date" => out.push_str(&moment(fmt.unwrap_or("YYYY-MM-DD"), now)),
            "time" => out.push_str(&moment(fmt.unwrap_or("HH:mm"), now)),
            // Anything else isn't ours: leave it as written.
            _ => out.push_str(&rest[start..start + 2 + end + 2]),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Formats a time with moment.js tokens: YYYY MM DD HH mm ss, names (MMMM dddd), Do, A, and
/// `[literal text]`.
pub fn moment<Tz: TimeZone>(fmt: &str, t: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    const TOKENS: [&str; 26] = [
        "YYYY", "YY", "MMMM", "MMM", "MM", "M", "DDDD", "DDD", "Do", "DD", "D", "dddd", "ddd", "dd", "d", "HH", "H", "hh", "h", "mm", "m", "ss", "s",
        "A", "a", "X",
    ];
    let mut out = String::new();
    let mut rest = fmt;
    'outer: while !rest.is_empty() {
        if let Some(lit) = rest.strip_prefix('[') {
            let end = lit.find(']').unwrap_or(lit.len());
            out.push_str(&lit[..end]);
            rest = lit.get(end + 1..).unwrap_or("");
            continue;
        }
        for tok in TOKENS {
            if let Some(r) = rest.strip_prefix(tok) {
                let h12 = (t.hour() + 11) % 12 + 1;
                let s = match tok {
                    "YYYY" => format!("{:04}", t.year()),
                    "YY" => format!("{:02}", t.year() % 100),
                    "MMMM" => t.format("%B").to_string(),
                    "MMM" => t.format("%b").to_string(),
                    "MM" => format!("{:02}", t.month()),
                    "M" => t.month().to_string(),
                    "DDDD" => format!("{:03}", t.ordinal()),
                    "DDD" => t.ordinal().to_string(),
                    "Do" => ordinal(t.day()),
                    "DD" => format!("{:02}", t.day()),
                    "D" => t.day().to_string(),
                    "dddd" => t.format("%A").to_string(),
                    "ddd" => t.format("%a").to_string(),
                    "dd" => t.format("%a").to_string().chars().take(2).collect(),
                    "d" => t.weekday().num_days_from_sunday().to_string(),
                    "HH" => format!("{:02}", t.hour()),
                    "H" => t.hour().to_string(),
                    "hh" => format!("{h12:02}"),
                    "h" => h12.to_string(),
                    "mm" => format!("{:02}", t.minute()),
                    "m" => t.minute().to_string(),
                    "ss" => format!("{:02}", t.second()),
                    "s" => t.second().to_string(),
                    "A" => if t.hour() < 12 { "AM" } else { "PM" }.to_string(),
                    "a" => if t.hour() < 12 { "am" } else { "pm" }.to_string(),
                    _ => t.timestamp().to_string(),
                };
                out.push_str(&s);
                rest = r;
                continue 'outer;
            }
        }
        let c = rest.chars().next().unwrap();
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (1, r) if r != 11 => "st",
        (2, r) if r != 12 => "nd",
        (3, r) if r != 13 => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// Splits `---` frontmatter off: (its lines without the fences, the byte where the body starts).
fn frontmatter(s: &str) -> Option<(&str, usize)> {
    let inner = s.strip_prefix("---\n").or_else(|| s.strip_prefix("---\r\n"))?;
    let start = s.len() - inner.len();
    let mut pos = 0;
    for line in inner.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return Some((&inner[..pos], start + pos + line.len()));
        }
        pos += line.len();
    }
    None
}

/// The top-level keys of frontmatter, each with its lines (a key and any indented lines after it).
fn fields(fm: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in fm.split_inclusive('\n') {
        let top = !line.starts_with([' ', '\t', '-']) && line.contains(':');
        match (top, out.last_mut()) {
            (true, _) => {
                let key = line.split(':').next().unwrap_or("").trim().to_string();
                out.push((key, line.to_string()));
            }
            (false, Some((_, text))) => text.push_str(line),
            (false, None) => {}
        }
    }
    for (_, text) in &mut out {
        if !text.ends_with('\n') {
            text.push('\n');
        }
    }
    out
}

/// Inserts an expanded template into a note at `cursor` (a byte offset). Template properties
/// join the note's frontmatter, keeping the note's own values; the body goes at the cursor, or
/// after the frontmatter if the cursor is inside it. Returns the text and the byte after the body.
pub fn insert(text: &str, cursor: usize, tpl: &str) -> (String, usize) {
    if text.trim().is_empty() {
        return (tpl.to_string(), tpl.len());
    }
    let cursor = cursor.min(text.len());
    let Some((tfm, tbody_at)) = frontmatter(tpl) else {
        let mut out = text.to_string();
        out.insert_str(cursor, tpl);
        return (out, cursor + tpl.len());
    };
    let body = &tpl[tbody_at..];
    let (head, rest_at, cursor) = match frontmatter(text) {
        Some((nfm, at)) => {
            let have: Vec<String> = fields(nfm).into_iter().map(|(k, _)| k).collect();
            let mut fm = nfm.to_string();
            if !fm.is_empty() && !fm.ends_with('\n') {
                fm.push('\n');
            }
            for (k, lines) in fields(tfm) {
                if !have.contains(&k) {
                    fm.push_str(&lines);
                }
            }
            (format!("---\n{fm}---\n"), at, cursor.max(at))
        }
        None => {
            let mut fm = tfm.to_string();
            if !fm.ends_with('\n') {
                fm.push('\n');
            }
            (format!("---\n{fm}---\n"), 0, cursor)
        }
    };
    let rest = &text[rest_at..];
    let at = cursor - rest_at;
    let out = format!("{head}{}{body}{}", &rest[..at], &rest[at..]);
    let caret = head.len() + at + body.len();
    (out, caret)
}

pub fn now() -> DateTime<Local> {
    Local::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};

    fn t() -> DateTime<FixedOffset> {
        FixedOffset::east_opt(0).unwrap().with_ymd_and_hms(2026, 3, 1, 14, 5, 9).unwrap()
    }

    #[test]
    fn variables() {
        let s = expand("# {{title}}\n{{date}} {{time}} {{date:dddd, MMMM Do YYYY}} {{time:h:mm A}} {{other}}", "Plan", &t());
        assert_eq!(s, "# Plan\n2026-03-01 14:05 Sunday, March 1st 2026 2:05 PM {{other}}");
        assert_eq!(moment("[Week of] YYYY-MM-DD", &t()), "Week of 2026-03-01");
        assert_eq!(moment("DD/MM/YY HH:mm:ss", &t()), "01/03/26 14:05:09");
        assert_eq!(ordinal(11), "11th");
        assert_eq!(ordinal(22), "22nd");
        assert_eq!(expand("{{date", "x", &t()), "{{date");
    }

    #[test]
    fn inserting() {
        // Plain template at the cursor.
        assert_eq!(insert("ab", 1, "X"), ("aXb".to_string(), 2));
        // Into an empty note: the whole template.
        assert_eq!(insert("", 0, "---\ntags: a\n---\nBody"), ("---\ntags: a\n---\nBody".to_string(), 20));
        // Frontmatter added to a note without any.
        let (s, c) = insert("Hello\n", 6, "---\ntags: t\n---\nBody\n");
        assert_eq!(s, "---\ntags: t\n---\nHello\nBody\n");
        assert_eq!(&s[..c], "---\ntags: t\n---\nHello\nBody\n");
        // Merged: the note keeps its own values, gains missing keys.
        let note = "---\ntags: mine\n---\nText\n";
        let (s, _) = insert(note, note.len(), "---\ntags: theirs\nstatus: draft\nlist:\n  - a\n---\nMore\n");
        assert_eq!(s, "---\ntags: mine\nstatus: draft\nlist:\n  - a\n---\nText\nMore\n");
        // A cursor inside the note's frontmatter puts the body after it.
        let (s, _) = insert(note, 5, "---\nx: 1\n---\nB");
        assert_eq!(s, "---\ntags: mine\nx: 1\n---\nBText\n");
    }
}
