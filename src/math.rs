//! A small LaTeX math typesetter. It parses the common subset people write in notes and lays it
//! out TeX-style: display math as boxes (real fractions, roots, big operators, matrices and
//! stretchy delimiters), and inline math as styled text in the paragraph's galley.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Color32, FontFamily, FontId, Galley, Painter, Pos2, Rect, Stroke, pos2, vec2};

/// Set when a font with math italic letters was found; otherwise letters are slanted instead.
pub static HAS_MATH_FONT: AtomicBool = AtomicBool::new(false);

pub fn family() -> FontFamily {
    FontFamily::Name("math".into())
}

// ---------- syntax ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Class {
    Ord,
    /// Binary operator: + − × ·
    Bin,
    /// Relation: = < ≤ → ∈
    Rel,
    Open,
    Close,
    Punct,
    /// ∑ ∏ ∫ and friends. `limits` puts scripts above and below in display math.
    Big {
        limits: bool,
    },
    /// sin, log, lim: upright words.
    Func {
        limits: bool,
    },
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Atom(String, Class),
    /// Upright text: \text, \mathrm, \operatorname.
    Text(String),
    Group(Vec<Node>),
    Scripts {
        base: Box<Node>,
        sup: Option<Box<Node>>,
        sub: Option<Box<Node>>,
    },
    Frac {
        num: Box<Node>,
        den: Box<Node>,
        bar: bool,
    },
    Sqrt {
        index: Option<Box<Node>>,
        body: Box<Node>,
    },
    Space(f32),
    Accent {
        kind: Accent,
        body: Box<Node>,
    },
    Delimited {
        left: String,
        right: String,
        body: Vec<Node>,
    },
    /// Fixed-size delimiter from \big, \Big, \bigg, \Bigg: height in em.
    Sized(String, f32),
    Matrix {
        rows: Vec<Vec<Vec<Node>>>,
        left: String,
        right: String,
        align: CellAlign,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Accent {
    Hat,
    Bar,
    Vec,
    Dot,
    Ddot,
    Tilde,
    Under,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CellAlign {
    Center,
    /// cases: every column flush left.
    Left,
    /// aligned: columns alternate right, left, around the `&`.
    RightLeft,
}

#[derive(PartialEq)]
enum Stop {
    Eof,
    Brace,
    Right(String),
    End,
    Amp,
    Row,
}

struct Parser {
    s: Vec<char>,
    i: usize,
    /// How deep the parser has recursed (see `MAX_DEPTH`).
    depth: usize,
}

/// How deep nesting may go: groups, arguments and commands inside each other. The parser, the
/// layout and dropping the tree all recurse once per level, so without a limit a note with a few
/// thousand `{` in a row overflows the stack and the app aborts every time it shows the note.
/// Real formulas stay far below it (a `{` group counts twice).
const MAX_DEPTH: usize = 100;

pub fn parse(src: &str) -> Vec<Node> {
    parse_at(src, 0)
}

/// Parses `src` as if `depth` levels deep: `\sqrt[...]` parses its index on its own, and that
/// must count toward the limit too.
fn parse_at(src: &str, depth: usize) -> Vec<Node> {
    let mut p = Parser { s: src.chars().collect(), i: 0, depth };
    let mut out = Vec::new();
    loop {
        let (mut nodes, stop) = p.expr();
        out.append(&mut nodes);
        match stop {
            Stop::Eof => break,
            // Stray closers at the top level: show them rather than drop the rest.
            Stop::Brace => out.push(Node::Atom("}".into(), Class::Error)),
            Stop::Right(d) => out.push(Node::Atom(format!("\\right{d}"), Class::Error)),
            Stop::End => out.push(Node::Atom("\\end".into(), Class::Error)),
            Stop::Amp => out.push(Node::Space(1.0)),
            Stop::Row => out.push(Node::Space(1.0)),
        }
    }
    out
}

impl Parser {
    /// Enters one more level of nesting. Past `MAX_DEPTH` the rest of the input is skipped and
    /// an error is returned to show in its place.
    fn enter(&mut self) -> Option<Node> {
        self.depth += 1;
        if self.depth <= MAX_DEPTH {
            return None;
        }
        self.i = self.s.len();
        Some(Node::Atom("…too deeply nested".into(), Class::Error))
    }

    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    /// Reads `\name` (the backslash already consumed): letters, or one other character.
    fn command_name(&mut self) -> String {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.i += 1;
        }
        if self.i == start && self.peek().is_some() {
            self.i += 1;
        }
        self.s[start..self.i].iter().collect()
    }

    /// Text up to the matching `}` (after a `{` was read), braces balanced.
    fn raw_group(&mut self) -> String {
        let mut depth = 0;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            self.i += 1;
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => break,
                '}' => depth -= 1,
                _ => {}
            }
            out.push(c);
        }
        out
    }

    fn raw_arg(&mut self) -> String {
        self.skip_ws();
        match self.peek() {
            Some('{') => {
                self.i += 1;
                self.raw_group()
            }
            Some(c) => {
                self.i += 1;
                c.to_string()
            }
            None => String::new(),
        }
    }

    /// An optional `[...]` argument.
    fn opt_arg(&mut self) -> Option<String> {
        self.skip_ws();
        if self.peek() != Some('[') {
            return None;
        }
        self.i += 1;
        let start = self.i;
        while self.peek().is_some_and(|c| c != ']') {
            self.i += 1;
        }
        let s = self.s[start..self.i].iter().collect();
        self.i += 1;
        Some(s)
    }

    /// One argument: a `{group}` or a single item.
    fn arg(&mut self) -> Node {
        self.skip_ws();
        if self.peek() == Some('{') {
            self.i += 1;
            let (nodes, _) = self.expr();
            return group(nodes);
        }
        self.atom().unwrap_or(Node::Group(vec![]))
    }

    /// A delimiter after \left, \right or \big: one character or a command like \{ or \langle.
    fn delimiter(&mut self) -> String {
        self.skip_ws();
        match self.peek() {
            Some('\\') => {
                self.i += 1;
                let name = self.command_name();
                match symbol(&name) {
                    Some((s, _)) => s.to_string(),
                    None => name,
                }
            }
            Some(c) => {
                self.i += 1;
                if c == '.' { String::new() } else { c.to_string() }
            }
            None => String::new(),
        }
    }

    fn expr(&mut self) -> (Vec<Node>, Stop) {
        if let Some(err) = self.enter() {
            self.depth -= 1;
            return (vec![err], Stop::Eof);
        }
        let r = self.expr_inner();
        self.depth -= 1;
        r
    }

    fn expr_inner(&mut self) -> (Vec<Node>, Stop) {
        let mut out: Vec<Node> = Vec::new();
        loop {
            self.skip_ws();
            let Some(c) = self.peek() else { return (out, Stop::Eof) };
            match c {
                '}' => {
                    self.i += 1;
                    return (out, Stop::Brace);
                }
                '&' => {
                    self.i += 1;
                    return (out, Stop::Amp);
                }
                '^' | '_' => {
                    self.i += 1;
                    let arg = self.arg();
                    let base = out.pop().unwrap_or(Node::Group(vec![]));
                    let (base, mut sup, mut sub) = match base {
                        Node::Scripts { base, sup, sub } => (base, sup, sub),
                        b => (Box::new(b), None, None),
                    };
                    if c == '^' {
                        sup = Some(Box::new(arg));
                    } else {
                        sub = Some(Box::new(arg));
                    }
                    out.push(Node::Scripts { base, sup, sub });
                }
                '\'' => {
                    // Primes are superscripts: f' is f^{\prime}.
                    self.i += 1;
                    let base = out.pop().unwrap_or(Node::Group(vec![]));
                    out.push(Node::Scripts { base: Box::new(base), sup: Some(Box::new(Node::Atom("′".into(), Class::Ord))), sub: None });
                }
                '\\' => {
                    let save = self.i;
                    self.i += 1;
                    let name = self.command_name();
                    match name.as_str() {
                        "right" => {
                            let d = self.delimiter();
                            return (out, Stop::Right(d));
                        }
                        "end" => {
                            self.raw_arg();
                            return (out, Stop::End);
                        }
                        "\\" | "cr" => {
                            self.opt_arg();
                            return (out, Stop::Row);
                        }
                        "limits" | "nolimits" | "displaystyle" | "textstyle" | "scriptstyle" | "nonumber" | "notag" => {}
                        _ => {
                            self.i = save;
                            if let Some(n) = self.atom() {
                                out.push(n);
                            }
                        }
                    }
                }
                _ => {
                    if let Some(n) = self.atom() {
                        out.push(n);
                    }
                }
            }
        }
    }

    fn atom(&mut self) -> Option<Node> {
        if let Some(err) = self.enter() {
            self.depth -= 1;
            return Some(err);
        }
        let r = self.atom_inner();
        self.depth -= 1;
        r
    }

    fn atom_inner(&mut self) -> Option<Node> {
        self.skip_ws();
        let c = self.peek()?;
        self.i += 1;
        Some(match c {
            '{' => {
                let (nodes, _) = self.expr();
                group(nodes)
            }
            '\\' => return Some(self.command()),
            '0'..='9' | '.' => {
                // A run of digits is one number, so it isn't spaced apart.
                let mut s = c.to_string();
                while let Some(d) = self.peek().filter(|d| d.is_ascii_digit() || (*d == '.' && c != '.')) {
                    s.push(d);
                    self.i += 1;
                }
                Node::Atom(s, Class::Ord)
            }
            '+' | '*' => Node::Atom(if c == '*' { "∗" } else { "+" }.into(), Class::Bin),
            '-' => Node::Atom("−".into(), Class::Bin),
            '=' | '<' | '>' | ':' => Node::Atom(c.to_string(), Class::Rel),
            '(' | '[' => Node::Atom(c.to_string(), Class::Open),
            ')' | ']' => Node::Atom(c.to_string(), Class::Close),
            ',' | ';' => Node::Atom(c.to_string(), Class::Punct),
            '~' => Node::Space(0.33),
            '|' => Node::Atom("|".into(), Class::Ord),
            c => Node::Atom(c.to_string(), Class::Ord),
        })
    }

    fn command(&mut self) -> Node {
        let name = self.command_name();
        match name.as_str() {
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                let num = self.arg();
                let den = self.arg();
                Node::Frac { num: Box::new(num), den: Box::new(den), bar: true }
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = self.arg();
                let den = self.arg();
                let f = Node::Frac { num: Box::new(num), den: Box::new(den), bar: false };
                Node::Delimited { left: "(".into(), right: ")".into(), body: vec![f] }
            }
            "sqrt" => {
                let index = self.opt_arg().map(|s| Box::new(group(parse_at(&s, self.depth))));
                let body = self.arg();
                Node::Sqrt { index, body: Box::new(body) }
            }
            "text" | "textrm" | "textnormal" | "mbox" | "textit" | "textbf" | "texttt" => Node::Text(self.raw_arg()),
            "mathrm" | "operatorname" | "rm" => Node::Text(self.raw_arg()),
            "mathbf" | "boldsymbol" | "bm" | "mathbb" | "mathcal" | "mathscr" | "mathit" | "mathsf" | "mathtt" | "mathfrak" => {
                let inner = self.raw_arg();
                let map: fn(char) -> char = match name.as_str() {
                    "mathbf" | "boldsymbol" | "bm" => bold,
                    "mathbb" => double_struck,
                    "mathcal" | "mathscr" => script,
                    "mathit" => italic,
                    _ => |c| c,
                };
                if name == "mathbb" || name == "mathcal" || name == "mathscr" || name == "mathbf" || name == "bm" || name == "boldsymbol" {
                    Node::Atom(inner.chars().filter(|c| !c.is_whitespace()).map(map).collect(), Class::Ord)
                } else if name == "mathit" {
                    Node::Atom(inner.chars().map(map).collect(), Class::Ord)
                } else {
                    Node::Text(inner)
                }
            }
            "left" => {
                let left = self.delimiter();
                let (body, stop) = self.expr();
                let right = match stop {
                    Stop::Right(d) => d,
                    _ => String::new(),
                };
                Node::Delimited { left, right, body }
            }
            "big" | "bigl" | "bigr" | "bigm" => Node::Sized(self.delimiter(), 1.2),
            "Big" | "Bigl" | "Bigr" | "Bigm" => Node::Sized(self.delimiter(), 1.8),
            "bigg" | "biggl" | "biggr" | "biggm" => Node::Sized(self.delimiter(), 2.4),
            "Bigg" | "Biggl" | "Biggr" | "Biggm" => Node::Sized(self.delimiter(), 3.0),
            "hat" | "widehat" => self.accent(Accent::Hat),
            "bar" | "overline" => self.accent(Accent::Bar),
            "vec" | "overrightarrow" => self.accent(Accent::Vec),
            "dot" => self.accent(Accent::Dot),
            "ddot" => self.accent(Accent::Ddot),
            "tilde" | "widetilde" => self.accent(Accent::Tilde),
            "underline" => self.accent(Accent::Under),
            "begin" => self.environment(),
            "," | "thinspace" => Node::Space(3.0 / 18.0),
            ":" | ">" | "medspace" => Node::Space(4.0 / 18.0),
            ";" | "thickspace" => Node::Space(5.0 / 18.0),
            "!" => Node::Space(-3.0 / 18.0),
            " " => Node::Space(0.25),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "color" | "textcolor" => {
                // Colors aren't drawn: skip the color name and keep the content.
                self.raw_arg();
                Node::Group(vec![])
            }
            "pmod" => {
                let a = self.arg();
                Node::Group(vec![
                    Node::Space(0.5),
                    Node::Atom("(".into(), Class::Open),
                    Node::Text("mod".into()),
                    Node::Space(0.33),
                    a,
                    Node::Atom(")".into(), Class::Close),
                ])
            }
            "not" => {
                // \not= and \not\in: a slashed relation.
                let next = self.atom();
                match next {
                    Some(Node::Atom(s, _)) if s == "=" => Node::Atom("≠".into(), Class::Rel),
                    Some(Node::Atom(s, _)) if s == "∈" => Node::Atom("∉".into(), Class::Rel),
                    Some(Node::Atom(s, c)) => Node::Atom(format!("{s}\u{338}"), c),
                    _ => Node::Atom("/".into(), Class::Rel),
                }
            }
            _ => match symbol(&name) {
                Some((s, class)) => Node::Atom(s.to_string(), class),
                None => match function(&name) {
                    Some(limits) => Node::Atom(name, Class::Func { limits }),
                    None => Node::Atom(format!("\\{name}"), Class::Error),
                },
            },
        }
    }

    fn accent(&mut self, kind: Accent) -> Node {
        let body = self.arg();
        Node::Accent { kind, body: Box::new(body) }
    }

    fn environment(&mut self) -> Node {
        let env = self.raw_arg();
        if env == "array" {
            self.raw_arg();
        }
        let mut rows: Vec<Vec<Vec<Node>>> = vec![vec![]];
        loop {
            let (cell, stop) = self.expr();
            rows.last_mut().unwrap().push(cell);
            match stop {
                Stop::Amp => {}
                Stop::Row => rows.push(vec![]),
                _ => break,
            }
        }
        // A trailing \\ leaves an empty last row.
        if rows.len() > 1 && rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
            rows.pop();
        }
        let (l, r, align) = match env.trim_end_matches('*') {
            "pmatrix" => ("(", ")", CellAlign::Center),
            "bmatrix" => ("[", "]", CellAlign::Center),
            "Bmatrix" => ("{", "}", CellAlign::Center),
            "vmatrix" => ("|", "|", CellAlign::Center),
            "Vmatrix" => ("‖", "‖", CellAlign::Center),
            "cases" => ("{", "", CellAlign::Left),
            "aligned" | "align" | "split" | "gathered" | "gather" | "eqnarray" | "alignat" => ("", "", CellAlign::RightLeft),
            _ => ("", "", CellAlign::Center),
        };
        Node::Matrix { rows, left: l.into(), right: r.into(), align }
    }
}

