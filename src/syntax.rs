//! Syntax colors for fenced code blocks. A small tokenizer, not a parser: comments, strings,
//! numbers, keywords, types (capitalized names) and function calls, with keyword lists for the
//! languages notes use most. Unknown languages still get strings, numbers and comments.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

use crate::theme::Theme;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
    Type,
    Function,
}

struct Lang {
    keywords: &'static [&'static str],
    line_comment: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// `'` starts a string (not a Rust lifetime or a Lisp quote).
    single_quote: bool,
    backtick: bool,
}

const C_LIKE: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "default",
    "break",
    "continue",
    "return",
    "goto",
    "struct",
    "union",
    "enum",
    "typedef",
    "const",
    "static",
    "extern",
    "volatile",
    "sizeof",
    "void",
    "int",
    "char",
    "float",
    "double",
    "long",
    "short",
    "unsigned",
    "signed",
    "bool",
    "true",
    "false",
    "NULL",
    "nullptr",
    "class",
    "public",
    "private",
    "protected",
    "virtual",
    "override",
    "template",
    "typename",
    "namespace",
    "using",
    "new",
    "delete",
    "this",
    "throw",
    "try",
    "catch",
    "auto",
    "inline",
    "constexpr",
    "include",
    "define",
];

fn lang(name: &str) -> Lang {
    let c = |keywords| Lang { keywords, line_comment: &["//"], block_comment: Some(("/*", "*/")), single_quote: true, backtick: false };
    match name.to_ascii_lowercase().as_str() {
        "rust" | "rs" => Lang {
            keywords: &[
                "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl",
                "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
                "true", "type", "unsafe", "use", "where", "while", "Some", "None", "Ok", "Err",
            ],
            single_quote: false,
            ..c(&[])
        },
        "python" | "py" => Lang {
            keywords: &[
                "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "False", "finally",
                "for", "from", "global", "if", "import", "in", "is", "lambda", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True",
                "try", "while", "with", "yield", "self", "print",
            ],
            line_comment: &["#"],
            block_comment: None,
            single_quote: true,
            backtick: false,
        },
        "js" | "javascript" | "jsx" | "ts" | "typescript" | "tsx" | "mjs" => Lang {
            keywords: &[
                "async",
                "await",
                "break",
                "case",
                "catch",
                "class",
                "const",
                "continue",
                "debugger",
                "default",
                "delete",
                "do",
                "else",
                "export",
                "extends",
                "false",
                "finally",
                "for",
                "from",
                "function",
                "if",
                "import",
                "in",
                "instanceof",
                "let",
                "new",
                "null",
                "of",
                "return",
                "static",
                "super",
                "switch",
                "this",
                "throw",
                "true",
                "try",
                "typeof",
                "undefined",
                "var",
                "void",
                "while",
                "yield",
                "interface",
                "type",
                "enum",
                "implements",
                "private",
                "public",
                "readonly",
                "as",
            ],
            backtick: true,
            ..c(&[])
        },
        "go" | "golang" => Lang {
            keywords: &[
                "break",
                "case",
                "chan",
                "const",
                "continue",
                "default",
                "defer",
                "else",
                "fallthrough",
                "for",
                "func",
                "go",
                "goto",
                "if",
                "import",
                "interface",
                "map",
                "package",
                "range",
                "return",
                "select",
                "struct",
                "switch",
                "type",
                "var",
                "nil",
                "true",
                "false",
            ],
            backtick: true,
            ..c(&[])
        },
        "java" | "kotlin" | "kt" | "swift" | "cs" | "csharp" | "c#" | "scala" | "dart" => c(&[
            "abstract",
            "break",
            "case",
            "catch",
            "class",
            "const",
            "continue",
            "default",
            "do",
            "else",
            "enum",
            "extends",
            "final",
            "finally",
            "for",
            "fun",
            "func",
            "if",
            "implements",
            "import",
            "interface",
            "let",
            "new",
            "null",
            "nil",
            "override",
            "package",
            "private",
            "protected",
            "public",
            "return",
            "static",
            "struct",
            "super",
            "switch",
            "this",
            "self",
            "throw",
            "throws",
            "try",
            "val",
            "var",
            "void",
            "while",
            "true",
            "false",
            "using",
            "namespace",
            "int",
            "bool",
            "string",
            "async",
            "await",
            "guard",
            "when",
            "object",
            "data",
        ]),
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "objc" => c(C_LIKE),
        "sh" | "bash" | "zsh" | "shell" | "console" | "fish" => Lang {
            keywords: &[
                "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "in", "function", "return", "export",
                "local", "echo", "cd", "sudo", "exit", "set", "unset", "source", "alias",
            ],
            line_comment: &["#"],
            block_comment: None,
            single_quote: true,
            backtick: true,
        },
        "sql" | "postgres" | "mysql" | "sqlite" => Lang {
            keywords: &[
                "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "drop", "alter", "join", "left",
                "right", "inner", "outer", "on", "group", "by", "order", "having", "limit", "as", "and", "or", "not", "null", "is", "in", "primary",
                "key", "index", "distinct", "union", "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE",
                "TABLE", "DROP", "ALTER", "JOIN", "LEFT", "INNER", "ON", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "AS", "AND", "OR", "NOT", "NULL",
                "IS", "IN", "PRIMARY", "KEY", "DISTINCT", "UNION",
            ],
            line_comment: &["--"],
            block_comment: Some(("/*", "*/")),
            single_quote: true,
            backtick: false,
        },
        "lua" => Lang {
            keywords: &[
                "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local", "nil", "not", "or", "repeat",
                "return", "then", "true", "until", "while",
            ],
            line_comment: &["--"],
            block_comment: None,
            single_quote: true,
            backtick: false,
        },
        "ruby" | "rb" => Lang {
            keywords: &[
                "def",
                "end",
                "if",
                "elsif",
                "else",
                "unless",
                "while",
                "until",
                "for",
                "in",
                "do",
                "return",
                "class",
                "module",
                "self",
                "nil",
                "true",
                "false",
                "and",
                "or",
                "not",
                "yield",
                "begin",
                "rescue",
                "ensure",
                "require",
                "attr_accessor",
                "puts",
            ],
            line_comment: &["#"],
            block_comment: None,
            single_quote: true,
            backtick: false,
        },
        "php" => c(&[
            "function",
            "echo",
            "if",
            "else",
            "elseif",
            "foreach",
            "as",
            "for",
            "while",
            "return",
            "class",
            "public",
            "private",
            "protected",
            "static",
            "new",
            "null",
            "true",
            "false",
            "array",
            "namespace",
            "use",
        ]),
        "toml" | "yaml" | "yml" | "ini" | "conf" | "dockerfile" | "make" | "makefile" | "r" | "nix" | "elixir" | "ex" => Lang {
            keywords: &["true", "false", "null", "yes", "no", "on", "off", "FROM", "RUN", "COPY", "CMD", "ENV", "WORKDIR", "EXPOSE"],
            line_comment: &["#"],
            block_comment: None,
            single_quote: true,
            backtick: false,
        },
        "json" | "jsonc" | "json5" => Lang { keywords: &["true", "false", "null"], ..c(&[]) },
        "css" | "scss" | "less" => Lang { keywords: &["important", "inherit", "none", "auto"], single_quote: true, ..c(&[]) },
        "html" | "xml" | "svg" | "vue" => {
            Lang { keywords: &[], line_comment: &[], block_comment: Some(("<!--", "-->")), single_quote: true, backtick: false }
        }
        "haskell" | "hs" => Lang {
            keywords: &[
                "case", "class", "data", "deriving", "do", "else", "if", "import", "in", "instance", "let", "module", "newtype", "of", "then",
                "type", "where",
            ],
            line_comment: &["--"],
            block_comment: Some(("{-", "-}")),
            single_quote: false,
            backtick: false,
        },
        _ => Lang { keywords: &[], line_comment: &["//", "#"], block_comment: Some(("/*", "*/")), single_quote: false, backtick: false },
    }
}