fn group(mut nodes: Vec<Node>) -> Node {
    if nodes.len() == 1 { nodes.pop().unwrap() } else { Node::Group(nodes) }
}

/// Functions set upright; the flag says whether their scripts go above and below in display math.
fn function(name: &str) -> Option<bool> {
    Some(match name {
        "lim" | "limsup" | "liminf" | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "Pr" | "argmax" | "argmin" => true,
        "sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "sinh" | "cosh" | "tanh" | "coth" | "arcsin" | "arccos" | "arctan" | "log" | "ln" | "lg"
        | "exp" | "deg" | "dim" | "ker" | "hom" | "arg" | "mod" | "bmod" => false,
        _ => return None,
    })
}

fn symbol(name: &str) -> Option<(&'static str, Class)> {
    use Class::*;
    let big = Big { limits: true };
    let int = Big { limits: false };
    Some(match name {
        // Greek
        "alpha" => ("α", Ord),
        "beta" => ("β", Ord),
        "gamma" => ("γ", Ord),
        "delta" => ("δ", Ord),
        "epsilon" => ("ϵ", Ord),
        "varepsilon" => ("ε", Ord),
        "zeta" => ("ζ", Ord),
        "eta" => ("η", Ord),
        "theta" => ("θ", Ord),
        "vartheta" => ("ϑ", Ord),
        "iota" => ("ι", Ord),
        "kappa" => ("κ", Ord),
        "lambda" => ("λ", Ord),
        "mu" => ("μ", Ord),
        "nu" => ("ν", Ord),
        "xi" => ("ξ", Ord),
        "omicron" => ("ο", Ord),
        "pi" => ("π", Ord),
        "varpi" => ("ϖ", Ord),
        "rho" => ("ρ", Ord),
        "varrho" => ("ϱ", Ord),
        "sigma" => ("σ", Ord),
        "varsigma" => ("ς", Ord),
        "tau" => ("τ", Ord),
        "upsilon" => ("υ", Ord),
        "phi" => ("ϕ", Ord),
        "varphi" => ("φ", Ord),
        "chi" => ("χ", Ord),
        "psi" => ("ψ", Ord),
        "omega" => ("ω", Ord),
        "Gamma" => ("Γ", Ord),
        "Delta" => ("Δ", Ord),
        "Theta" => ("Θ", Ord),
        "Lambda" => ("Λ", Ord),
        "Xi" => ("Ξ", Ord),
        "Pi" => ("Π", Ord),
        "Sigma" => ("Σ", Ord),
        "Upsilon" => ("Υ", Ord),
        "Phi" => ("Φ", Ord),
        "Psi" => ("Ψ", Ord),
        "Omega" => ("Ω", Ord),
        // Big operators
        "sum" => ("∑", big),
        "prod" => ("∏", big),
        "coprod" => ("∐", big),
        "bigcup" => ("⋃", big),
        "bigcap" => ("⋂", big),
        "bigoplus" => ("⨁", big),
        "bigotimes" => ("⨂", big),
        "bigvee" => ("⋁", big),
        "bigwedge" => ("⋀", big),
        "int" => ("∫", int),
        "iint" => ("∬", int),
        "iiint" => ("∭", int),
        "oint" => ("∮", int),
        // Binary operators
        "pm" => ("±", Bin),
        "mp" => ("∓", Bin),
        "times" => ("×", Bin),
        "div" => ("÷", Bin),
        "cdot" => ("⋅", Bin),
        "ast" => ("∗", Bin),
        "star" => ("⋆", Bin),
        "circ" => ("∘", Bin),
        "bullet" => ("∙", Bin),
        "oplus" => ("⊕", Bin),
        "ominus" => ("⊖", Bin),
        "otimes" => ("⊗", Bin),
        "odot" => ("⊙", Bin),
        "cup" => ("∪", Bin),
        "cap" => ("∩", Bin),
        "setminus" => ("∖", Bin),
        "wedge" | "land" => ("∧", Bin),
        "vee" | "lor" => ("∨", Bin),
        // Relations
        "leq" | "le" => ("≤", Rel),
        "geq" | "ge" => ("≥", Rel),
        "neq" | "ne" => ("≠", Rel),
        "approx" => ("≈", Rel),
        "equiv" => ("≡", Rel),
        "sim" => ("∼", Rel),
        "simeq" => ("≃", Rel),
        "cong" => ("≅", Rel),
        "propto" => ("∝", Rel),
        "ll" => ("≪", Rel),
        "gg" => ("≫", Rel),
        "in" => ("∈", Rel),
        "notin" => ("∉", Rel),
        "ni" => ("∋", Rel),
        "subset" => ("⊂", Rel),
        "supset" => ("⊃", Rel),
        "subseteq" => ("⊆", Rel),
        "supseteq" => ("⊇", Rel),
        "mid" => ("∣", Rel),
        "parallel" => ("∥", Rel),
        "perp" => ("⊥", Rel),
        "to" | "rightarrow" => ("→", Rel),
        "leftarrow" | "gets" => ("←", Rel),
        "leftrightarrow" => ("↔", Rel),
        "Rightarrow" | "implies" => ("⇒", Rel),
        "Leftarrow" => ("⇐", Rel),
        "Leftrightarrow" | "iff" => ("⇔", Rel),
        "mapsto" => ("↦", Rel),
        "longrightarrow" => ("⟶", Rel),
        "longleftarrow" => ("⟵", Rel),
        "Longrightarrow" => ("⟹", Rel),
        "uparrow" => ("↑", Rel),
        "downarrow" => ("↓", Rel),
        "coloneqq" => ("≔", Rel),
        // Delimiters
        "{" | "lbrace" => ("{", Open),
        "}" | "rbrace" => ("}", Close),
        "langle" => ("⟨", Open),
        "rangle" => ("⟩", Close),
        "lfloor" => ("⌊", Open),
        "rfloor" => ("⌋", Close),
        "lceil" => ("⌈", Open),
        "rceil" => ("⌉", Close),
        "lvert" => ("|", Open),
        "rvert" => ("|", Close),
        "|" | "Vert" | "lVert" | "rVert" => ("‖", Ord),
        "vert" => ("|", Ord),
        // Other symbols
        "infty" => ("∞", Ord),
        "partial" => ("∂", Ord),
        "nabla" => ("∇", Ord),
        "forall" => ("∀", Ord),
        "exists" => ("∃", Ord),
        "nexists" => ("∄", Ord),
        "emptyset" | "varnothing" => ("∅", Ord),
        "neg" | "lnot" => ("¬", Ord),
        "angle" => ("∠", Ord),
        "triangle" => ("△", Ord),
        "hbar" => ("ℏ", Ord),
        "ell" => ("ℓ", Ord),
        "Re" => ("ℜ", Ord),
        "Im" => ("ℑ", Ord),
        "aleph" => ("ℵ", Ord),
        "prime" => ("′", Ord),
        "degree" => ("°", Ord),
        "ldots" | "dots" | "dotsc" => ("…", Ord),
        "cdots" | "dotsb" => ("⋯", Ord),
        "vdots" => ("⋮", Ord),
        "ddots" => ("⋱", Ord),
        "therefore" => ("∴", Rel),
        "because" => ("∵", Rel),
        "#" => ("#", Ord),
        "%" => ("%", Ord),
        "&" => ("&", Ord),
        "$" => ("$", Ord),
        "_" => ("_", Ord),
        _ => return None,
    })
}

// ---------- letter styles ----------

fn offset(c: char, from: char, base: u32) -> char {
    char::from_u32(base + (c as u32 - from as u32)).unwrap_or(c)
}

/// Mathematical italic, the way TeX sets variables.
pub fn italic(c: char) -> char {
    match c {
        'h' => 'ℎ',
        'a'..='z' => offset(c, 'a', 0x1D44E),
        'A'..='Z' => offset(c, 'A', 0x1D434),
        'α'..='ω' => offset(c, 'α', 0x1D6FC),
        'ϵ' => '𝜖',
        'ϑ' => '𝜗',
        'ϕ' => '𝜙',
        'ϱ' => '𝜚',
        'ϖ' => '𝜛',
        _ => c,
    }
}

fn bold(c: char) -> char {
    match c {
        'A'..='Z' => offset(c, 'A', 0x1D400),
        'a'..='z' => offset(c, 'a', 0x1D41A),
        '0'..='9' => offset(c, '0', 0x1D7CE),
        _ => c,
    }
}

fn double_struck(c: char) -> char {
    match c {
        'C' => 'ℂ',
        'H' => 'ℍ',
        'N' => 'ℕ',
        'P' => 'ℙ',
        'Q' => 'ℚ',
        'R' => 'ℝ',
        'Z' => 'ℤ',
        'A'..='Z' => offset(c, 'A', 0x1D538),
        'a'..='z' => offset(c, 'a', 0x1D552),
        '0'..='9' => offset(c, '0', 0x1D7D8),
        _ => c,
    }
}