/// Splits `code` into (byte range, kind) runs that cover it end to end.
pub fn tokens(code: &str, lang_name: &str) -> Vec<(std::ops::Range<usize>, Kind)> {
    let l = lang(lang_name);
    let b = code.as_bytes();
    let mut out: Vec<(std::ops::Range<usize>, Kind)> = Vec::new();
    let mut push = |r: std::ops::Range<usize>, k: Kind| {
        if r.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((last, lk)) if *lk == k && last.end == r.start => last.end = r.end,
            _ => out.push((r, k)),
        }
    };
    let mut i = 0;
    while i < b.len() {
        let rest = &code[i..];
        if let Some(lc) = l.line_comment.iter().find(|lc| rest.starts_with(**lc)) {
            // `#` only starts a comment at a word boundary (not in `a#b` or `#[derive]` in Rust, which has no # comments).
            let ok = !lc.starts_with('#') || i == 0 || b[i - 1].is_ascii_whitespace();
            if ok {
                let end = rest.find('\n').map_or(b.len(), |e| i + e);
                push(i..end, Kind::Comment);
                i = end;
                continue;
            }
        }
        if let Some((open, close)) = l.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..].find(close).map_or(b.len(), |e| i + open.len() + e + close.len());
            push(i..end, Kind::Comment);
            i = end;
            continue;
        }
        let c = b[i];
        if c == b'"' || (c == b'\'' && l.single_quote) || (c == b'`' && l.backtick) {
            let mut j = i + 1;
            while j < b.len() && b[j] != c {
                if b[j] == b'\\' {
                    j += 1;
                } else if b[j] == b'\n' && c != b'`' {
                    break;
                }
                j += 1;
            }
            let end = (j + 1).min(b.len());
            push(i..end, Kind::Str);
            i = end;
            continue;
        }
        // Rust char literals ('a', '\n'), but not lifetimes ('a).
        if c == b'\'' && !l.single_quote {
            let close = rest.char_indices().skip(1).take(4).find(|(_, ch)| *ch == '\'').map(|(k, _)| k);
            if let Some(k) = close.filter(|k| *k > 1 && (*k == 2 || rest.as_bytes()[1] == b'\\' || !rest[1..*k].is_ascii())) {
                push(i..i + k + 1, Kind::Str);
                i += k + 1;
                continue;
            }
        }
        if c.is_ascii_digit() && (i == 0 || !is_word(b[i - 1])) {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b'_') {
                // Stop at a range (1..2) or a method call on a number.
                if b[j] == b'.' && b.get(j + 1).is_none_or(|n| !n.is_ascii_digit()) {
                    break;
                }
                j += 1;
            }
            push(i..j, Kind::Number);
            i = j;
            continue;
        }
        if is_word(c) && !c.is_ascii_digit() {
            let mut j = i;
            while j < b.len() && is_word(b[j]) {
                j += 1;
            }
            let word = &code[i..j];
            let next = code[j..].trim_start_matches([' ', '\t']).as_bytes().first().copied();
            let kind = if l.keywords.contains(&word) {
                Kind::Keyword
            } else if next == Some(b'(') || (next == Some(b'!') && lang_name.eq_ignore_ascii_case("rust")) {
                Kind::Function
            } else if word.as_bytes()[0].is_ascii_uppercase() && word.len() > 1 {
                Kind::Type
            } else {
                Kind::Plain
            };
            push(i..j, kind);
            i = j;
            continue;
        }
        let len = rest.chars().next().map_or(1, char::len_utf8);
        push(i..i + len, Kind::Plain);
        i += len;
    }
    out
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80
}