fn script(c: char) -> char {
    match c {
        'B' => 'ℬ',
        'E' => 'ℰ',
        'F' => 'ℱ',
        'H' => 'ℋ',
        'I' => 'ℐ',
        'L' => 'ℒ',
        'M' => 'ℳ',
        'R' => 'ℛ',
        'e' => 'ℯ',
        'g' => 'ℊ',
        'o' => 'ℴ',
        'A'..='Z' => offset(c, 'A', 0x1D49C),
        'a'..='z' => offset(c, 'a', 0x1D4B6),
        _ => c,
    }
}

/// How an atom's text is drawn: variables in italic, everything else as written.
fn styled(s: &str, class: Class) -> (String, bool) {
    if class != Class::Ord || !s.chars().all(|c| c.is_alphabetic()) {
        return (s.to_string(), false);
    }
    // Upper-case Greek stays upright, as in TeX.
    let has_math = HAS_MATH_FONT.load(Ordering::Relaxed);
    let slant = |c: char| c.is_ascii_alphabetic() || ('α'..='ω').contains(&c) || "ϵϑϕϱϖ".contains(c);
    if has_math { (s.chars().map(italic).collect(), false) } else { (s.to_string(), s.chars().any(slant)) }
}

// ---------- layout ----------

enum Item {
    /// A galley and the y of its baseline inside it.
    Text(Arc<Galley>, f32),
    Rule(Rect),
    Line(Vec<Pos2>, f32),
}

/// A laid-out piece: width, height above and depth below the baseline, and what to draw,
/// positioned from the box's baseline-left corner.
#[derive(Default)]
pub struct MBox {
    pub w: f32,
    pub asc: f32,
    pub desc: f32,
    items: Vec<(Pos2, Item)>,
}

impl MBox {
    fn place(&mut self, other: MBox, at: Pos2) {
        for (p, it) in other.items {
            let it = match it {
                Item::Line(pts, w) => Item::Line(pts.into_iter().map(|q| q + at.to_vec2()).collect(), w),
                Item::Rule(r) => Item::Rule(r.translate(at.to_vec2())),
                t => t,
            };
            self.items.push((p + at.to_vec2(), it));
        }
    }

    fn append(&mut self, other: MBox, gap: f32) {
        let x = self.w + gap;
        self.asc = self.asc.max(other.asc);
        self.desc = self.desc.max(other.desc);
        self.w = x + other.w;
        self.place(other, pos2(x, 0.0));
    }

    pub fn paint(&self, p: &Painter, origin: Pos2, color: Color32) {
        for (at, it) in &self.items {
            match it {
                Item::Text(g, base) => {
                    p.galley(pos2(origin.x + at.x, origin.y + at.y - base), g.clone(), color);
                }
                Item::Rule(r) => {
                    p.rect_filled(r.translate(origin.to_vec2()), 0.0, color);
                }
                Item::Line(pts, w) => {
                    let pts: Vec<Pos2> = pts.iter().map(|q| *q + origin.to_vec2()).collect();
                    p.add(egui::Shape::line(pts, Stroke::new(*w, color)));
                }
            }
        }
    }
}

pub struct Layout<'a> {
    pub fonts: &'a mut dyn FnMut(LayoutJob) -> Arc<Galley>,
    pub color: Color32,
    pub error: Color32,
}

impl Layout<'_> {
    fn text(&mut self, s: &str, size: f32, family: FontFamily, slant: bool, color: Color32) -> MBox {
        let mut job = LayoutJob::default();
        job.append(s, 0.0, TextFormat { font_id: FontId::new(size, family), color, italics: slant, ..Default::default() });
        let g = (self.fonts)(job);
        let base = g.rows.first().and_then(|r| r.glyphs.first().map(|gl| r.pos.y + gl.pos.y)).unwrap_or(size * 0.8);
        let ink = g.mesh_bounds;
        let (asc, desc) = if ink.is_positive() { (base - ink.min.y, ink.max.y - base) } else { (size * 0.5, 0.0) };
        let w = g.size().x;
        MBox { w, asc: asc.max(0.0), desc: desc.max(0.0), items: vec![(Pos2::ZERO, Item::Text(g, base))] }
    }

    fn sym(&mut self, s: &str, class: Class, size: f32) -> MBox {
        let (s, slant) = styled(s, class);
        let color = if class == Class::Error { self.error } else { self.color };
        let family = if matches!(class, Class::Func { .. }) { FontFamily::Proportional } else { family() };
        self.text(&s, size, family, slant, color)
    }

    /// Lays out a list with TeX's spacing between atoms. `display` is the outermost display style.
    pub fn list(&mut self, nodes: &[Node], size: f32, display: bool, script: bool) -> MBox {
        let mut out = MBox::default();
        let mut prev: Option<Class> = None;
        for (i, n) in nodes.iter().enumerate() {
            let mut class = class_of(n);
            // A binary operator with nothing on its left is a sign: −x.
            if class == Some(Class::Bin) && matches!(prev, None | Some(Class::Bin | Class::Rel | Class::Open | Class::Punct | Class::Big { .. })) {
                class = Some(Class::Ord);
            }
            if class == Some(Class::Bin) && nodes.get(i + 1).is_none_or(|n| matches!(class_of(n), Some(Class::Rel | Class::Close | Class::Punct))) {
                class = Some(Class::Ord);
            }
            let gap = if script { 0.0 } else { spacing(prev, class) * size };
            let b = self.node(n, size, display, script);
            out.append(b, gap);
            if class.is_some() {
                prev = class;
            }
        }
        out
    }

    fn node(&mut self, n: &Node, size: f32, display: bool, script: bool) -> MBox {
        let small = (size * 0.72).max(7.0);
        match n {
            Node::Atom(s, Class::Big { .. }) => {
                let big = if display { size * 1.6 } else { size * 1.15 };
                let mut b = self.sym(s, Class::Ord, big);
                // Center it on the math axis.
                let axis = size * 0.25;
                let shift = (b.asc - b.desc) / 2.0 - axis;
                for (p, _) in &mut b.items {
                    p.y += shift;
                }
                b.asc -= shift;
                b.desc += shift;
                b
            }
            Node::Atom(s, class) => self.sym(s, *class, size),
            Node::Text(s) => self.text(s, size, FontFamily::Proportional, false, self.color),
            Node::Group(nodes) => self.list(nodes, size, display, script),
            Node::Space(em) => MBox { w: em * size, ..Default::default() },
            Node::Scripts { base, sup, sub } => {
                let limits = display && matches!(&**base, Node::Atom(_, Class::Big { limits: true } | Class::Func { limits: true }));
                let b = self.node(base, size, display, script);
                let sup = sup.as_ref().map(|s| self.node(s, small, false, true));
                let sub = sub.as_ref().map(|s| self.node(s, small, false, true));
                if limits {
                    let w = b.w.max(sup.as_ref().map_or(0.0, |s| s.w)).max(sub.as_ref().map_or(0.0, |s| s.w));
                    let gap = size * 0.15;
                    let mut out = MBox { w, asc: b.asc, desc: b.desc, items: vec![] };
                    if let Some(s) = sup {
                        let y = -(b.asc + gap + s.desc);
                        out.asc = b.asc + gap + s.desc + s.asc;
                        let sw = s.w;
                        out.place(s, pos2((w - sw) / 2.0, y));
                    }
                    if let Some(s) = sub {
                        let y = b.desc + gap + s.asc;
                        out.desc = b.desc + gap + s.asc + s.desc;
                        let sw = s.w;
                        out.place(s, pos2((w - sw) / 2.0, y));
                    }
                    let bw = b.w;
                    out.place(b, pos2((w - bw) / 2.0, 0.0));
                    return out;
                }
                let mut out = MBox { w: b.w, asc: b.asc, desc: b.desc, items: vec![] };
                let x = b.w + size * 0.04;
                let is_char = matches!(&**base, Node::Atom(..));
                out.place(b, Pos2::ZERO);
                let mut sup_y = 0.0;
                let mut w = x;
                if let Some(s) = &sup {
                    let rise = if is_char { size * 0.38 } else { (out.asc - small * 0.35).max(size * 0.38) };
                    sup_y = -rise;
                    out.asc = out.asc.max(rise + s.asc);
                    w = w.max(x + s.w);
                }
                let mut sub_y = 0.0;
                if let Some(s) = &sub {
                    let drop = if is_char { size * 0.2 } else { (out.desc + small * 0.2).max(size * 0.2) };
                    sub_y = drop.max(s.asc - size * 0.3);
                    // Keep a gap between a superscript and a subscript.
                    if let Some(sp) = &sup {
                        let gap = (sub_y - s.asc) - (sup_y + sp.desc);
                        if gap < size * 0.12 {
                            sub_y += size * 0.12 - gap;
                        }
                    }
                    out.desc = out.desc.max(sub_y + s.desc);
                    w = w.max(x + s.w);
                }
                if let Some(s) = sup {
                    out.place(s, pos2(x, sup_y));
                }
                if let Some(s) = sub {
                    out.place(s, pos2(x - if is_char { size * 0.04 } else { 0.0 }, sub_y));
                }
                out.w = w + size * 0.04;
                out
            }
            Node::Frac { num, den, bar } => {
                let inner = if display { size } else { small };
                let n = self.node(num, inner, false, script || !display);
                let d = self.node(den, inner, false, script || !display);
                let thick = (size * 0.055).max(1.0);
                let gap = size * 0.14;
                let pad = size * 0.12;
                let axis = size * 0.27;
                let w = n.w.max(d.w) + pad * 2.0;
                let mut out = MBox { w, ..Default::default() };
                let num_y = -(axis + thick / 2.0 + gap + n.desc);
                let den_y = -axis + thick / 2.0 + gap + d.asc;
                out.asc = -num_y + n.asc;
                out.desc = den_y + d.desc;
                let (nw, dw) = (n.w, d.w);
                out.place(n, pos2((w - nw) / 2.0, num_y));
                out.place(d, pos2((w - dw) / 2.0, den_y));
                if *bar {
                    let r = Rect::from_min_max(pos2(pad * 0.5, -axis - thick / 2.0), pos2(w - pad * 0.5, -axis + thick / 2.0));
                    out.items.push((Pos2::ZERO, Item::Rule(r)));
                }
                out
            }
            Node::Sqrt { index, body } => {
                let b = self.node(body, size, display, script);
                let thick = (size * 0.055).max(1.0);
                let gap = size * 0.12;
                let top = b.asc.max(size * 0.5) + gap + thick;
                let bottom = b.desc.max(size * 0.1);
                let sign_w = size * 0.55;
                let mut out = MBox { w: sign_w + b.w + size * 0.08, asc: top + thick, desc: bottom, items: vec![] };
                let pts = vec![
                    pos2(0.0, -top * 0.35),
                    pos2(sign_w * 0.25, -top * 0.45),
                    pos2(sign_w * 0.55, bottom),
                    pos2(sign_w, -top),
                    pos2(out.w, -top),
                ];
                out.items.push((Pos2::ZERO, Item::Line(pts, thick)));
                out.place(b, pos2(sign_w, 0.0));
                if let Some(ix) = index {
                    let i = self.node(ix, (size * 0.55).max(6.0), false, true);
                    let iw = i.w;
                    let y = -top * 0.45 - i.desc - size * 0.05;
                    out.asc = out.asc.max(-y + i.asc);
                    let shift = (iw - sign_w * 0.5).max(0.0);
                    // Make room on the left for a wide index.
                    let mut moved = MBox { w: out.w + shift, asc: out.asc, desc: out.desc, items: vec![] };
                    moved.place(out, pos2(shift, 0.0));
                    moved.place(i, pos2(shift + sign_w * 0.5 - iw, y));
                    return moved;
                }
                out
            }
            Node::Accent { kind, body } => {
                let b = self.node(body, size, display, script);
                let thick = (size * 0.05).max(1.0);
                let w = b.w;
                let y = -(b.asc.max(size * 0.45) + size * 0.12);
                let mut out = MBox { w, asc: b.asc, desc: b.desc, items: vec![] };
                let (x0, x1) = (w * 0.1, w * 0.9);
                let mid = w / 2.0;
                let h = size * 0.14;
                let lines: Vec<Vec<Pos2>> = match kind {
                    Accent::Bar => vec![vec![pos2(0.0, y), pos2(w, y)]],
                    Accent::Under => {
                        let uy = b.desc + size * 0.1;
                        out.desc = uy + thick;
                        vec![vec![pos2(0.0, uy), pos2(w, uy)]]
                    }
                    Accent::Vec => vec![vec![pos2(x0, y), pos2(x1, y)], vec![pos2(x1 - h, y - h * 0.7), pos2(x1, y), pos2(x1 - h, y + h * 0.7)]],
                    Accent::Hat => {
                        let hw = (w * 0.4).clamp(size * 0.18, size * 1.2);
                        vec![vec![pos2(mid - hw, y + h * 0.3), pos2(mid, y - h), pos2(mid + hw, y + h * 0.3)]]
                    }
                    Accent::Tilde => {
                        let hw = (w * 0.4).clamp(size * 0.2, size * 1.2);
                        let pts = (0..=12)
                            .map(|k| {
                                let t = k as f32 / 12.0;
                                pos2(mid - hw + 2.0 * hw * t, y - (t * std::f32::consts::TAU).sin() * h * 0.5)
                            })
                            .collect();
                        vec![pts]
                    }
                    Accent::Dot | Accent::Ddot => vec![],
                };
                for l in lines {
                    out.items.push((Pos2::ZERO, Item::Line(l, thick)));
                }
                if matches!(kind, Accent::Dot | Accent::Ddot) {
                    let r = size * 0.05;
                    let xs: &[f32] = if *kind == Accent::Dot { &[0.0] } else { &[-size * 0.12, size * 0.12] };
                    for dx in xs {
                        let c = pos2(mid + dx, y);
                        out.items.push((Pos2::ZERO, Item::Rule(Rect::from_center_size(c, vec2(r * 2.0, r * 2.0)))));
                    }
                }
                if *kind != Accent::Under {
                    out.asc = out.asc.max(-y + h + thick);
                }
                out.place(b, Pos2::ZERO);
                out
            }
            Node::Delimited { left, right, body } => {
                let b = self.list(body, size, display, script);
                let axis = size * 0.27;
                let half = (b.asc - axis).max(b.desc + axis).max(size * 0.5) + size * 0.08;
                let mut out = MBox::default();
                let l = self.delim(left, half, size);
                out.append(l, 0.0);
                out.append(b, size * 0.06);
                let r = self.delim(right, half, size);
                out.append(r, size * 0.06);
                out
            }
            Node::Sized(d, em) => self.delim(d, em * size / 2.0, size),
            Node::Matrix { rows, left, right, align } => {
                let cells: Vec<Vec<MBox>> = rows.iter().map(|r| r.iter().map(|c| self.list(c, size, false, script)).collect()).collect();
                let ncol = cells.iter().map(Vec::len).max().unwrap_or(0);
                let mut col_w = vec![0.0_f32; ncol];
                for r in &cells {
                    for (j, c) in r.iter().enumerate() {
                        col_w[j] = col_w[j].max(c.w);
                    }
                }
                let row_gap = size * 0.35;
                let col_gap = match align {
                    CellAlign::RightLeft => 0.0,
                    _ => size * 0.9,
                };
                let mut body = MBox::default();
                let mut y = 0.0_f32;
                let heights: Vec<(f32, f32)> = cells
                    .iter()
                    .map(|r| (r.iter().map(|c| c.asc).fold(size * 0.7, f32::max), r.iter().map(|c| c.desc).fold(size * 0.25, f32::max)))
                    .collect();
                let total_w: f32 = col_w.iter().sum::<f32>() + col_gap * ncol.saturating_sub(1) as f32;
                for (i, r) in cells.into_iter().enumerate() {
                    let asc = heights[i].0;
                    if i > 0 {
                        y += heights[i - 1].1 + row_gap + asc;
                    }
                    let mut x = 0.0;
                    for (j, c) in r.into_iter().enumerate() {
                        let cw = col_w[j];
                        let dx = match align {
                            CellAlign::Center => (cw - c.w) / 2.0,
                            CellAlign::Left => 0.0,
                            CellAlign::RightLeft if j % 2 == 0 => cw - c.w,
                            CellAlign::RightLeft => 0.0,
                        };
                        body.place(c, pos2(x + dx, y));
                        x += cw + col_gap;
                        // Space between pairs of aligned columns.
                        if *align == CellAlign::RightLeft && j % 2 == 1 {
                            x += size;
                        }
                    }
                }
                let first_asc = heights.first().map_or(0.0, |h| h.0);
                let last_desc = heights.last().map_or(0.0, |h| h.1);
                let height = y + first_asc + last_desc;
                // Center the block on the math axis.
                let shift = -(height / 2.0) + first_asc - size * 0.27;
                let extra = if *align == CellAlign::RightLeft { size * ((ncol.saturating_sub(1)) / 2) as f32 } else { 0.0 };
                let mut node = MBox { w: total_w + extra, asc: first_asc - shift, desc: height - first_asc + shift, items: vec![] };
                node.place(body, pos2(0.0, shift));
                if left.is_empty() && right.is_empty() {
                    return node;
                }
                let half = (node.asc - size * 0.27).max(node.desc + size * 0.27) + size * 0.1;
                let mut out = MBox::default();
                let l = self.delim(left, half, size);
                out.append(l, 0.0);
                out.append(node, size * 0.15);
                let r = self.delim(right, half, size);
                out.append(r, size * 0.15);
                out
            }
        }
    }

    /// A delimiter reaching `half` above and below the math axis. Small ones use the font;
    /// tall ones are drawn, since font glyphs can't stretch.
    fn delim(&mut self, d: &str, half: f32, size: f32) -> MBox {
        if d.is_empty() {
            return MBox { w: size * 0.05, ..Default::default() };
        }
        let axis = size * 0.27;
        if half <= size * 0.62 {
            let mut b = self.sym(d, Class::Open, size);
            b.w += size * 0.02;
            return b;
        }
        let thick = (size * 0.06).max(1.1);
        let top = -axis - half;
        let bot = -axis + half;
        let w = (size * 0.32 + half * 0.08).min(size * 0.6);
        let mut lines: Vec<Vec<Pos2>> = Vec::new();
        let curve = |x0: f32, bulge: f32| -> Vec<Pos2> {
            (0..=16)
                .map(|k| {
                    let t = k as f32 / 16.0;
                    let y = top + (bot - top) * t;
                    let s = (t * std::f32::consts::PI).sin();
                    pos2(x0 + bulge * s, y)
                })
                .collect()
        };
        match d {
            "(" => lines.push(curve(w * 0.85, -w * 0.6)),
            ")" => lines.push(curve(w * 0.15, w * 0.6)),
            "[" | "⌈" | "⌊" => {
                let x = w * 0.3;
                let mut l = vec![];
                if d != "⌊" {
                    l.push(pos2(w * 0.85, top));
                }
                l.extend([pos2(x, top), pos2(x, bot)]);
                if d != "⌈" {
                    l.push(pos2(w * 0.85, bot));
                }
                lines.push(l);
            }
            "]" | "⌉" | "⌋" => {
                let x = w * 0.7;
                let mut l = vec![];
                if d != "⌋" {
                    l.push(pos2(w * 0.15, top));
                }
                l.extend([pos2(x, top), pos2(x, bot)]);
                if d != "⌉" {
                    l.push(pos2(w * 0.15, bot));
                }
                lines.push(l);
            }
            "|" => lines.push(vec![pos2(w * 0.5, top), pos2(w * 0.5, bot)]),
            "‖" => {
                lines.push(vec![pos2(w * 0.35, top), pos2(w * 0.35, bot)]);
                lines.push(vec![pos2(w * 0.65, top), pos2(w * 0.65, bot)]);
            }
            "⟨" => lines.push(vec![pos2(w * 0.85, top), pos2(w * 0.2, -axis), pos2(w * 0.85, bot)]),
            "⟩" => lines.push(vec![pos2(w * 0.15, top), pos2(w * 0.8, -axis), pos2(w * 0.15, bot)]),
            "{" | "}" => {
                // A brace: two S-curves meeting at a point on the axis.
                let flip = if d == "{" { 1.0 } else { -1.0 };
                let cx = w * 0.5;
                let tip = cx - flip * w * 0.45;
                let arm = cx + flip * w * 0.35;
                let seg = |a: Pos2, b: Pos2, c: Pos2, d2: Pos2| -> Vec<Pos2> {
                    (0..=10)
                        .map(|k| {
                            let t = k as f32 / 10.0;
                            let u = 1.0 - t;
                            let p =
                                a.to_vec2() * u * u * u + b.to_vec2() * 3.0 * u * u * t + c.to_vec2() * 3.0 * u * t * t + d2.to_vec2() * t * t * t;
                            p.to_pos2()
                        })
                        .collect()
                };
                let m = -axis;
                let mut l = seg(pos2(arm, top), pos2(cx, top), pos2(cx, top), pos2(cx, top + (m - top) * 0.5));
                l.extend(seg(pos2(cx, top + (m - top) * 0.5), pos2(cx, m), pos2(cx, m), pos2(tip, m)));
                l.extend(seg(pos2(tip, m), pos2(cx, m), pos2(cx, m), pos2(cx, m + (bot - m) * 0.5)));
                l.extend(seg(pos2(cx, m + (bot - m) * 0.5), pos2(cx, bot), pos2(cx, bot), pos2(arm, bot)));
                lines.push(l);
            }
            _ => {
                let mut b = self.sym(d, Class::Open, size);
                b.w += size * 0.02;
                return b;
            }
        }
        MBox { w, asc: axis + half, desc: (half - axis).max(0.0), items: lines.into_iter().map(|l| (Pos2::ZERO, Item::Line(l, thick))).collect() }
    }
}