pub fn color(kind: Kind, t: &Theme, plain: Color32) -> Color32 {
    match kind {
        Kind::Plain => plain,
        Kind::Keyword => t.syn_keyword,
        Kind::Str => t.syn_string,
        Kind::Comment => t.syn_comment,
        Kind::Number => t.syn_number,
        Kind::Type => t.syn_type,
        Kind::Function => t.syn_function,
    }
}

/// A code block's text laid out with syntax colors, wrapping at `width`.
pub fn job(code: &str, lang: &str, t: &Theme, font: FontId, plain: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = width;
    for (r, kind) in tokens(code, lang) {
        let fmt = TextFormat { font_id: font.clone(), color: color(kind, t, plain), italics: kind == Kind::Comment, ..Default::default() };
        job.append(&code[r], 0.0, fmt);
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(code: &str, lang: &str) -> Vec<(String, Kind)> {
        tokens(code, lang).into_iter().filter(|(_, k)| *k != Kind::Plain).map(|(r, k)| (code[r].to_string(), k)).collect()
    }

    #[test]
    fn rust_tokens() {
        let k = kinds("fn main<'a>() { let s = \"hi // no\"; // yes\n  Vec::new(1.5, 'x') }", "rust");
        assert_eq!(
            k,
            [
                ("fn".into(), Kind::Keyword),
                ("let".into(), Kind::Keyword),
                ("\"hi // no\"".into(), Kind::Str),
                ("// yes".into(), Kind::Comment),
                ("Vec".into(), Kind::Type),
                ("new".into(), Kind::Function),
                ("1.5".into(), Kind::Number),
                ("'x'".into(), Kind::Str),
            ]
        );
    }

    #[test]
    fn covers_the_whole_text_and_handles_unicode() {
        for (code, lang) in [("print('héllo') # ö\nx = 1", "python"), ("/* open", "c"), ("\"unterminated", "js"), ("é'", "rust")] {
            let toks = tokens(code, lang);
            let joined: String = toks.iter().map(|(r, _)| &code[r.clone()]).collect();
            assert_eq!(joined, code);
        }
        assert!(kinds("x = 1 # comment", "python").contains(&("# comment".into(), Kind::Comment)));
        assert!(kinds("SELECT * FROM t -- c", "sql").contains(&("-- c".into(), Kind::Comment)));
    }
}