fn class_of(n: &Node) -> Option<Class> {
    match n {
        Node::Atom(_, c) => Some(*c),
        Node::Space(_) => None,
        Node::Scripts { base, .. } => class_of(base).or(Some(Class::Ord)),
        Node::Delimited { .. } => Some(Class::Ord),
        _ => Some(Class::Ord),
    }
}

/// Space between two atoms, in em, after TeX's table.
fn spacing(prev: Option<Class>, cur: Option<Class>) -> f32 {
    use Class::*;
    let (Some(a), Some(b)) = (prev, cur) else { return 0.0 };
    const THIN: f32 = 3.0 / 18.0;
    const MED: f32 = 4.0 / 18.0;
    const THICK: f32 = 5.0 / 18.0;
    match (a, b) {
        (Bin, _) | (_, Bin) => MED,
        (Rel, Rel) => 0.0,
        (Rel, _) | (_, Rel) => THICK,
        (Punct, _) => THIN,
        (Func { .. }, Ord | Func { .. } | Big { .. }) => THIN,
        (Ord | Close, Func { .. }) => THIN,
        (Big { .. }, Ord | Func { .. } | Big { .. } | Open) => THIN,
        (Ord | Close, Big { .. }) => THIN,
        _ => 0.0,
    }
}

// ---------- inline ----------

/// Appends inline math to a paragraph's layout job: italic variables, upright operators with
/// TeX spacing, and real superscripts and subscripts. Fractions become a/b and roots √(x).
pub fn append_inline(job: &mut LayoutJob, src: &str, size: f32, color: Color32, line_height: f32) {
    let nodes = parse(src);
    let mut w = InlineWriter { job, color, line_height, base: size };
    w.list(&nodes, size, Align::BOTTOM);
}

struct InlineWriter<'a> {
    job: &'a mut LayoutJob,
    color: Color32,
    line_height: f32,
    base: f32,
}

impl InlineWriter<'_> {
    fn push(&mut self, s: &str, size: f32, valign: Align, family: FontFamily, slant: bool, error: bool) {
        let color = if error { Color32::from_rgb(0xef, 0x44, 0x44) } else { self.color };
        let f = TextFormat {
            font_id: FontId::new(size, family),
            color,
            italics: slant,
            valign,
            // Scripts keep their own smaller line box, so valign can raise or lower them.
            line_height: (size >= self.base).then_some(self.line_height),
            ..Default::default()
        };
        self.job.append(s, 0.0, f);
    }

    fn space(&mut self, em: f32, size: f32) {
        if em <= 0.0 {
            return;
        }
        // A hair space in a 1pt font is nearly nothing; the letter spacing makes the gap.
        let f = TextFormat {
            font_id: FontId::proportional(1.0),
            line_height: Some(self.line_height),
            extra_letter_spacing: em * size,
            ..Default::default()
        };
        self.job.append("\u{200A}", 0.0, f);
    }

    fn list(&mut self, nodes: &[Node], size: f32, valign: Align) {
        let mut prev = None;
        let script = size < self.base;
        for (i, n) in nodes.iter().enumerate() {
            let mut class = class_of(n);
            if class == Some(Class::Bin) && matches!(prev, None | Some(Class::Bin | Class::Rel | Class::Open | Class::Punct)) {
                class = Some(Class::Ord);
            }
            if class == Some(Class::Bin) && nodes.get(i + 1).is_none() {
                class = Some(Class::Ord);
            }
            if !script {
                self.space(spacing(prev, class), size);
            }
            self.node(n, size, valign);
            if class.is_some() {
                prev = class;
            }
        }
    }

    fn node(&mut self, n: &Node, size: f32, valign: Align) {
        let small = (size * 0.72).max(7.0);
        match n {
            Node::Atom(s, class) => {
                let (s, slant) = styled(s, *class);
                let family = if matches!(class, Class::Func { .. }) { FontFamily::Proportional } else { family() };
                self.push(&s, size, valign, family, slant, *class == Class::Error);
            }
            Node::Text(s) => self.push(s, size, valign, FontFamily::Proportional, false, false),
            Node::Group(ns) => self.list(ns, size, valign),
            Node::Space(em) => self.space(*em, size),
            Node::Scripts { base, sup, sub } => {
                self.node(base, size, valign);
                if let Some(s) = sub {
                    self.node(s, small, Align::BOTTOM);
                }
                if let Some(s) = sup {
                    self.node(s, small, Align::TOP);
                }
            }
            Node::Frac { num, den, bar } => {
                let wrap = |n: &Node| !matches!(n, Node::Atom(..) | Node::Text(_));
                let (wn, wd) = (wrap(num), wrap(den));
                if !bar {
                    self.push("(", size, valign, family(), false, false);
                }
                if wn {
                    self.push("(", size, valign, family(), false, false);
                }
                self.node(num, size, valign);
                if wn {
                    self.push(")", size, valign, family(), false, false);
                }
                self.push(if *bar { "/" } else { " " }, size, valign, family(), false, false);
                if wd {
                    self.push("(", size, valign, family(), false, false);
                }
                self.node(den, size, valign);
                if wd {
                    self.push(")", size, valign, family(), false, false);
                }
                if !bar {
                    self.push(")", size, valign, family(), false, false);
                }
            }
            Node::Sqrt { index, body } => {
                if let Some(ix) = index {
                    self.node(ix, small, Align::TOP);
                }
                self.push("√", size, valign, family(), false, false);
                let simple = matches!(&**body, Node::Atom(..));
                if !simple {
                    self.push("(", size, valign, family(), false, false);
                }
                self.node(body, size, valign);
                if !simple {
                    self.push(")", size, valign, family(), false, false);
                }
            }
            Node::Accent { kind, body } => {
                self.node(body, size, valign);
                let mark = match kind {
                    Accent::Hat => "\u{302}",
                    Accent::Bar => "\u{305}",
                    Accent::Vec => "\u{20D7}",
                    Accent::Dot => "\u{307}",
                    Accent::Ddot => "\u{308}",
                    Accent::Tilde => "\u{303}",
                    Accent::Under => "\u{332}",
                };
                self.push(mark, size, valign, family(), false, false);
            }
            Node::Delimited { left, right, body } => {
                self.push(left, size, valign, family(), false, false);
                self.list(body, size, valign);
                self.push(right, size, valign, family(), false, false);
            }
            Node::Sized(d, _) => self.push(d, size, valign, family(), false, false),
            Node::Matrix { rows, left, right, .. } => {
                self.push(if left.is_empty() { "[" } else { left }, size, valign, family(), false, false);
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 {
                        self.push("; ", size, valign, family(), false, false);
                    }
                    for (j, c) in r.iter().enumerate() {
                        if j > 0 {
                            self.push(", ", size, valign, family(), false, false);
                        }
                        self.list(c, size, valign);
                    }
                }
                self.push(if right.is_empty() { "]" } else { right }, size, valign, family(), false, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_math() {
        let n = parse(r"\frac{a}{b} + x^2_i");
        assert!(matches!(n[0], Node::Frac { bar: true, .. }));
        assert!(matches!(n[1], Node::Atom(ref s, Class::Bin) if s == "+"));
        let Node::Scripts { base, sup, sub } = &n[2] else { panic!("{n:?}") };
        assert_eq!(**base, Node::Atom("x".into(), Class::Ord));
        assert_eq!(sup.as_deref(), Some(&Node::Atom("2".into(), Class::Ord)));
        assert_eq!(sub.as_deref(), Some(&Node::Atom("i".into(), Class::Ord)));

        let n = parse(r"\sum_{i=1}^{n} \alpha_i \leq \sqrt[3]{x}");
        let Node::Scripts { base, .. } = &n[0] else { panic!() };
        assert!(matches!(**base, Node::Atom(ref s, Class::Big { limits: true }) if s == "∑"));
        assert!(matches!(n[2], Node::Atom(ref s, Class::Rel) if s == "≤"));
        assert!(matches!(n[3], Node::Sqrt { index: Some(_), .. }));
    }

    #[test]
    fn delimiters_and_environments() {
        let n = parse(r"\left( \frac{1}{2} \right]");
        assert!(matches!(&n[0], Node::Delimited { left, right, .. } if left == "(" && right == "]"));
        let n = parse(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}");
        let Node::Matrix { rows, left, .. } = &n[0] else { panic!("{n:?}") };
        assert_eq!(left, "(");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].len(), 2);
        let n = parse(r"f(x) = \begin{cases} 1 & x > 0 \\ 0 & \text{otherwise} \end{cases}");
        assert!(n.iter().any(|x| matches!(x, Node::Matrix { align: CellAlign::Left, .. })));
    }

    #[test]
    fn unknown_commands_are_errors_not_panics() {
        let n = parse(r"\foo{x} } \right) \end{x} ^");
        assert!(matches!(&n[0], Node::Atom(s, Class::Error) if s == "\\foo"));
        // Truncated input doesn't panic.
        for s in [r"\frac{", r"\sqrt[", r"\left(", r"x^", r"\begin{pmatrix} a &", r"\", "{{{"] {
            let _ = parse(s);
        }
    }

    /// Deep nesting is cut off with an error instead of overflowing the stack. Runs on a
    /// thread with a small stack, so an unlimited parse would fail here first; the layout and
    /// the drop recurse over the tree too.
    #[test]
    fn deep_nesting_is_refused() {
        let inputs = [
            format!("{}x{}", "{".repeat(50_000), "}".repeat(50_000)),
            r"\frac{".repeat(20_000),
            r"\hat".repeat(50_000),
            format!("{}]x", r"\sqrt[".repeat(20_000)),
            r"\left(".repeat(20_000),
            r"\begin{pmatrix}".repeat(20_000),
            "x^{".repeat(20_000),
        ];
        std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(move || {
                for src in &inputs {
                    let n = parse(src);
                    let flat = format!("{n:?}");
                    assert!(flat.contains("too deeply nested"), "{}", &src[..20]);
                    let _ = measure(src, true);
                }
                // Ordinary nesting is untouched.
                let n = parse(r"\frac{\frac{\frac{a}{b}}{c}}{\sqrt[3]{x^{y^{z}}}}");
                assert!(!format!("{n:?}").contains("Error"), "{n:?}");
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn letter_styles() {
        assert_eq!(italic('x'), '𝑥');
        assert_eq!(italic('h'), 'ℎ');
        assert_eq!(italic('α'), '𝛼');
        assert_eq!(double_struck('R'), 'ℝ');
        assert_eq!(bold('v'), '𝐯');
        assert_eq!(script('L'), 'ℒ');
    }

    fn measure(src: &str, display: bool) -> (f32, f32, f32) {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        let mut out = (0.0, 0.0, 0.0);
        for _ in 0..2 {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                let b = ctx.fonts_mut(|f| {
                    let mut lay = |job| f.layout_job(job);
                    let mut l = Layout { fonts: &mut lay, color: Color32::WHITE, error: Color32::RED };
                    l.list(&parse(src), 16.0, display, false)
                });
                out = (b.w, b.asc, b.desc);
            })
            .drop_without_applying_deltas();
        }
        out
    }

    #[test]
    fn layout_is_sane() {
        let a = measure("a", true);
        let frac = measure(r"\frac{a}{b}", true);
        let sum = measure(r"\sum_{i=0}^{n}", true);
        let mat = measure(r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \\ 5 & 6 \end{pmatrix}", true);
        for (w, asc, desc) in [a, frac, sum, mat] {
            assert!(w.is_finite() && asc.is_finite() && desc.is_finite());
            assert!(w > 0.0);
        }
        // Stacked things are taller than one letter, above and below the baseline.
        assert!(frac.1 > a.1 && frac.2 > a.2, "{frac:?} vs {a:?}");
        assert!(sum.1 + sum.2 > 2.0 * (a.1 + a.2), "{sum:?}");
        assert!(mat.1 + mat.2 > 3.0 * 16.0 * 0.8, "{mat:?}");
        // Limits go beside the operator in inline style, so it's lower than in display.
        let inline = measure(r"\sum_{i=0}^{n}", false);
        assert!(inline.1 + inline.2 < sum.1 + sum.2);
        // Spacing: a + b is wider than ab.
        assert!(measure("a+b", true).0 > measure("ab", true).0 + measure("+", true).0);
    }
}
