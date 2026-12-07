//! Vim emulation for the note editor.
//!
//! The editor's text box still does the typing in insert mode; this module owns normal, visual,
//! replace and command-line modes. It works on char indices, matching egui's text cursors.
//!
//! What it does differently from the usual editor plugins:
//! - Without a vimrc it starts from settings suited to notes: `clipboard=unnamedplus`,
//!   `ignorecase smartcase`, `autoindent`, and `formatoptions+=ro`, which here makes Enter, `o`
//!   and `O` continue Markdown lists and quotes. Each is an ordinary option a vimrc can turn off.
//! - Text objects also understand Markdown's `*`, `_`, `~` and `=` (`ci*`, `da=`).
//! - `u` undoes one whole command or insert session, never a few keystrokes at a time.
//! - `.` repeats inserts and changes, including the text typed.
//! - Search and `:s` take Vim patterns (`\(`, `\|`, `\<`, `\{-}`, `\v`, `\c`).
//! - `gj`/`gk` follow wrapped lines; `j`/`k` follow real lines.
//! - Typing `jk` quickly in insert mode leaves it, without a vimrc.
//! - Macros (`q`, `@`) record what you type in insert mode too, and `@:` repeats the last `:` command.
//!
//! Mappings work as in Vim: `nnoremap`, `inoremap`, `xmap`, `omap`, `cmap`, `<leader>` and the
//! rest, from a vimrc ([`Vim::load_config`]) or typed as `:` commands. Typed keys wait in a
//! typeahead buffer while they could still become a longer mapping, up to `timeoutlen`.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::editing;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    Replace,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::Replace => "REPLACE",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Backspace,
    Delete,
    Tab,
    Ctrl(char),
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScrollTo {
    Center,
    Top,
    Bottom,
}

/// Things only the app can do.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Effect {
    Save,
    Quit,
    Open(String),
    /// Put this text on the system clipboard.
    Copy(String),
    /// Ask for the system clipboard; answer with [`Vim::clipboard_paste`].
    RequestPaste,
    Scroll(ScrollTo),
    /// `:source`: run this file as a vimrc. Empty means reload the vimrc.
    Source(String),
}

/// Layout facts the editor knows and the engine needs.
pub struct Env<'a> {
    /// Moves a char index by this many wrapped display rows.
    pub display_move: &'a dyn Fn(usize, i32) -> usize,
    /// Text rows that fit on screen, for Ctrl-D and friends.
    pub page_rows: usize,
}

#[derive(Clone, Default, Debug)]
struct Reg {
    text: String,
    linewise: bool,
}

struct Snap {
    text: String,
    cursor: usize,
}

#[derive(Clone, Debug)]
struct Change {
    keys: Vec<Key>,
    insert: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Motion {
    Left,
    Right,
    Down,
    Up,
    DisplayDown,
    DisplayUp,
    LineDownFirst,
    LineUpFirst,
    LineFirst,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    WordEndBack(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    LastNonBlank,
    Top,
    Bottom,
    ParaFwd,
    ParaBack,
    Find(char, char),
    RepeatFind(bool),
    MatchPair,
    SearchNext(bool),
    SearchWord(bool),
    Mark(char, bool),
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MKind {
    Exclusive,
    Inclusive,
    Linewise,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Delete,
    Change,
    Yank,
    Indent,
    Outdent,
    Lower,
    Upper,
    Toggle,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Target {
    Motion(Motion, Option<usize>),
    Object(bool, char),
    Lines,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Act {
    DelChar,
    DelCharBack,
    Subst,
    SubstLine,
    Replace(char),
    Join(bool),
    Tilde,
    Put(bool),
    OpenBelow,
    OpenAbove,
    Insert,
    Append,
    InsertFirst,
    AppendEnd,
    InsertLast,
    Undo,
    Redo,
    Repeat,
    DelEnd,
    ChangeEnd,
    YankEnd,
    Visual,
    VisualLine,
    Reselect,
    Cmdline(char),
    ReplaceMode,
    SetMark(char),
    Increment(bool),
    Scroll(ScrollTo),
    WriteQuit,
    Quit,
    Esc,
    VisualBlock,
    Record(char),
    StopRecord,
    Play(char),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Move(Motion),
    Op(Op, Target),
    Act(Act),
}

#[derive(Clone, Copy, Debug)]
struct Cmd {
    reg: Option<char>,
    count: Option<usize>,
    kind: Kind,
}

enum Parse<T> {
    More,
    Bad,
    Done(T, usize),
}

const MAX_UNDO: usize = 300;
/// How quickly `k` must follow `j` to count as an escape, like Vim's `timeoutlen`.
const JK_TIMEOUT: Duration = Duration::from_millis(1000);
/// Keys one batch of input may run, so a macro or mapping that calls itself can't hang the app.
const KEY_BUDGET: usize = 50_000;
/// Vim's default 'timeoutlen'.
const TIMEOUT_LEN: Duration = Duration::from_millis(1000);

/// A key waiting to run, and where it came from.
#[derive(Clone, Copy, Debug)]
struct Typed {
    key: Key,
    /// Mappings may apply to it (false for the result of a `noremap`).
    remap: bool,
    /// Typed by the user, so a recording macro stores it.
    user: bool,
    from_macro: bool,
}

#[derive(Clone, Debug)]
struct Mapping {
    lhs: Vec<Key>,
    rhs: Vec<Key>,
    noremap: bool,
    /// As written, for `:map` listings.
    lhs_text: String,
    rhs_text: String,
}

/// Vim options that change behaviour. The defaults are this app's, not stock Vim's: a vimrc
/// gets stock behaviour with `set clipboard= noignorecase nosmartcase noautoindent fo-=ro`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Opts {
    /// 'clipboard' has `unnamed` or `unnamedplus`: the unnamed register is the system clipboard.
    pub clipboard: bool,
    pub ignorecase: bool,
    pub smartcase: bool,
    pub autoindent: bool,
    /// 'formatoptions' `r`: Enter in insert mode continues lists and quotes.
    pub fo_r: bool,
    /// 'formatoptions' `o`: `o` and `O` continue lists and quotes.
    pub fo_o: bool,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { clipboard: true, ignorecase: true, smartcase: true, autoindent: true, fo_r: true, fo_o: true }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MapKind {
    Map,
    Noremap,
    Unmap,
    Clear,
}

pub struct Vim {
    pub mode: Mode,
    /// Char index of the cursor (the block cursor in normal mode).
    pub cursor: usize,
    /// The other end of a visual selection.
    pub anchor: usize,
    pending: Vec<Key>,
    /// An open command line: its leading ':' '/' or '?', and what is typed after it.
    pub cmdline: Option<(char, String)>,
    /// A one-line status, and whether it is an error.
    pub message: Option<(String, bool)>,
    pub effects: Vec<Effect>,
    regs: HashMap<char, Reg>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last_change: Option<Change>,
    /// Keys of the change that opened the current insert session, for `.`.
    insert_change: Option<Vec<Key>>,
    ins_from: usize,
    ins_len: usize,
    last_insert: usize,
    last_find: Option<(char, char)>,
    last_search: Option<(String, bool)>,
    want_col: Option<usize>,
    marks: HashMap<char, usize>,
    last_visual: Option<(Mode, usize, usize)>,
    /// A `p` waiting for the system clipboard: before?, count, replaces a visual selection?
    paste_wait: Option<(bool, usize, bool)>,
    replaying: bool,
    changed: bool,
    /// `jk` typed quickly in insert mode leaves it.
    pub jk_escape: bool,
    /// The options a vimrc can `set`.
    pub opts: Opts,
    /// When a `j` was last typed in insert mode.
    last_j: Option<Instant>,
    /// The register being recorded into, and the keys so far.
    recording: Option<(char, Vec<Key>)>,
    macros: HashMap<char, Vec<Key>>,
    last_macro: Option<char>,
    /// The key running now came from a macro.
    playing: usize,
    last_ex: Option<String>,
    /// Mappings by mode: n normal, x visual, o operator-pending, i insert, c command line.
    maps: HashMap<char, Vec<Mapping>>,
    leader: Vec<Key>,
    /// 'timeoutlen'; None for 'notimeout', which waits for more keys forever.
    timeout: Option<Duration>,
    typeahead: VecDeque<Typed>,
    /// When the oldest waiting key arrived.
    waiting_since: Option<Instant>,
}

impl Default for Vim {
    fn default() -> Self {
        Vim {
            mode: Mode::Normal,
            cursor: 0,
            anchor: 0,
            pending: Vec::new(),
            cmdline: None,
            message: None,
            effects: Vec::new(),
            regs: HashMap::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            last_change: None,
            insert_change: None,
            ins_from: 0,
            ins_len: 0,
            last_insert: 0,
            last_find: None,
            last_search: None,
            want_col: None,
            marks: HashMap::new(),
            last_visual: None,
            paste_wait: None,
            replaying: false,
            changed: false,
            jk_escape: true,
            opts: Opts::default(),
            last_j: None,
            recording: None,
            macros: HashMap::new(),
            last_macro: None,
            playing: 0,
            last_ex: None,
            maps: HashMap::new(),
            leader: vec![Key::Char('\\')],
            timeout: Some(TIMEOUT_LEN),
            typeahead: VecDeque::new(),
            waiting_since: None,
        }
    }
}

// ---------- text helpers (all on chars) ----------

fn cls(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn ls(t: &[char], i: usize) -> usize {
    let i = i.min(t.len());
    t[..i].iter().rposition(|&c| c == '\n').map_or(0, |p| p + 1)
}

fn le(t: &[char], i: usize) -> usize {
    let i = i.min(t.len());
    t[i..].iter().position(|&c| c == '\n').map_or(t.len(), |p| i + p)
}

fn line_no(t: &[char], i: usize) -> usize {
    t[..i.min(t.len())].iter().filter(|&&c| c == '\n').count()
}

fn line_count(t: &[char]) -> usize {
    line_no(t, t.len()) + 1
}

fn line_at(t: &[char], n: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let mut seen = 0;
    for (i, &c) in t.iter().enumerate() {
        if c == '\n' {
            seen += 1;
            if seen == n {
                return i + 1;
            }
        }
    }
    ls(t, t.len())
}

fn first_nb(t: &[char], start: usize) -> usize {
    let mut j = start;
    while j < t.len() && (t[j] == ' ' || t[j] == '\t') {
        j += 1;
    }
    j
}

fn is_blank_line(t: &[char], start: usize) -> bool {
    t[start..le(t, start)].iter().all(|c| c.is_whitespace())
}

/// Normal mode never rests on a line's newline, except on an empty line.
fn clamp_normal(t: &[char], i: usize) -> usize {
    let i = i.min(t.len());
    if (i == t.len() || t[i] == '\n') && i > ls(t, i) { i - 1 } else { i }
}

fn word_fwd(t: &[char], i: usize, big: bool) -> usize {
    let n = t.len();
    if i >= n {
        return n;
    }
    let c = cls(t[i], big);
    let mut j = i;
    if c != 0 {
        while j < n && cls(t[j], big) == c {
            j += 1;
        }
    }
    while j < n && cls(t[j], big) == 0 {
        // An empty line counts as a word.
        if t[j] == '\n' && j + 1 < n && t[j + 1] == '\n' {
            return j + 1;
        }
        j += 1;
    }
    j
}

fn word_end(t: &[char], i: usize, big: bool) -> usize {
    let n = t.len();
    let mut j = i + 1;
    while j < n && cls(t[j], big) == 0 {
        j += 1;
    }
    if j >= n {
        return n.saturating_sub(1);
    }
    let c = cls(t[j], big);
    while j + 1 < n && cls(t[j + 1], big) == c {
        j += 1;
    }
    j
}

fn word_back(t: &[char], i: usize, big: bool) -> usize {
    if i == 0 || t.is_empty() {
        return 0;
    }
    let mut j = i.min(t.len()) - 1;
    while j > 0 && cls(t[j], big) == 0 {
        if t[j] == '\n' && t[j - 1] == '\n' {
            return j;
        }
        j -= 1;
    }
    let c = cls(t[j], big);
    while j > 0 && cls(t[j - 1], big) == c {
        j -= 1;
    }
    j
}

fn word_end_back(t: &[char], i: usize, big: bool) -> usize {
    if i == 0 || t.is_empty() {
        return 0;
    }
    let mut j = i.min(t.len() - 1);
    let c0 = cls(t[j], big);
    if c0 != 0 {
        while j > 0 && cls(t[j], big) == c0 {
            j -= 1;
        }
        if cls(t[j], big) == c0 {
            return 0;
        }
    }
    while j > 0 && cls(t[j], big) == 0 {
        j -= 1;
    }
    j
}

/// Where `cw` stops: the end of the word under the cursor, then the ends of the next words.
fn change_word_end(t: &[char], c: usize, count: usize, big: bool) -> usize {
    let k = cls(t[c], big);
    let mut j = c;
    while j + 1 < t.len() && t[j + 1] != '\n' && cls(t[j + 1], big) == k {
        j += 1;
    }
    for _ in 1..count.max(1) {
        j = word_end(t, j, big);
    }
    j
}

fn pair_of(c: char) -> Option<(char, char)> {
    match c {
        '(' | ')' | 'b' => Some(('(', ')')),
        '[' | ']' => Some(('[', ']')),
        '{' | '}' | 'B' => Some(('{', '}')),
        '<' | '>' => Some(('<', '>')),
        _ => None,
    }
}

fn to_string(t: &[char]) -> String {
    t.iter().collect()
}

fn byte_of(s: &str, ci: usize) -> usize {
    s.char_indices().nth(ci).map_or(s.len(), |(b, _)| b)
}

fn char_of(s: &str, b: usize) -> usize {
    s[..b].chars().count()
}

/// Whether a Vim pattern has `\{c}`, skipping escaped backslashes.
fn has_flag(pat: &str, c: char) -> bool {
    let mut cs = pat.chars();
    while let Some(ch) = cs.next() {
        if ch == '\\' && cs.next() == Some(c) {
            return true;
        }
    }
    false
}

/// Whether a Vim pattern has an uppercase letter, for 'smartcase'. Letters after a backslash
/// (`\S`, `\W`) don't count.
fn has_upper(pat: &str) -> bool {
    let mut cs = pat.chars();
    while let Some(ch) = cs.next() {
        if ch == '\\' {
            cs.next();
        } else if ch.is_uppercase() {
            return true;
        }
    }
    false
}

impl Vim {
    pub fn reset(&mut self) {
        let regs = std::mem::take(&mut self.regs);
        let macros = std::mem::take(&mut self.macros);
        let last_search = self.last_search.take();
        let (last_macro, last_ex, jk_escape, opts) = (self.last_macro, self.last_ex.take(), self.jk_escape, self.opts);
        let (maps, leader, timeout) = (std::mem::take(&mut self.maps), std::mem::take(&mut self.leader), self.timeout);
        *self = Vim { regs, macros, last_search, last_macro, last_ex, jk_escape, opts, maps, leader, timeout, ..Vim::default() };
    }

    /// The register a macro is being recorded into.
    pub fn recording(&self) -> Option<char> {
        self.recording.as_ref().map(|r| r.0)
    }

    /// The editor typed this character itself in insert mode; remembered for `jk`.
    pub fn typed(&mut self, c: char) {
        self.last_j = (c == 'j').then(Instant::now);
    }

    /// Whether these typed characters would finish a `jk`, so vim should handle the frame's keys.
    pub fn jk_in(&self, chars: &[char]) -> bool {
        if !self.jk_escape || self.mode != Mode::Insert {
            return false;
        }
        let recent = self.last_j.is_some_and(|t| t.elapsed() < JK_TIMEOUT);
        chars.iter().enumerate().any(|(i, &c)| c == 'k' && (if i == 0 { recent } else { chars[i - 1] == 'j' }))
    }

    /// True when keys would do nothing special: normal mode with nothing half-typed.
    pub fn idle(&self) -> bool {
        self.mode == Mode::Normal && self.pending.is_empty() && self.cmdline.is_none()
    }

    /// A `p` is waiting for the system clipboard.
    pub fn paste_waiting(&self) -> bool {
        self.paste_wait.is_some()
    }

    /// What has been typed of an unfinished command, like `2d` or `"a`, and keys waiting
    /// to see whether they become a mapping.
    pub fn pending_text(&self) -> String {
        self.pending.iter().chain(self.typeahead.iter().map(|t| &t.key)).map(key_text).collect()
    }

    /// Whether an insert-mode mapping could use these keys, so the engine should take the
    /// frame's input from the text box.
    pub fn insert_maps(&self, keys: &[Key]) -> bool {
        self.mode == Mode::Insert
            && self.cmdline.is_none()
            && (!self.typeahead.is_empty() || self.maps.get(&'i').is_some_and(|l| l.iter().any(|m| keys.contains(&m.lhs[0]))))
    }

    /// How long until keys waiting on a possible mapping run as they are.
    pub fn wake_in(&self) -> Option<Duration> {
        let since = self.waiting_since?;
        Some(self.timeout?.saturating_sub(since.elapsed()))
    }

    /// Runs keys that waited longer than 'timeoutlen' for a mapping. Returns whether text changed.
    pub fn tick(&mut self, text: &mut String, env: &Env) -> bool {
        if self.typeahead.is_empty() || self.wake_in().is_none_or(|d| !d.is_zero()) {
            return false;
        }
        self.with_text(text, |v, t| v.run_typeahead(t, env, true))
    }

    /// How many mappings are defined.
    pub fn map_count(&self) -> usize {
        self.maps.values().map(Vec::len).sum()
    }

    /// The selected char range (end exclusive) in visual modes.
    pub fn visual_range(&self, text: &str) -> Option<(usize, usize)> {
        let t: Vec<char> = text.chars().collect();
        self.visual_bounds(&t)
    }

    fn visual_bounds(&self, t: &[char]) -> Option<(usize, usize)> {
        let (a, b) = (self.anchor.min(self.cursor), self.anchor.max(self.cursor));
        match self.mode {
            Mode::Visual => Some((a.min(t.len()), (b + 1).min(t.len()))),
            Mode::VisualLine => Some((ls(t, a), (le(t, b) + 1).min(t.len()))),
            _ => None,
        }
    }

    /// The mouse made a selection while in normal or visual mode.
    pub fn select(&mut self, anchor: usize, cursor: usize) {
        if self.mode != Mode::VisualLine {
            self.mode = Mode::Visual;
        }
        self.anchor = anchor;
        self.cursor = cursor;
    }

    /// The editor gave up insert mode on its own (it lost focus, or the note changed).
    pub fn force_normal(&mut self, text: &str) {
        if self.mode != Mode::Normal {
            let mut s = text.to_string();
            let env = Env { display_move: &|i, _| i, page_rows: 20 };
            self.feed(&[Key::Esc], &mut s, &env);
        }
    }

    /// Feeds keys. Returns true when the text changed.
    pub fn feed(&mut self, keys: &[Key], text: &mut String, env: &Env) -> bool {
        self.typeahead.extend(keys.iter().map(|&key| Typed { key, remap: true, user: true, from_macro: false }));
        self.with_text(text, |v, t| v.run_typeahead(t, env, false))
    }

    fn with_text(&mut self, text: &mut String, f: impl FnOnce(&mut Self, &mut Vec<char>)) -> bool {
        let mut t: Vec<char> = text.chars().collect();
        self.changed = false;
        self.cursor = self.cursor.min(t.len());
        f(self, &mut t);
        if self.mode == Mode::Normal {
            self.cursor = clamp_normal(&t, self.cursor);
        }
        if self.changed {
            *text = to_string(&t);
        }
        self.changed
    }

    /// The system clipboard's answer to [`Effect::RequestPaste`]; None when it had no text.
    pub fn clipboard_paste(&mut self, clip: Option<String>, text: &mut String) -> bool {
        let Some((before, count, visual)) = self.paste_wait.take() else { return false };
        // Strict: the clipboard's own register; otherwise the unnamed one, which mirrors it.
        let unnamed = self.regs.get(&if self.opts.clipboard { '"' } else { '+' }).cloned().unwrap_or_default();
        let reg = match clip {
            // Our own yank keeps its linewise flag, which the clipboard can't carry.
            Some(s) if s == unnamed.text => unnamed,
            Some(s) => Reg { linewise: s.ends_with('\n') && s.len() > 1, text: s },
            None => unnamed,
        };
        let mut t: Vec<char> = text.chars().collect();
        self.changed = false;
        if visual {
            self.put_over_selection(&mut t, &reg);
        } else {
            self.put(&mut t, &reg, before, count);
        }
        if self.changed {
            *text = to_string(&t);
        }
        self.changed
    }

    /// Runs waiting keys through the mappings, as Vim's typeahead does. Keys that could still
    /// become a longer mapping wait, unless `flush` (they timed out).
    fn run_typeahead(&mut self, t: &mut Vec<char>, env: &Env, flush: bool) {
        let mut budget = KEY_BUDGET;
        while let Some(&first) = self.typeahead.front() {
            if budget == 0 {
                self.typeahead.clear();
                self.message = Some(("Stopped a macro or mapping that kept going".into(), true));
                break;
            }
            budget -= 1;
            if first.remap
                && let Some(mode) = self.map_mode()
                && let Some(list) = self.maps.get(&mode).filter(|l| !l.is_empty())
            {
                let avail: Vec<Key> = self.typeahead.iter().take_while(|k| k.remap).map(|k| k.key).collect();
                let all = avail.len() == self.typeahead.len();
                let mut best: Option<&Mapping> = None;
                let mut longer = false;
                for m in list {
                    if m.lhs.len() <= avail.len() {
                        if avail[..m.lhs.len()] == m.lhs[..] && best.is_none_or(|b| b.lhs.len() < m.lhs.len()) {
                            best = Some(m);
                        }
                    } else if all && m.lhs[..avail.len()] == avail[..] {
                        longer = true;
                    }
                }
                if longer && !flush {
                    self.waiting_since.get_or_insert_with(Instant::now);
                    return;
                }
                if let Some(m) = best.cloned() {
                    let used: Vec<Typed> = self.typeahead.drain(..m.lhs.len()).collect();
                    let from_macro = used.iter().any(|k| k.from_macro);
                    for k in used.iter().filter(|k| k.user) {
                        self.record(k.key);
                    }
                    // A {rhs} that starts with its {lhs} doesn't map those keys again (`nmap x xa`).
                    let skip = if !m.noremap && m.rhs.starts_with(&m.lhs) { m.lhs.len() } else { 0 };
                    for (i, &key) in m.rhs.iter().enumerate().rev() {
                        self.typeahead.push_front(Typed { key, remap: !m.noremap && i >= skip, user: false, from_macro });
                    }
                    continue;
                }
            }
            self.typeahead.pop_front();
            if first.user {
                self.record(first.key);
            }
            self.playing = usize::from(first.from_macro);
            self.key(first.key, t, env);
        }
        self.playing = 0;
        self.waiting_since = None;
    }

    fn record(&mut self, k: Key) {
        if let Some((_, keys)) = &mut self.recording {
            keys.push(k);
        }
    }

    /// Which mappings apply to the next key; None while a command waits for a plain
    /// character, like the one after `f` or `r`, which Vim never maps.
    fn map_mode(&self) -> Option<char> {
        if self.cmdline.is_some() {
            return Some('c');
        }
        let visual = match self.mode {
            Mode::Insert | Mode::Replace => return Some('i'),
            Mode::Normal => false,
            Mode::Visual | Mode::VisualLine => true,
        };
        let mut p: &[Key] = &self.pending;
        if p.first() == Some(&Key::Char('"')) {
            p = p.get(2..)?;
        }
        p = &p[read_count(p, 0).1..];
        if p.is_empty() {
            return Some(if visual { 'x' } else { 'n' });
        }
        let op = match p {
            [Key::Char('d' | 'c' | 'y' | '<' | '>'), ..] if !visual => 1,
            [Key::Char('g'), Key::Char('~' | 'u' | 'U'), ..] if !visual => 2,
            _ => return None,
        };
        (read_count(p, op).1 == p.len()).then_some('o')
    }

    /// Runs a vimrc from scratch: mappings, the leader and 'timeoutlen' go back to their
    /// defaults first. `read` loads files for `source`. Returns a note for each line not used.
    pub fn load_config(&mut self, text: &str, read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
        self.maps.clear();
        self.leader = vec![Key::Char('\\')];
        self.timeout = Some(TIMEOUT_LEN);
        self.opts = Opts::default();
        self.typeahead.clear();
        self.source(text, read)
    }

    /// Runs vimrc lines on top of what is already set, like `:source`.
    pub fn source(&mut self, text: &str, read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
        let mut notes = Vec::new();
        self.source_lines(text, read, 0, "", &mut notes);
        notes
    }

    fn source_lines(&mut self, text: &str, read: &dyn Fn(&str) -> Option<String>, depth: usize, file: &str, notes: &mut Vec<String>) {
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches(':').trim_start();
            if line.is_empty() || line.starts_with('"') {
                continue;
            }
            let (cmd, bang, arg) = split_cmd(line);
            let res = if matches!(cmd, "so" | "source") {
                if depth >= 5 {
                    Err("files source each other too deeply".to_string())
                } else {
                    match read(arg) {
                        Some(sub) => {
                            self.source_lines(&sub, read, depth + 1, arg, notes);
                            Ok(())
                        }
                        None => Err(format!("can't read {arg}")),
                    }
                }
            } else {
                self.setting_cmd(cmd, bang, arg).unwrap_or_else(|| Err(format!("{cmd} isn't supported")))
            };
            if let Err(e) = res {
                let at = if file.is_empty() { String::new() } else { format!("{file} ") };
                notes.push(format!("{at}line {}: {e}", n + 1));
            }
        }
    }

    /// Runs a command that configures the engine: maps, `let mapleader`, `set`. None if `cmd`
    /// isn't one of those.
    fn setting_cmd(&mut self, cmd: &str, bang: bool, arg: &str) -> Option<Result<(), String>> {
        if let Some((modes, kind)) = map_cmd(cmd, bang) {
            return Some(self.map_command(modes, kind, arg));
        }
        Some(match cmd {
            "let" => self.let_cmd(arg),
            "se" | "set" => self.set_cmd(arg),
            _ => return None,
        })
    }

    fn map_command(&mut self, modes: &str, kind: MapKind, arg: &str) -> Result<(), String> {
        let mut arg = arg.trim_start();
        // Vim's special arguments; the ones that make no difference here are accepted.
        loop {
            let lower = arg.to_ascii_lowercase();
            let Some(tag) =
                ["<silent>", "<buffer>", "<nowait>", "<unique>", "<special>", "<script>", "<expr>"].into_iter().find(|t| lower.starts_with(t))
            else {
                break;
            };
            if tag == "<expr>" {
                return Err("<expr> mappings aren't supported".into());
            }
            arg = arg[tag.len()..].trim_start();
        }
        if kind == MapKind::Clear {
            for m in modes.chars() {
                self.maps.remove(&m);
            }
            return Ok(());
        }
        let (lhs_text, rhs_text) = arg.split_once(char::is_whitespace).map_or((arg, ""), |(a, b)| (a, b.trim_start()));
        let lhs = parse_notation(lhs_text, &self.leader);
        if kind == MapKind::Unmap {
            if lhs.is_empty() {
                return Err("give the keys to unmap".into());
            }
            let mut found = false;
            for m in modes.chars() {
                if let Some(list) = self.maps.get_mut(&m) {
                    let before = list.len();
                    list.retain(|x| x.lhs != lhs);
                    found |= list.len() != before;
                }
            }
            return if found { Ok(()) } else { Err(format!("no mapping for {lhs_text}")) };
        }
        if lhs.is_empty() || rhs_text.is_empty() {
            // `:nmap` lists, `:nmap x` lists mappings starting with x.
            let mut rows = Vec::new();
            for m in modes.chars() {
                for x in self.maps.get(&m).into_iter().flatten().filter(|x| x.lhs.starts_with(&lhs)) {
                    let star = if x.noremap { "*" } else { "" };
                    rows.push(format!("{m} {} {star}{}", x.lhs_text, x.rhs_text));
                }
            }
            self.message = Some((if rows.is_empty() { "No mappings".into() } else { rows.join("   ") }, false));
            return Ok(());
        }
        let rhs = parse_notation(rhs_text, &self.leader);
        for m in modes.chars() {
            let list = self.maps.entry(m).or_default();
            list.retain(|x| x.lhs != lhs);
            list.push(Mapping {
                lhs: lhs.clone(),
                rhs: rhs.clone(),
                noremap: kind == MapKind::Noremap,
                lhs_text: lhs_text.to_string(),
                rhs_text: rhs_text.to_string(),
            });
        }
        Ok(())
    }

    fn let_cmd(&mut self, arg: &str) -> Result<(), String> {
        let (name, value) = arg.split_once('=').ok_or("use let name = value")?;
        let name = name.trim().trim_start_matches("g:");
        let value = value.trim();
        let text = if let Some(v) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            // Double quotes: backslash escapes, and "\<Space>" style key names.
            let mut out = String::new();
            let mut cs = v.chars().peekable();
            while let Some(c) = cs.next() {
                if c != '\\' {
                    out.push(c);
                    continue;
                }
                match cs.next() {
                    Some('<') => {
                        let name: String = cs.by_ref().take_while(|&c| c != '>').collect();
                        out.push_str(&format!("<{name}>"));
                    }
                    Some('t') => out.push('\t'),
                    Some('n') => out.push('\n'),
                    Some(o) => out.push(o),
                    None => out.push('\\'),
                }
            }
            out
        } else if let Some(v) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
            v.replace("''", "'")
        } else {
            return Err("put the value in quotes".into());
        };
        match name {
            "mapleader" | "maplocalleader" => {
                // The leader is the keys themselves: <Leader> in it would mean the old leader.
                self.leader = parse_notation(&text, &[]);
                Ok(())
            }
            _ => Err(format!("let {name} isn't supported")),
        }
    }

    fn set_cmd(&mut self, arg: &str) -> Result<(), String> {
        // A `"` after a space starts a comment.
        let arg = arg.split(" \"").next().unwrap_or("");
        let mut bad = Vec::new();
        for opt in arg.split_whitespace() {
            let (name, val) = opt.split_once('=').map_or((opt, None), |(a, b)| (a, Some(b)));
            // `+=` and `-=` add or remove flags; only 'formatoptions' takes them here.
            let (name, how) = match name.strip_suffix('+').map(|n| (n, '+')).or_else(|| name.strip_suffix('-').map(|n| (n, '-'))) {
                Some((n, h)) => (n, h),
                None => (name, '='),
            };
            let on = !name.starts_with("no");
            match (name, val) {
                ("clipboard" | "cb", Some(v)) if how == '=' => self.opts.clipboard = v.split(',').any(|f| f == "unnamed" || f == "unnamedplus"),
                ("formatoptions" | "fo", Some(v)) => {
                    let (r, o) = (v.contains('r'), v.contains('o'));
                    match how {
                        '+' => {
                            self.opts.fo_r |= r;
                            self.opts.fo_o |= o;
                        }
                        '-' => {
                            self.opts.fo_r &= !r;
                            self.opts.fo_o &= !o;
                        }
                        _ => (self.opts.fo_r, self.opts.fo_o) = (r, o),
                    }
                }
                ("ignorecase" | "ic" | "noignorecase" | "noic", None) => self.opts.ignorecase = on,
                ("smartcase" | "scs" | "nosmartcase" | "noscs", None) => self.opts.smartcase = on,
                ("autoindent" | "ai" | "noautoindent" | "noai", None) => self.opts.autoindent = on,
                // Always true outside Vi; common at the top of vimrcs.
                ("nocompatible" | "nocp", None) => {}
                ("timeoutlen" | "tm", Some(v)) if how == '=' => match v.parse::<u64>() {
                    Ok(ms) => self.timeout = Some(Duration::from_millis(ms)),
                    Err(_) => bad.push(opt),
                },
                ("timeout" | "to", None) => {
                    self.timeout.get_or_insert(TIMEOUT_LEN);
                }
                ("notimeout" | "noto", None) => self.timeout = None,
                // Terminal key-code timing: nothing to do outside a terminal.
                ("ttimeout" | "nottimeout" | "ttimeoutlen" | "ttm", _) => {}
                _ => bad.push(opt),
            }
        }
        if bad.is_empty() { Ok(()) } else { Err(format!("set {} isn't supported", bad.join(" "))) }
    }

    fn key(&mut self, k: Key, t: &mut Vec<char>, env: &Env) {
        if self.cmdline.is_some() {
            self.cmdline_key(k, t);
            return;
        }
        match self.mode {
            Mode::Insert => self.insert_key(k, t),
            Mode::Replace => self.replace_key(k, t),
            Mode::Normal | Mode::Visual | Mode::VisualLine => {
                if k == Key::Esc && !self.pending.is_empty() {
                    self.pending.clear();
                    return;
                }
                self.pending.push(k);
                let visual = self.mode != Mode::Normal;
                match parse(&self.pending, visual, self.recording.is_some()) {
                    Parse::More => {}
                    Parse::Bad => self.pending.clear(),
                    Parse::Done(cmd, _) => {
                        let keys = std::mem::take(&mut self.pending);
                        self.message = None;
                        if visual {
                            self.exec_visual(cmd, t, env);
                        } else {
                            self.exec(cmd, &keys, t, env);
                        }
                    }
                }
            }
        }
    }

    // ---------- undo ----------

    fn checkpoint(&mut self, t: &[char]) {
        if self.replaying && !self.undo.is_empty() && self.mode == Mode::Insert {
            return;
        }
        self.undo.push(Snap { text: to_string(t), cursor: self.cursor });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Drops the last checkpoint if nothing changed since it was taken.
    fn drop_empty_checkpoint(&mut self, t: &[char]) {
        if let Some(s) = self.undo.last()
            && s.text.chars().eq(t.iter().copied())
        {
            self.undo.pop();
        }
    }

    fn restore(&mut self, t: &mut Vec<char>, from_undo: bool) {
        let (src, dst) = if from_undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(snap) = src.pop() else {
            self.message = Some((if from_undo { "Already at oldest change" } else { "Already at newest change" }.into(), false));
            return;
        };
        dst.push(Snap { text: to_string(t), cursor: self.cursor });
        *t = snap.text.chars().collect();
        self.cursor = snap.cursor.min(t.len());
        self.changed = true;
    }

    fn splice(&mut self, t: &mut Vec<char>, s: usize, e: usize, ins: &str) {
        let s = s.min(t.len());
        let e = e.clamp(s, t.len());
        t.splice(s..e, ins.chars());
        self.changed = true;
    }

    // ---------- registers ----------

    fn store(&mut self, reg: Option<char>, text: String, linewise: bool, yank: bool) {
        // There is one system clipboard, whichever name it goes by.
        let name = match reg.unwrap_or('"') {
            '*' => '+',
            n => n,
        };
        if name == '_' {
            return;
        }
        let r = Reg { text: text.clone(), linewise };
        if let Some(lower) = name.is_ascii_uppercase().then(|| name.to_ascii_lowercase()) {
            let e = self.regs.entry(lower).or_default();
            e.text.push_str(&text);
            e.linewise |= linewise;
            let merged = e.clone();
            self.regs.insert('"', merged);
            return;
        }
        if yank {
            self.regs.insert('0', r.clone());
        }
        self.regs.insert(name, r.clone());
        self.regs.insert('"', r);
        if self.clip_reg(name) {
            self.effects.push(Effect::Copy(text));
        }
    }

    /// Whether this register is the system clipboard: `+` and `*`, and the unnamed one with
    /// 'clipboard' set.
    fn clip_reg(&self, name: char) -> bool {
        matches!(name, '+' | '*') || (name == '"' && self.opts.clipboard)
    }

    /// Builds a search regex from a Vim pattern. `case` forces ignoring case (`:s///i`) or not;
    /// otherwise `\c`, `\C`, 'ignorecase' and 'smartcase' decide; `*` (`star`) skips smartcase.
    fn search_regex(&self, pat: &str, case: Option<bool>, star: bool) -> Option<Regex> {
        let ignore = case.unwrap_or_else(|| {
            if has_flag(pat, 'c') {
                true
            } else if has_flag(pat, 'C') {
                false
            } else {
                self.opts.ignorecase && !(self.opts.smartcase && !star && has_upper(pat))
            }
        });
        let flags = if ignore { "(?im)" } else { "(?m)" };
        Regex::new(&format!("{flags}{}", vim_pattern(pat)?)).ok()
    }

    // ---------- motions ----------

    fn vertical(&mut self, t: &[char], line: usize) -> usize {
        let start = line_at(t, line);
        let len = le(t, start) - start;
        let want = self.want_col.unwrap_or(0);
        start + want.min(len.saturating_sub(1)).min(len)
    }

    /// Where a motion lands, and how an operator treats the range. None when it can't move.
    fn motion(&mut self, t: &[char], m: Motion, count: Option<usize>, op: bool, env: &Env) -> Option<(usize, MKind)> {
        let c = self.cursor;
        let n = count.unwrap_or(1).max(1);
        let cur_line = line_no(t, c);
        let last_line = line_count(t) - 1;
        let col = c - ls(t, c);
        if !matches!(m, Motion::Up | Motion::Down | Motion::DisplayUp | Motion::DisplayDown) {
            self.want_col = None;
        }
        let keep_col = |s: &mut Self| {
            if s.want_col.is_none() {
                s.want_col = Some(col);
            }
        };
        let jump = |s: &mut Self| {
            s.marks.insert('\'', c);
        };
        Some(match m {
            Motion::Left => {
                let start = ls(t, c);
                if c == start {
                    return None;
                }
                (c.saturating_sub(n).max(start), MKind::Exclusive)
            }
            Motion::Right => {
                let end = le(t, c);
                // An operator may reach the newline; moving may not.
                let limit = if op || self.mode != Mode::Normal { end } else { end.saturating_sub(1).max(ls(t, c)) };
                if c >= limit {
                    return None;
                }
                ((c + n).min(limit), MKind::Exclusive)
            }
            Motion::Down | Motion::Up => {
                let target = if m == Motion::Down { (cur_line + n).min(last_line) } else { cur_line.saturating_sub(n) };
                if target == cur_line {
                    return None;
                }
                keep_col(self);
                (self.vertical(t, target), MKind::Linewise)
            }
            Motion::DisplayDown | Motion::DisplayUp => {
                let d = if m == Motion::DisplayDown { n as i32 } else { -(n as i32) };
                ((env.display_move)(c, d), MKind::Exclusive)
            }
            Motion::LineDownFirst | Motion::LineUpFirst | Motion::LineFirst => {
                let target = match m {
                    Motion::LineDownFirst => (cur_line + n).min(last_line),
                    Motion::LineUpFirst => cur_line.saturating_sub(n),
                    _ => (cur_line + n - 1).min(last_line),
                };
                if target == cur_line && m != Motion::LineFirst {
                    return None;
                }
                (first_nb(t, line_at(t, target)), MKind::Linewise)
            }
            Motion::WordFwd(big) => {
                let mut j = c;
                for _ in 0..n {
                    j = word_fwd(t, j, big);
                }
                // An operator stops at the end of the line, not at the start of the next one.
                if op && j > c && j == ls(t, j) && line_no(t, j) > line_no(t, c) {
                    j -= 1;
                }
                (j, MKind::Exclusive)
            }
            Motion::WordBack(big) => {
                let mut j = c;
                for _ in 0..n {
                    j = word_back(t, j, big);
                }
                (j, MKind::Exclusive)
            }
            Motion::WordEnd(big) => {
                let mut j = c;
                for _ in 0..n {
                    j = word_end(t, j, big);
                }
                (j, MKind::Inclusive)
            }
            Motion::WordEndBack(big) => {
                let mut j = c;
                for _ in 0..n {
                    j = word_end_back(t, j, big);
                }
                (j, MKind::Inclusive)
            }
            Motion::LineStart => (ls(t, c), MKind::Exclusive),
            Motion::FirstNonBlank => (first_nb(t, ls(t, c)), MKind::Exclusive),
            Motion::LineEnd => {
                let target = (cur_line + n - 1).min(last_line);
                self.want_col = Some(usize::MAX);
                let start = line_at(t, target);
                let e = le(t, start);
                if op { (e, MKind::Exclusive) } else { (e.saturating_sub(1).max(start), MKind::Inclusive) }
            }
            Motion::LastNonBlank => {
                let start = line_at(t, (cur_line + n - 1).min(last_line));
                let mut e = le(t, start);
                while e > start && t[e - 1].is_whitespace() {
                    e -= 1;
                }
                (e.saturating_sub(1).max(start), MKind::Inclusive)
            }
            Motion::Top | Motion::Bottom => {
                jump(self);
                let line = match (m, count) {
                    (_, Some(k)) => k.saturating_sub(1).min(last_line),
                    (Motion::Top, None) => 0,
                    _ => last_line,
                };
                (first_nb(t, line_at(t, line)), MKind::Linewise)
            }
            Motion::ParaFwd | Motion::ParaBack => {
                jump(self);
                let mut line = cur_line;
                for _ in 0..n {
                    if m == Motion::ParaFwd {
                        while line < last_line && is_blank_line(t, line_at(t, line)) {
                            line += 1;
                        }
                        while line < last_line && !is_blank_line(t, line_at(t, line)) {
                            line += 1;
                        }
                    } else {
                        while line > 0 && is_blank_line(t, line_at(t, line)) {
                            line -= 1;
                        }
                        while line > 0 && !is_blank_line(t, line_at(t, line)) {
                            line -= 1;
                        }
                    }
                }
                let start = line_at(t, line);
                let target = if m == Motion::ParaFwd && !is_blank_line(t, start) { t.len() } else { start };
                (target, MKind::Exclusive)
            }
            Motion::Find(kind, ch) => {
                self.last_find = Some((kind, ch));
                return self.find_from(t, kind, ch, n, false);
            }
            Motion::RepeatFind(reverse) => {
                let (kind, ch) = self.last_find?;
                let kind = if reverse {
                    match kind {
                        'f' => 'F',
                        'F' => 'f',
                        't' => 'T',
                        _ => 't',
                    }
                } else {
                    kind
                };
                // Repeating `t` from right before the target would not move; step over it.
                return self.find_from(t, kind, ch, n, true);
            }
            Motion::MatchPair => {
                jump(self);
                let end = le(t, c);
                let start = (c..end).find(|&i| "()[]{}".contains(t[i]))?;
                let (open, close) = pair_of(t[start])?;
                let fwd = t[start] == open;
                let mut depth = 0i32;
                let mut i = start as isize;
                loop {
                    if i < 0 || i as usize >= t.len() {
                        return None;
                    }
                    let ch = t[i as usize];
                    if ch == open {
                        depth += 1;
                    } else if ch == close {
                        depth -= 1;
                    }
                    if depth == 0 {
                        break;
                    }
                    i += if fwd { 1 } else { -1 };
                }
                (i as usize, MKind::Inclusive)
            }
            Motion::SearchNext(reverse) => {
                let (pat, fwd) = self.last_search.clone()?;
                jump(self);
                (self.search(t, &pat, fwd != reverse, n)?, MKind::Exclusive)
            }
            Motion::SearchWord(fwd) => {
                let (s, e) = self.word_object(t, c, false, false)?;
                let word = to_string(&t[s..e]);
                if word.trim().is_empty() {
                    return None;
                }
                let whole = word.chars().all(|ch| ch.is_alphanumeric() || ch == '_');
                // `*` follows 'ignorecase' but not 'smartcase', as in Vim.
                let case = if self.opts.ignorecase { r"\c" } else { r"\C" };
                let pat = if whole { format!(r"{case}\<{}\>", vim_escape(&word)) } else { format!("{case}{}", vim_escape(&word)) };
                self.last_search = Some((pat.clone(), fwd));
                jump(self);
                // Start from the word's start so `#` skips the word under the cursor.
                let from = if fwd { c } else { s };
                let saved = self.cursor;
                self.cursor = from;
                let r = self.search(t, &pat, fwd, n);
                self.cursor = saved;
                (r?, MKind::Exclusive)
            }
            Motion::Mark(name, exact) => {
                let p = (*self.marks.get(&name)?).min(t.len());
                jump(self);
                if exact { (p, MKind::Exclusive) } else { (first_nb(t, ls(t, p)), MKind::Linewise) }
            }
            Motion::HalfPageDown | Motion::HalfPageUp | Motion::PageDown | Motion::PageUp => {
                let rows = match m {
                    Motion::HalfPageDown | Motion::HalfPageUp => (env.page_rows / 2).max(1),
                    _ => env.page_rows.saturating_sub(2).max(1),
                } * n;
                let down = matches!(m, Motion::HalfPageDown | Motion::PageDown);
                let target = if down { (cur_line + rows).min(last_line) } else { cur_line.saturating_sub(rows) };
                keep_col(self);
                (self.vertical(t, target), MKind::Linewise)
            }
        })
    }

    fn find_from(&mut self, t: &[char], kind: char, ch: char, n: usize, repeat: bool) -> Option<(usize, MKind)> {
        let c = self.cursor;
        let (start, end) = (ls(t, c), le(t, c));
        let mut pos = c;
        for i in 0..n {
            let skip = repeat && i == 0 && matches!(kind, 't' | 'T');
            match kind {
                'f' | 't' => {
                    let from = pos + 1 + usize::from(skip);
                    pos = (from..end).find(|&j| t[j] == ch)?;
                }
                _ => {
                    let to = pos.saturating_sub(usize::from(skip));
                    pos = (start..to).rev().find(|&j| t[j] == ch)?;
                }
            }
        }
        Some(match kind {
            'f' => (pos, MKind::Inclusive),
            't' => (pos - 1, MKind::Inclusive),
            'F' => (pos, MKind::Exclusive),
            _ => (pos + 1, MKind::Exclusive),
        })
    }

    fn search(&mut self, t: &[char], pat: &str, fwd: bool, n: usize) -> Option<usize> {
        let Some(re) = self.search_regex(pat, None, false) else {
            self.message = Some((format!("Bad pattern: {pat}"), true));
            return None;
        };
        let s = to_string(t);
        let starts: Vec<usize> = re.find_iter(&s).map(|m| char_of(&s, m.start())).collect();
        if starts.is_empty() {
            self.message = Some((format!("Pattern not found: {pat}"), true));
            return None;
        }
        let mut pos = self.cursor;
        for _ in 0..n {
            let next = if fwd { starts.iter().find(|&&p| p > pos) } else { starts.iter().rev().find(|&&p| p < pos) };
            pos = match next {
                Some(&p) => p,
                None => {
                    self.message =
                        Some((if fwd { "Search hit bottom, continuing at top" } else { "Search hit top, continuing at bottom" }.into(), false));
                    if fwd { starts[0] } else { *starts.last().unwrap() }
                }
            };
        }
        Some(pos)
    }

    // ---------- text objects ----------

    fn word_object(&self, t: &[char], c: usize, around: bool, big: bool) -> Option<(usize, usize)> {
        if t.is_empty() || c >= t.len() || t[c] == '\n' {
            return None;
        }
        let k = cls(t[c], big);
        let (start, end) = (ls(t, c), le(t, c));
        let mut s = c;
        while s > start && cls(t[s - 1], big) == k {
            s -= 1;
        }
        let mut e = c + 1;
        while e < end && cls(t[e], big) == k {
            e += 1;
        }
        if around {
            let e2 = (e..end).find(|&j| !t[j].is_whitespace() || t[j] == '\n').unwrap_or(end);
            if e2 > e && k != 0 {
                e = e2;
            } else {
                while s > start && t[s - 1].is_whitespace() {
                    s -= 1;
                }
            }
        }
        Some((s, e))
    }

    fn object(&self, t: &[char], around: bool, ch: char) -> Option<(usize, usize, bool)> {
        let c = self.cursor;
        match ch {
            'w' | 'W' => self.word_object(t, c, around, ch == 'W').map(|(s, e)| (s, e, false)),
            'p' => {
                let blank = is_blank_line(t, ls(t, c));
                let mut first = line_no(t, c);
                let last_line = line_count(t) - 1;
                while first > 0 && is_blank_line(t, line_at(t, first - 1)) == blank {
                    first -= 1;
                }
                let mut last = line_no(t, c);
                while last < last_line && is_blank_line(t, line_at(t, last + 1)) == blank {
                    last += 1;
                }
                if around {
                    while last < last_line && is_blank_line(t, line_at(t, last + 1)) != blank {
                        last += 1;
                    }
                }
                let s = line_at(t, first);
                let e = le(t, line_at(t, last));
                Some((s, e, true))
            }
            '"' | '\'' | '`' | '*' | '_' | '~' | '=' => {
                let (start, end) = (ls(t, c), le(t, c));
                let qs: Vec<usize> = (start..end).filter(|&j| t[j] == ch && (j == start || t[j - 1] != '\\')).collect();
                // Doubled markers like ** and == pair up as one.
                let mut pairs = Vec::new();
                let mut i = 0;
                let width = if matches!(ch, '*' | '_' | '~' | '=') && qs.windows(2).any(|w| w[1] == w[0] + 1) { 2 } else { 1 };
                let mut opens = Vec::new();
                while i < qs.len() {
                    if width == 2 && i + 1 < qs.len() && qs[i + 1] == qs[i] + 1 {
                        opens.push((qs[i], qs[i] + 2));
                        i += 2;
                    } else {
                        opens.push((qs[i], qs[i] + 1));
                        i += 1;
                    }
                }
                for p in opens.chunks(2) {
                    if p.len() == 2 {
                        pairs.push((p[0], p[1]));
                    }
                }
                let ((os, oe), (cs, ce)) =
                    *pairs.iter().find(|((os, _), (_, ce))| *os <= c && c < *ce).or_else(|| pairs.iter().find(|((os, _), _)| *os > c))?;
                if around {
                    let mut e = ce;
                    while e < end && (t[e] == ' ' || t[e] == '\t') {
                        e += 1;
                    }
                    Some((os, e, false))
                } else {
                    Some((oe, cs, false))
                }
            }
            _ => {
                let (open, close) = pair_of(ch)?;
                let mut depth = 0;
                let mut o = None;
                let mut i = c as isize;
                // The cursor on the closing bracket counts as inside.
                if c < t.len() && t[c] == close {
                    i -= 1;
                    let mut d = 1;
                    while i >= 0 {
                        let ch = t[i as usize];
                        if ch == close {
                            d += 1;
                        } else if ch == open {
                            d -= 1;
                            if d == 0 {
                                o = Some(i as usize);
                                break;
                            }
                        }
                        i -= 1;
                    }
                } else {
                    // The cursor can sit past the last char (always, in an empty note).
                    i = i.min(t.len() as isize - 1);
                    while i >= 0 {
                        let ch = t[i as usize];
                        if ch == close && (i as usize) != c {
                            depth += 1;
                        } else if ch == open {
                            if depth == 0 {
                                o = Some(i as usize);
                                break;
                            }
                            depth -= 1;
                        }
                        i -= 1;
                    }
                }
                let o = o?;
                let mut d = 0;
                let mut cpos = None;
                for (j, &ch) in t.iter().enumerate().skip(o) {
                    if ch == open {
                        d += 1;
                    } else if ch == close {
                        d -= 1;
                        if d == 0 {
                            cpos = Some(j);
                            break;
                        }
                    }
                }
                let cl = cpos?;
                if around {
                    Some((o, cl + 1, false))
                } else {
                    let mut s = o + 1;
                    if s < cl && t[s] == '\n' {
                        s += 1;
                    }
                    let mut e = cl;
                    if e > s && t[ls(t, e)..e].iter().all(|c| *c == ' ' || *c == '\t') && ls(t, e) > s {
                        e = ls(t, e);
                    }
                    Some((s, e, false))
                }
            }
        }
    }

    // ---------- operators ----------

    /// Grows a range to whole lines, newline included.
    fn line_range(t: &[char], s: usize, e: usize) -> (usize, usize) {
        let s = ls(t, s);
        let e = le(t, e.max(s));
        (s, (e + 1).min(t.len()))
    }

    fn apply_op(&mut self, op: Op, reg: Option<char>, t: &mut Vec<char>, s: usize, e: usize, linewise: bool) {
        let (s, e) = if linewise { Self::line_range(t, s, e.saturating_sub(1).max(s)) } else { (s, e.min(t.len())) };
        // After a final newline the editor shows an empty last line: it can be yanked and
        // deleted like any other (deleting takes the newline before it).
        let last_empty = linewise && s == e && s == t.len() && s > 0 && matches!(op, Op::Delete | Op::Yank);
        if s >= e && !last_empty && op != Op::Change {
            return;
        }
        let mut text = to_string(&t[s..e]);
        if linewise && !text.ends_with('\n') {
            text.push('\n');
        }
        match op {
            Op::Yank => {
                self.store(reg, text, linewise, true);
                if !linewise || line_no(t, self.cursor) != line_no(t, s) {
                    self.cursor = s;
                }
            }
            Op::Delete => {
                self.checkpoint(t);
                self.store(reg, text, linewise, false);
                let (mut ds, de) = (s, e);
                // Deleting the last lines takes the newline before them instead.
                if linewise && de == t.len() && !t[s..e].ends_with(&['\n']) && ds > 0 {
                    ds -= 1;
                }
                self.splice(t, ds, de, "");
                self.cursor = if linewise { first_nb(t, ls(t, ds.min(t.len()))) } else { ds };
            }
            Op::Change => {
                self.checkpoint(t);
                self.store(reg, text, linewise, false);
                if linewise {
                    let indent: String = t[s..first_nb(t, s)].iter().collect();
                    let end = if t[s..e].ends_with(&['\n']) { e - 1 } else { e };
                    self.splice(t, s, end, &indent);
                    self.cursor = s + indent.chars().count();
                } else {
                    self.splice(t, s, e, "");
                    self.cursor = s;
                }
                self.begin_insert(t);
            }
            Op::Indent | Op::Outdent => {
                self.checkpoint(t);
                let str = to_string(t);
                let (bs, be) = (byte_of(&str, s), byte_of(&str, e.saturating_sub(1).max(s)));
                let (out, _, _) = editing::indent_lines(&str, bs, be, op == Op::Outdent);
                *t = out.chars().collect();
                self.changed = true;
                self.cursor = first_nb(t, ls(t, s.min(t.len())));
            }
            Op::Lower | Op::Upper | Op::Toggle => {
                self.checkpoint(t);
                let mapped: String = t[s..e]
                    .iter()
                    .map(|&c| match op {
                        Op::Lower => c.to_lowercase().next().unwrap_or(c),
                        Op::Upper => c.to_uppercase().next().unwrap_or(c),
                        _ if c.is_lowercase() => c.to_uppercase().next().unwrap_or(c),
                        _ => c.to_lowercase().next().unwrap_or(c),
                    })
                    .collect();
                self.splice(t, s, e, &mapped);
                self.cursor = s;
            }
        }
    }

    fn begin_insert(&mut self, t: &[char]) {
        self.mode = Mode::Insert;
        self.ins_from = self.cursor;
        self.ins_len = t.len();
    }

    fn leave_insert(&mut self, t: &mut [char]) {
        let grew = t.len() as isize - self.ins_len as isize;
        let typed =
            (self.cursor >= self.ins_from && grew == (self.cursor - self.ins_from) as isize).then(|| to_string(&t[self.ins_from..self.cursor]));
        if let Some(keys) = self.insert_change.take()
            && !self.replaying
        {
            self.last_change = Some(Change { keys, insert: typed });
        }
        self.last_insert = self.cursor;
        self.drop_empty_checkpoint(t);
        self.mode = Mode::Normal;
        if self.cursor > ls(t, self.cursor) {
            self.cursor -= 1;
        }
    }

    /// Typing in insert mode. The editor's text box normally does this; the engine only types
    /// keys that arrive in the same frame as a mode change, so none are lost or misread.
    fn insert_key(&mut self, k: Key, t: &mut Vec<char>) {
        let c = self.cursor.min(t.len());
        match k {
            Key::Esc | Key::Ctrl('[') | Key::Ctrl('c') => self.leave_insert(t),
            Key::Char('k')
                if self.jk_escape && self.playing == 0 && c > 0 && t[c - 1] == 'j' && self.last_j.is_some_and(|at| at.elapsed() < JK_TIMEOUT) =>
            {
                self.splice(t, c - 1, c, "");
                self.cursor = c - 1;
                self.last_j = None;
                // A macro stores this as Esc, so playing it back doesn't depend on typing speed.
                if let Some((_, keys)) = &mut self.recording {
                    keys.pop();
                    if keys.last() == Some(&Key::Char('j')) {
                        keys.pop();
                    }
                    keys.push(Key::Esc);
                }
                self.leave_insert(t);
            }
            Key::Char(ch) => {
                self.splice(t, c, c, &ch.to_string());
                self.cursor = c + 1;
                self.last_j = (ch == 'j').then(Instant::now);
            }
            Key::Tab => {
                self.splice(t, c, c, "\t");
                self.cursor = c + 1;
            }
            Key::Enter => {
                let s = to_string(t);
                let b = byte_of(&s, c);
                match editing::continue_list(&s, b).filter(|_| self.opts.fo_r) {
                    Some((out, nb)) => {
                        self.cursor = char_of(&out, nb);
                        *t = out.chars().collect();
                        self.changed = true;
                    }
                    None => {
                        let indent: String = if self.opts.autoindent {
                            t[ls(t, c)..c].iter().take_while(|c| **c == ' ' || **c == '\t').collect()
                        } else {
                            String::new()
                        };
                        self.splice(t, c, c, &format!("\n{indent}"));
                        self.cursor = c + 1 + indent.chars().count();
                    }
                }
            }
            Key::Backspace if c > 0 => {
                self.splice(t, c - 1, c, "");
                self.cursor = c - 1;
            }
            Key::Delete if c < t.len() => self.splice(t, c, c + 1, ""),
            Key::Left => self.cursor = c.saturating_sub(1),
            Key::Right => self.cursor = (c + 1).min(t.len()),
            Key::Home => self.cursor = ls(t, c),
            Key::End => self.cursor = le(t, c),
            _ => {}
        }
    }

    fn replace_key(&mut self, k: Key, t: &mut Vec<char>) {
        match k {
            Key::Esc | Key::Ctrl('[') | Key::Ctrl('c') => {
                self.drop_empty_checkpoint(t);
                self.mode = Mode::Normal;
                if self.cursor > ls(t, self.cursor) {
                    self.cursor -= 1;
                }
            }
            Key::Char(ch) => {
                let c = self.cursor;
                if c < t.len() && t[c] != '\n' {
                    self.splice(t, c, c + 1, &ch.to_string());
                } else {
                    self.splice(t, c, c, &ch.to_string());
                }
                self.cursor += 1;
            }
            Key::Enter => {
                let c = self.cursor;
                self.splice(t, c, c, "\n");
                self.cursor += 1;
            }
            Key::Backspace | Key::Left => self.cursor = self.cursor.saturating_sub(1).max(ls(t, self.cursor)),
            Key::Right => self.cursor = (self.cursor + 1).min(le(t, self.cursor)),
            _ => {}
        }
    }

    fn put(&mut self, t: &mut Vec<char>, reg: &Reg, before: bool, count: usize) {
        if reg.text.is_empty() {
            return;
        }
        self.checkpoint(t);
        let c = self.cursor.min(t.len());
        if reg.linewise {
            let mut body = reg.text.repeat(count);
            if !body.ends_with('\n') {
                body.push('\n');
            }
            let mut lead = false;
            let at = if before {
                ls(t, c)
            } else {
                let e = le(t, c);
                if e == t.len() {
                    // Last line without a newline: add one before the pasted lines.
                    body.pop();
                    body.insert(0, '\n');
                    lead = true;
                    e
                } else {
                    e + 1
                }
            };
            self.splice(t, at, at, &body);
            // On the first pasted line (an empty one included), past the newline added before it.
            let first = if lead { at + 1 } else { at };
            self.cursor = first_nb(t, first);
        } else {
            let body = reg.text.repeat(count);
            let at = if before || c >= t.len() || t[c] == '\n' { c } else { c + 1 };
            self.splice(t, at, at, &body);
            self.cursor = (at + body.chars().count()).saturating_sub(1);
        }
    }

    fn put_over_selection(&mut self, t: &mut Vec<char>, reg: &Reg) {
        let Some((s, e)) = self.visual_bounds(t) else { return };
        let line_sel = self.mode == Mode::VisualLine;
        self.checkpoint(t);
        let mut body = reg.text.clone();
        if line_sel && !body.ends_with('\n') {
            body.push('\n');
        } else if !line_sel && reg.linewise {
            body = format!("\n{}\n", body.trim_end_matches('\n'));
        }
        self.splice(t, s, e, &body);
        self.cursor = if line_sel { first_nb(t, s) } else { (s + body.chars().count()).saturating_sub(1) };
        self.mode = Mode::Normal;
    }

    fn join(&mut self, t: &mut Vec<char>, lines: usize, spaces: bool) {
        self.checkpoint(t);
        for _ in 0..lines.max(1) {
            let e = le(t, self.cursor);
            if e >= t.len() {
                break;
            }
            let mut next = e + 1;
            if spaces {
                while next < t.len() && (t[next] == ' ' || t[next] == '\t') {
                    next += 1;
                }
            }
            let mut s = e;
            if spaces {
                while s > ls(t, e) && (t[s - 1] == ' ' || t[s - 1] == '\t') {
                    s -= 1;
                }
            }
            let sep = if !spaces || s == ls(t, e) || next >= t.len() || t[next] == '\n' || t[next] == ')' { "" } else { " " };
            self.splice(t, s, next, sep);
            self.cursor = s;
        }
    }

    fn open_line(&mut self, t: &mut Vec<char>, below: bool) {
        self.checkpoint(t);
        let c = self.cursor.min(t.len());
        let line = to_string(&t[ls(t, c)..le(t, c)]);
        // A new line in a list starts the next item; an empty item doesn't spawn more.
        let prefix = editing::parse_prefix(&line).filter(|p| self.opts.fo_o && !line[p.len..].trim().is_empty());
        let indent: String = if self.opts.autoindent { line.chars().take_while(|c| *c == ' ' || *c == '\t').collect() } else { String::new() };
        let lead = match (&prefix, below) {
            (Some(p), true) => {
                let s = to_string(t);
                let b = byte_of(&s, le(t, c));
                let (out, nb) = editing::continue_list(&s, b).unwrap_or((s.clone(), b));
                *t = out.chars().collect();
                self.changed = true;
                self.cursor = char_of(&out, nb);
                let _ = p;
                self.begin_insert(t);
                return;
            }
            (Some(p), false) => match &p.kind {
                editing::Marker::Bullet(ch) => format!("{}{ch} ", p.indent),
                editing::Marker::Task(ch) => format!("{}{ch} [ ] ", p.indent),
                editing::Marker::Quote => format!("{}> ", p.indent),
                editing::Marker::Number(..) => indent.clone(),
            },
            (None, _) => indent,
        };
        if below {
            let e = le(t, c);
            self.splice(t, e, e, &format!("\n{lead}"));
            self.cursor = e + 1 + lead.chars().count();
        } else {
            let s = ls(t, c);
            self.splice(t, s, s, &format!("{lead}\n"));
            self.cursor = s + lead.chars().count();
        }
        self.begin_insert(t);
    }

    fn increment(&mut self, t: &mut Vec<char>, delta: i64) {
        let (start, end) = (ls(t, self.cursor), le(t, self.cursor));
        let Some(mut s) = (self.cursor..end).find(|&j| t[j].is_ascii_digit()).or_else(|| {
            // The cursor may be in the middle of a number.
            (start..self.cursor).rev().take_while(|&j| t[j].is_ascii_digit()).last()
        }) else {
            return;
        };
        while s > start && t[s - 1].is_ascii_digit() {
            s -= 1;
        }
        let neg = s > start && t[s - 1] == '-';
        let mut e = s;
        while e < end && t[e].is_ascii_digit() {
            e += 1;
        }
        let Ok(v) = to_string(&t[s..e]).parse::<i64>() else { return };
        let v = if neg { -v } else { v } + delta;
        let from = if neg { s - 1 } else { s };
        self.checkpoint(t);
        let txt = v.to_string();
        self.splice(t, from, e, &txt);
        self.cursor = from + txt.chars().count() - 1;
    }

    // ---------- command execution ----------

    fn exec(&mut self, cmd: Cmd, keys: &[Key], t: &mut Vec<char>, env: &Env) {
        let n = cmd.count.unwrap_or(1).max(1);
        let records = match cmd.kind {
            Kind::Op(Op::Yank, _) => false,
            Kind::Op(..) => true,
            Kind::Act(a) => matches!(
                a,
                Act::DelChar
                    | Act::DelCharBack
                    | Act::Subst
                    | Act::SubstLine
                    | Act::Replace(_)
                    | Act::Join(_)
                    | Act::Tilde
                    | Act::Put(_)
                    | Act::OpenBelow
                    | Act::OpenAbove
                    | Act::Insert
                    | Act::Append
                    | Act::InsertFirst
                    | Act::AppendEnd
                    | Act::DelEnd
                    | Act::ChangeEnd
                    | Act::Increment(_)
            ),
            Kind::Move(_) => false,
        };
        match cmd.kind {
            Kind::Move(m) => {
                if let Some((p, _)) = self.motion(t, m, cmd.count, false, env) {
                    self.cursor = p;
                }
            }
            Kind::Op(op, target) => {
                let c = self.cursor;
                let range = match target {
                    Target::Lines => {
                        let last = (line_no(t, c) + n - 1).min(line_count(t) - 1);
                        Some((ls(t, c), le(t, line_at(t, last)), true))
                    }
                    Target::Object(around, ch) => self.object(t, around, ch),
                    Target::Motion(m, count2) => {
                        let total = match (cmd.count, count2) {
                            (None, None) => None,
                            (a, b) => Some(a.unwrap_or(1) * b.unwrap_or(1)),
                        };
                        let m_start = self.cursor;
                        let target = match m {
                            // `cw` on a word changes to its end (like `ce`), keeping the space after it.
                            Motion::WordFwd(big) if op == Op::Change && c < t.len() && !t[c].is_whitespace() => {
                                Some((change_word_end(t, c, total.unwrap_or(1), big), MKind::Inclusive))
                            }
                            _ => self.motion(t, m, total, true, env),
                        };
                        self.cursor = m_start;
                        target.map(|(p, kind)| {
                            let (a, b) = (c.min(p), c.max(p));
                            match kind {
                                MKind::Exclusive => (a, b, false),
                                MKind::Inclusive => (a, (b + 1).min(t.len()), false),
                                MKind::Linewise => (a, b, true),
                            }
                        })
                    }
                };
                if let Some((s, e, linewise)) = range {
                    if op == Op::Change {
                        self.insert_change = Some(keys.to_vec());
                    }
                    let e = if linewise { e.max(s) + 1 } else { e };
                    self.apply_op(op, cmd.reg, t, s, e, linewise);
                }
            }
            Kind::Act(a) => self.act(a, cmd, keys, t, env),
        }
        if records && !self.replaying {
            if self.mode == Mode::Insert {
                self.insert_change.get_or_insert_with(|| keys.to_vec());
            } else {
                self.last_change = Some(Change { keys: keys.to_vec(), insert: None });
            }
        }
    }

    fn act(&mut self, a: Act, cmd: Cmd, keys: &[Key], t: &mut Vec<char>, env: &Env) {
        let n = cmd.count.unwrap_or(1).max(1);
        let c = self.cursor.min(t.len());
        match a {
            Act::Esc => {}
            Act::DelChar | Act::Subst => {
                let e = (c + n).min(le(t, c));
                if a == Act::Subst {
                    self.insert_change = Some(keys.to_vec());
                    self.apply_op(Op::Change, cmd.reg, t, c, e, false);
                } else if e > c {
                    self.apply_op(Op::Delete, cmd.reg, t, c, e, false);
                }
            }
            Act::DelCharBack => {
                let s = c.saturating_sub(n).max(ls(t, c));
                if s < c {
                    self.apply_op(Op::Delete, cmd.reg, t, s, c, false);
                }
            }
            Act::SubstLine => {
                self.insert_change = Some(keys.to_vec());
                let last = (line_no(t, c) + n - 1).min(line_count(t) - 1);
                let e = le(t, line_at(t, last));
                self.apply_op(Op::Change, cmd.reg, t, ls(t, c), e + 1, true);
            }
            Act::DelEnd | Act::ChangeEnd | Act::YankEnd => {
                let last = (line_no(t, c) + n - 1).min(line_count(t) - 1);
                let e = le(t, line_at(t, last));
                let op = match a {
                    Act::DelEnd => Op::Delete,
                    Act::ChangeEnd => {
                        self.insert_change = Some(keys.to_vec());
                        Op::Change
                    }
                    _ => Op::Yank,
                };
                self.apply_op(op, cmd.reg, t, c, e, false);
                if op == Op::Yank {
                    self.cursor = c;
                }
            }
            Act::Replace(ch) => {
                let e = c + n;
                if e > le(t, c) {
                    return;
                }
                self.checkpoint(t);
                if ch == '\n' {
                    self.splice(t, c, e, "\n");
                    self.cursor = c + 1;
                } else {
                    self.splice(t, c, e, &ch.to_string().repeat(n));
                    self.cursor = e - 1;
                }
            }
            Act::Join(spaces) => {
                let lines = n.saturating_sub(1).max(1);
                self.join(t, lines, spaces);
            }
            Act::Tilde => {
                let e = (c + n).min(le(t, c));
                if e > c {
                    self.apply_op(Op::Toggle, None, t, c, e, false);
                    self.cursor = e.min(le(t, c).saturating_sub(1)).max(c);
                }
            }
            Act::Put(before) => {
                let reg = cmd.reg.unwrap_or('"');
                if self.clip_reg(reg) && !self.replaying {
                    self.paste_wait = Some((before, n, false));
                    self.effects.push(Effect::RequestPaste);
                } else if let Some(r) = self
                    .regs
                    .get(&match reg {
                        '+' | '*' if !self.opts.clipboard => '+',
                        '+' | '*' => '"',
                        r => r,
                    })
                    .cloned()
                {
                    self.put(t, &r, before, n);
                }
            }
            Act::OpenBelow | Act::OpenAbove => {
                self.insert_change = Some(keys.to_vec());
                self.open_line(t, a == Act::OpenBelow);
            }
            Act::Insert | Act::Append | Act::InsertFirst | Act::AppendEnd | Act::InsertLast => {
                self.insert_change = Some(keys.to_vec());
                self.cursor = match a {
                    Act::Insert => c,
                    Act::Append => {
                        if c < t.len() && t[c] != '\n' {
                            c + 1
                        } else {
                            c
                        }
                    }
                    Act::InsertFirst => first_nb(t, ls(t, c)),
                    Act::AppendEnd => le(t, c),
                    _ => self.last_insert.min(t.len()),
                };
                self.checkpoint(t);
                self.begin_insert(t);
            }
            Act::Undo => {
                for _ in 0..n {
                    self.restore(t, true);
                }
            }
            Act::Redo => {
                for _ in 0..n {
                    self.restore(t, false);
                }
            }
            Act::Repeat => {
                let Some(ch) = self.last_change.clone() else { return };
                let mut ks = ch.keys.clone();
                if cmd.count.is_some() {
                    // A count given to `.` replaces the original one.
                    let reg_len = if ks.first() == Some(&Key::Char('"')) { 2 } else { 0 };
                    let mut i = reg_len;
                    while i < ks.len() && matches!(ks[i], Key::Char(d) if d.is_ascii_digit()) && !(i == reg_len && ks[i] == Key::Char('0')) {
                        i += 1;
                    }
                    let digits: Vec<Key> = n.to_string().chars().map(Key::Char).collect();
                    ks.splice(reg_len..i, digits);
                }
                self.replaying = true;
                for k in ks {
                    self.key(k, t, env);
                }
                if self.mode == Mode::Insert {
                    if let Some(txt) = &ch.insert {
                        let at = self.cursor;
                        self.splice(t, at, at, txt);
                        self.cursor = at + txt.chars().count();
                    }
                    self.leave_insert(t);
                }
                self.replaying = false;
            }
            Act::Visual | Act::VisualLine => {
                self.anchor = c;
                self.mode = if a == Act::Visual { Mode::Visual } else { Mode::VisualLine };
            }
            Act::VisualBlock => {
                self.message = Some(("Block selection isn't supported yet".into(), true));
            }
            Act::Reselect => {
                if let Some((m, an, cu)) = self.last_visual {
                    self.mode = m;
                    self.anchor = an.min(t.len());
                    self.cursor = cu.min(t.len());
                }
            }
            Act::Cmdline(ch) => self.cmdline = Some((ch, String::new())),
            Act::ReplaceMode => {
                self.checkpoint(t);
                self.mode = Mode::Replace;
            }
            Act::SetMark(m) => {
                self.marks.insert(m, c);
            }
            Act::Increment(up) => self.increment(t, if up { n as i64 } else { -(n as i64) }),
            Act::Scroll(s) => self.effects.push(Effect::Scroll(s)),
            Act::WriteQuit => {
                self.effects.push(Effect::Save);
                self.effects.push(Effect::Quit);
            }
            Act::Quit => self.effects.push(Effect::Quit),
            Act::Record(reg) => {
                self.recording = Some((reg, Vec::new()));
            }
            Act::StopRecord => {
                if let Some((reg, mut keys)) = self.recording.take() {
                    // Drop the `q` that stopped the recording.
                    keys.pop();
                    if reg.is_ascii_uppercase() {
                        self.macros.entry(reg.to_ascii_lowercase()).or_default().extend(keys);
                    } else {
                        self.macros.insert(reg, keys);
                    }
                }
            }
            Act::Play(reg) => {
                let reg = if reg == '@' {
                    match self.last_macro {
                        Some(r) => r,
                        None => {
                            self.message = Some(("No macro played yet".into(), true));
                            return;
                        }
                    }
                } else {
                    reg.to_ascii_lowercase()
                };
                if reg == ':' {
                    let Some(line) = self.last_ex.clone() else {
                        self.message = Some(("No : command yet".into(), true));
                        return;
                    };
                    for _ in 0..n {
                        self.ex(&line, t);
                    }
                    return;
                }
                let Some(keys) = self.macros.get(&reg).cloned() else {
                    self.message = Some((format!("Register {reg} has no macro"), true));
                    return;
                };
                self.last_macro = Some(reg);
                // Like typing it: ahead of any keys still waiting, and mappings apply.
                for _ in 0..n {
                    for &key in keys.iter().rev() {
                        self.typeahead.push_front(Typed { key, remap: true, user: false, from_macro: true });
                    }
                }
            }
        }
    }

    fn exec_visual(&mut self, cmd: Cmd, t: &mut Vec<char>, env: &Env) {
        let Some((s, e)) = self.visual_bounds(t) else { return };
        let line_sel = self.mode == Mode::VisualLine;
        let finish = |v: &mut Self| {
            v.last_visual = Some((v.mode, v.anchor, v.cursor));
            v.mode = Mode::Normal;
        };
        match cmd.kind {
            Kind::Move(m) => {
                if let Some((p, _)) = self.motion(t, m, cmd.count, false, env) {
                    self.cursor = p.min(t.len().saturating_sub(1));
                }
            }
            Kind::Op(_, Target::Object(around, ch)) => {
                if let Some((os, oe, lw)) = self.object(t, around, ch) {
                    if self.anchor == self.cursor {
                        self.anchor = os;
                    } else {
                        self.anchor = self.anchor.min(os);
                    }
                    self.cursor = oe.saturating_sub(1).max(os);
                    if lw && self.mode == Mode::Visual {
                        self.mode = Mode::VisualLine;
                    }
                }
            }
            Kind::Op(op, _) => {
                finish(self);
                self.cursor = s;
                self.apply_op(op, cmd.reg, t, s, e, line_sel);
                if op == Op::Yank {
                    self.cursor = s;
                }
            }
            Kind::Act(a) => match a {
                Act::Esc => finish(self),
                Act::Visual | Act::VisualLine => {
                    let want = if a == Act::Visual { Mode::Visual } else { Mode::VisualLine };
                    if self.mode == want {
                        finish(self);
                    } else {
                        self.mode = want;
                    }
                }
                Act::Cmdline(':') => {
                    finish(self);
                    self.cmdline = Some((':', "'<,'>".into()));
                }
                Act::Cmdline(ch) => self.cmdline = Some((ch, String::new())),
                Act::Put(_) => {
                    let reg = cmd.reg.unwrap_or('"');
                    if self.clip_reg(reg) {
                        // The selection is replaced when the clipboard answers.
                        self.paste_wait = Some((false, 1, true));
                        self.effects.push(Effect::RequestPaste);
                    } else if let Some(r) = self.regs.get(&reg).cloned() {
                        self.put_over_selection(t, &r);
                    }
                }
                Act::DelChar | Act::Subst | Act::DelEnd | Act::ChangeEnd | Act::SubstLine | Act::YankEnd | Act::DelCharBack => {
                    let op = match a {
                        Act::DelChar | Act::DelEnd | Act::DelCharBack => Op::Delete,
                        Act::YankEnd => Op::Yank,
                        _ => Op::Change,
                    };
                    // Uppercase forms work on whole lines.
                    let lines = line_sel || matches!(a, Act::DelEnd | Act::ChangeEnd | Act::SubstLine | Act::YankEnd | Act::DelCharBack);
                    finish(self);
                    self.cursor = s;
                    if lines {
                        self.apply_op(op, cmd.reg, t, s, e.saturating_sub(1).max(s) + 1, true);
                    } else {
                        self.apply_op(op, cmd.reg, t, s, e, false);
                    }
                }
                Act::Tilde => {
                    finish(self);
                    self.apply_op(Op::Toggle, None, t, s, e, false);
                }
                Act::Replace(ch) => {
                    finish(self);
                    self.checkpoint(t);
                    let txt: String = t[s..e].iter().map(|&c| if c == '\n' { c } else { ch }).collect();
                    self.splice(t, s, e, &txt);
                    self.cursor = s;
                }
                Act::Join(spaces) => {
                    finish(self);
                    self.cursor = s;
                    let lines = (line_no(t, e.saturating_sub(1)) - line_no(t, s)).max(1);
                    self.join(t, lines, spaces);
                }
                Act::InsertFirst | Act::AppendEnd => {
                    finish(self);
                    self.cursor = if a == Act::InsertFirst { s } else { e };
                    self.checkpoint(t);
                    self.begin_insert(t);
                }
                Act::SetMark(m) => {
                    self.marks.insert(m, self.cursor);
                }
                Act::Increment(up) => {
                    finish(self);
                    let n = cmd.count.unwrap_or(1) as i64;
                    let (l0, l1) = (line_no(t, s), line_no(t, e.saturating_sub(1)));
                    for l in l0..=l1 {
                        self.cursor = line_at(t, l);
                        self.increment(t, if up { n } else { -n });
                    }
                    self.cursor = s;
                }
                Act::OpenBelow => std::mem::swap(&mut self.anchor, &mut self.cursor),
                _ => {}
            },
        }
    }

    // ---------- command line ----------

    fn cmdline_key(&mut self, k: Key, t: &mut Vec<char>) {
        let Some((kind, line)) = &mut self.cmdline else { return };
        match k {
            Key::Esc | Key::Ctrl('c') | Key::Ctrl('[') => self.cmdline = None,
            Key::Backspace => {
                if line.pop().is_none() {
                    self.cmdline = None;
                }
            }
            Key::Ctrl('u') => line.clear(),
            Key::Ctrl('w') => {
                let trimmed = line.trim_end();
                let cut = trimmed.char_indices().rfind(|(_, c)| !c.is_alphanumeric()).map_or(0, |(p, c)| p + c.len_utf8());
                line.truncate(cut);
            }
            Key::Char(c) => line.push(c),
            Key::Tab => line.push(' '),
            Key::Enter => {
                let (kind, line) = (*kind, line.clone());
                self.cmdline = None;
                match kind {
                    ':' => {
                        self.ex(&line, t);
                        if !line.trim().is_empty() {
                            self.last_ex = Some(line);
                        }
                    }
                    _ => {
                        let pat = if line.is_empty() { self.last_search.as_ref().map(|s| s.0.clone()).unwrap_or_default() } else { line };
                        if pat.is_empty() {
                            return;
                        }
                        let fwd = kind == '/';
                        self.last_search = Some((pat.clone(), fwd));
                        self.marks.insert('\'', self.cursor);
                        if let Some(p) = self.search(t, &pat, fwd, 1) {
                            self.cursor = p;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn ex(&mut self, line: &str, t: &mut Vec<char>) {
        let line = line.trim();
        let last = line_count(t) - 1;
        let cur = line_no(t, self.cursor);
        // Range: %, '<,'>, N, N,M, ., $, with +N/-N offsets.
        let mut rest = line;
        let addr = |s: &mut &str| -> Option<usize> {
            let mut base = if let Some(r) = s.strip_prefix('.') {
                *s = r;
                Some(cur)
            } else if let Some(r) = s.strip_prefix('$') {
                *s = r;
                Some(last)
            } else if let Some(r) = s.strip_prefix("'<") {
                *s = r;
                self.last_visual.map(|(_, a, c)| line_no(t, a.min(c)))
            } else if let Some(r) = s.strip_prefix("'>") {
                *s = r;
                self.last_visual.map(|(_, a, c)| line_no(t, a.max(c)))
            } else {
                let d = s.bytes().take_while(u8::is_ascii_digit).count();
                if d > 0 {
                    let v: usize = s[..d].parse().ok()?;
                    *s = &s[d..];
                    Some(v.saturating_sub(1))
                } else {
                    None
                }
            };
            while let Some(sign) = s.chars().next().filter(|c| *c == '+' || *c == '-') {
                let d = s[1..].bytes().take_while(u8::is_ascii_digit).count();
                let v: usize = if d == 0 { 1 } else { s[1..1 + d].parse().unwrap_or(1) };
                *s = &s[1 + d..];
                let b = base.unwrap_or(cur);
                base = Some(if sign == '+' { (b + v).min(last) } else { b.saturating_sub(v) });
            }
            base
        };
        let range = if let Some(r) = rest.strip_prefix('%') {
            rest = r;
            Some((0, last))
        } else {
            let a = addr(&mut rest);
            if let Some(r) = rest.strip_prefix(',') {
                rest = r;
                let b = addr(&mut rest).unwrap_or(cur);
                Some((a.unwrap_or(cur), b))
            } else {
                a.map(|a| (a, a))
            }
        };
        let (cmd, arg) = {
            let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
            let (c, a) = rest.split_at(end);
            (c, a)
        };
        let bang = arg.starts_with('!');
        let arg = arg.trim_start_matches('!').trim();
        let (l0, l1) = range.map(|(a, b)| (a.min(b).min(last), a.max(b).min(last))).unwrap_or((cur, cur));
        match cmd {
            "" if range.is_some() && arg.is_empty() => {
                self.marks.insert('\'', self.cursor);
                self.cursor = first_nb(t, line_at(t, l1));
            }
            "w" | "write" | "up" | "update" => self.effects.push(Effect::Save),
            "q" | "quit" | "clo" | "close" => self.effects.push(Effect::Quit),
            "wq" | "x" | "xit" | "exit" => {
                self.effects.push(Effect::Save);
                self.effects.push(Effect::Quit);
            }
            "e" | "edit" | "o" | "open" => {
                if arg.is_empty() {
                    self.message = Some(("Give a note name, like :e Ideas".into(), true));
                } else {
                    self.effects.push(Effect::Open(arg.to_string()));
                }
            }
            "s" | "substitute" => self.substitute(t, arg, l0, l1),
            "noh" | "nohlsearch" => {}
            "so" | "source" => self.effects.push(Effect::Source(if matches!(arg, "%" | "$MYVIMRC") { String::new() } else { arg.to_string() })),
            _ if range.is_none() && is_setting_cmd(cmd, bang) => {
                if let Some(Err(e)) = self.setting_cmd(cmd, bang, arg) {
                    self.message = Some((e, true));
                }
            }
            "d" | "delete" | "y" | "yank" => {
                let s = line_at(t, l0);
                let e = le(t, line_at(t, l1));
                let op = if cmd.starts_with('d') { Op::Delete } else { Op::Yank };
                let reg = arg.chars().next().filter(|c| c.is_ascii_alphabetic());
                self.cursor = s;
                self.apply_op(op, reg, t, s, e + 1, true);
            }
            "sort" | "sor" => {
                if l0 == l1 && range.is_none() {
                    self.sort_lines(t, 0, last, bang, arg.contains('u'), arg.contains('i'));
                } else {
                    self.sort_lines(t, l0, l1, bang, arg.contains('u'), arg.contains('i'));
                }
            }
            "" if arg.starts_with('>') || arg.starts_with('<') => {
                let s = line_at(t, l0);
                let e = le(t, line_at(t, l1));
                let op = if arg.starts_with('>') { Op::Indent } else { Op::Outdent };
                self.apply_op(op, None, t, s, e + 1, true);
            }
            "reg" | "registers" | "di" | "display" => {
                let mut names: Vec<&char> = self.regs.keys().collect();
                names.sort();
                let list: Vec<String> = names
                    .iter()
                    .map(|n| {
                        let v: String = self.regs[n].text.chars().take(24).collect();
                        format!("\"{n} {}", v.replace('\n', "⏎"))
                    })
                    .collect();
                self.message = Some((if list.is_empty() { "No registers yet".into() } else { list.join("   ") }, false));
            }
            _ => self.message = Some((format!("Not a command: {line}"), true)),
        }
    }

    fn sort_lines(&mut self, t: &mut Vec<char>, l0: usize, l1: usize, reverse: bool, unique: bool, icase: bool) {
        let s = line_at(t, l0);
        let e = le(t, line_at(t, l1));
        let block = to_string(&t[s..e]);
        let mut lines: Vec<&str> = block.split('\n').collect();
        if icase {
            lines.sort_by_key(|l| l.to_lowercase());
        } else {
            lines.sort();
        }
        if reverse {
            lines.reverse();
        }
        if unique {
            lines.dedup();
        }
        self.checkpoint(t);
        self.splice(t, s, e, &lines.join("\n"));
        self.cursor = s;
    }

    fn substitute(&mut self, t: &mut Vec<char>, arg: &str, l0: usize, l1: usize) {
        let Some(delim) = arg.chars().next() else {
            self.message = Some(("Use :s/pattern/replacement/flags".into(), true));
            return;
        };
        // Split on unescaped delimiters.
        let mut parts = vec![String::new()];
        let mut esc = false;
        for ch in arg[delim.len_utf8()..].chars() {
            if esc {
                if ch != delim {
                    parts.last_mut().unwrap().push('\\');
                }
                parts.last_mut().unwrap().push(ch);
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == delim && parts.len() < 3 {
                parts.push(String::new());
            } else {
                parts.last_mut().unwrap().push(ch);
            }
        }
        let pat = if parts[0].is_empty() { self.last_search.as_ref().map(|s| s.0.clone()).unwrap_or_default() } else { parts[0].clone() };
        let rep = vim_replacement(parts.get(1).map(String::as_str).unwrap_or(""));
        let flags = parts.get(2).map(String::as_str).unwrap_or("");
        let global = flags.contains('g');
        let case = if flags.contains('i') {
            Some(true)
        } else if flags.contains('I') {
            Some(false)
        } else {
            None
        };
        let re = self.search_regex(&pat, case, false);
        let Some(re) = re else {
            self.message = Some((format!("Bad pattern: {pat}"), true));
            return;
        };
        let s = line_at(t, l0);
        let e = le(t, line_at(t, l1));
        let block = to_string(&t[s..e]);
        let mut subs = 0;
        let mut lines_hit = 0;
        let out: Vec<String> = block
            .split('\n')
            .map(|l| {
                let n = re.find_iter(l).count();
                if n == 0 {
                    return l.to_string();
                }
                lines_hit += 1;
                if global {
                    subs += n;
                    re.replace_all(l, rep.as_str()).into_owned()
                } else {
                    subs += 1;
                    re.replace(l, rep.as_str()).into_owned()
                }
            })
            .collect();
        if subs == 0 {
            self.message = Some((format!("Pattern not found: {pat}"), true));
            return;
        }
        self.last_search = Some((pat, true));
        self.checkpoint(t);
        let joined = out.join("\n");
        self.splice(t, s, e, &joined);
        self.cursor = first_nb(t, line_at(t, l1.min(line_count(t) - 1)));
        if lines_hit > 1 {
            self.message = Some((format!("{subs} substitutions on {lines_hit} lines"), false));
        }
    }
}

/// Splits a command line into its name, a `!`, and the rest.
fn split_cmd(line: &str) -> (&str, bool, &str) {
    let end = line.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(line.len());
    let (cmd, rest) = line.split_at(end);
    let bang = rest.starts_with('!');
    (cmd, bang, rest.trim_start_matches('!').trim())
}

/// The modes and kind of a map command, accepting Vim's abbreviations (`nn`, `ino`, `nun`...).
/// Whether `setting_cmd` handles `cmd`: a map command, `:let` or `:set`.
fn is_setting_cmd(cmd: &str, bang: bool) -> bool {
    map_cmd(cmd, bang).is_some() || matches!(cmd, "let" | "se" | "set")
}

fn map_cmd(cmd: &str, bang: bool) -> Option<(&'static str, MapKind)> {
    use MapKind::*;
    const ALL: [(&str, usize, &str, MapKind); 28] = [
        ("map", 3, "nxo", Map),
        ("nmap", 2, "n", Map),
        ("vmap", 2, "x", Map),
        ("xmap", 2, "x", Map),
        ("omap", 2, "o", Map),
        ("imap", 2, "i", Map),
        ("cmap", 2, "c", Map),
        ("noremap", 2, "nxo", Noremap),
        ("nnoremap", 2, "n", Noremap),
        ("vnoremap", 2, "x", Noremap),
        ("xnoremap", 2, "x", Noremap),
        ("onoremap", 3, "o", Noremap),
        ("inoremap", 3, "i", Noremap),
        ("cnoremap", 3, "c", Noremap),
        ("unmap", 3, "nxo", Unmap),
        ("nunmap", 3, "n", Unmap),
        ("vunmap", 2, "x", Unmap),
        ("xunmap", 2, "x", Unmap),
        ("ounmap", 2, "o", Unmap),
        ("iunmap", 2, "i", Unmap),
        ("cunmap", 2, "c", Unmap),
        ("mapclear", 4, "nxo", Clear),
        ("nmapclear", 5, "n", Clear),
        ("vmapclear", 5, "x", Clear),
        ("xmapclear", 5, "x", Clear),
        ("omapclear", 5, "o", Clear),
        ("imapclear", 5, "i", Clear),
        ("cmapclear", 5, "c", Clear),
    ];
    let &(_, _, modes, kind) = ALL.iter().find(|(full, min, ..)| cmd.len() >= *min && full.starts_with(cmd))?;
    // `map!` and friends cover insert and command-line mode instead.
    Some((if bang && modes == "nxo" { "ic" } else { modes }, kind))
}

/// Parses Vim key notation: `<CR>`, `<Esc>`, `<C-w>`, `<Space>`, `<Leader>` and so on.
/// Anything else, including an unknown `<name>`, is literal.
fn parse_notation(s: &str, leader: &[Key]) -> Vec<Key> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
        {
            let name = rest[1..end].to_ascii_lowercase();
            let mut one = |k: Key| {
                out.push(k);
                true
            };
            let known = match name.as_str() {
                "esc" => one(Key::Esc),
                "cr" | "enter" | "return" | "nl" => one(Key::Enter),
                "bs" | "backspace" => one(Key::Backspace),
                "del" | "delete" => one(Key::Delete),
                "tab" => one(Key::Tab),
                "space" => one(Key::Char(' ')),
                "lt" => one(Key::Char('<')),
                "bar" => one(Key::Char('|')),
                "bslash" => one(Key::Char('\\')),
                "up" => one(Key::Up),
                "down" => one(Key::Down),
                "left" => one(Key::Left),
                "right" => one(Key::Right),
                "home" => one(Key::Home),
                "end" => one(Key::End),
                "nop" => true,
                "leader" | "localleader" => {
                    out.extend_from_slice(leader);
                    true
                }
                n => match n.strip_prefix("c-").map(|r| (r.chars().next(), r.chars().count())) {
                    Some((Some('['), 1)) => one(Key::Esc),
                    Some((Some(ch), 1)) => one(Key::Ctrl(ch)),
                    _ => false,
                },
            };
            if known {
                rest = &rest[end + 1..];
                continue;
            }
        }
        out.push(Key::Char(c));
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Escapes text so a Vim pattern (magic) matches it literally.
fn vim_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '.' | '*' | '[' | ']' | '^' | '$' | '~' | '/' | '?') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Translates a Vim pattern into the regex crate's syntax.
///
/// Handles 'magic' (the default), `\v` very magic, `\m`, `\M` and `\V` (`\c` and `\C` are left out:
/// [`Vim::search_regex`] turns them into the case flag),
/// `\{n,m}` and lazy `\{-}`, `\<` `\>`, `\%(` groups and the common classes. Returns None for
/// a pattern that can't be translated, such as one using `\zs`.
fn vim_pattern(pat: &str) -> Option<String> {
    // 0 \V very nomagic, 1 \M nomagic, 2 \m magic, 3 \v very magic.
    let mut level = 2u8;
    let mut out = String::new();
    let cs: Vec<char> = pat.chars().collect();
    let lit = |out: &mut String, c: char| out.push_str(&regex::escape(&c.to_string()));
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        // Is this char special as written (no backslash)? And with a backslash?
        let plain_special = |c: char| match c {
            '^' | '$' => true,
            '.' | '*' | '[' | '~' => level >= 2,
            '(' | ')' | '|' | '+' | '?' | '=' | '{' | '<' | '>' | '@' | '%' => level == 3,
            _ => false,
        };
        if c == '\\' {
            let Some(&d) = cs.get(i + 1) else {
                out.push_str(r"\\");
                break;
            };
            i += 2;
            match d {
                'v' => level = 3,
                'm' => level = 2,
                'M' => level = 1,
                'V' => level = 0,
                // Case flags; the caller reads them.
                'c' | 'C' => {}
                's' | 'S' | 'd' | 'D' | 'w' | 'W' => {
                    out.push('\\');
                    out.push(d);
                }
                'a' => out.push_str("[A-Za-z]"),
                'A' => out.push_str("[^A-Za-z]"),
                'l' => out.push_str("[a-z]"),
                'L' => out.push_str("[^a-z]"),
                'u' => out.push_str("[A-Z]"),
                'U' => out.push_str("[^A-Z]"),
                'x' => out.push_str("[0-9A-Fa-f]"),
                'X' => out.push_str("[^0-9A-Fa-f]"),
                'o' => out.push_str("[0-7]"),
                'h' => out.push_str("[A-Za-z_]"),
                'H' => out.push_str("[^A-Za-z_]"),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'e' => out.push('\x1b'),
                'z' | '_' | '@' | '&' => return None,
                _ if plain_special(d) => lit(&mut out, d),
                // Under \M and \V these need the backslash to be special.
                '.' | '*' => out.push(d),
                _ => match vim_op(d, &cs, &mut i)? {
                    Some(op) => out.push_str(&op),
                    None => lit(&mut out, d),
                },
            }
            continue;
        }
        i += 1;
        if !plain_special(c) {
            lit(&mut out, c);
            continue;
        }
        match c {
            '^' | '$' | '.' | '*' => out.push(c),
            '~' => out.push('~'),
            '[' => {
                // Copy a bracket expression; an unclosed '[' is literal.
                let Some(close) = bracket_end(&cs, i) else {
                    out.push_str(r"\[");
                    continue;
                };
                out.push('[');
                let mut j = i;
                if cs[j] == '^' {
                    out.push('^');
                    j += 1;
                }
                while j < close {
                    let ch = cs[j];
                    if ch == '[' && cs.get(j + 1) == Some(&':') {
                        let end = (j + 2..close).find(|&k| cs[k] == ':' && cs.get(k + 1) == Some(&']'));
                        if let Some(end) = end {
                            out.extend(&cs[j..end + 2]);
                            j = end + 2;
                            continue;
                        }
                    }
                    if ch == '\\' && j + 1 < close {
                        match cs[j + 1] {
                            'n' => out.push_str(r"\n"),
                            't' => out.push_str(r"\t"),
                            e => lit(&mut out, e),
                        }
                        j += 2;
                        continue;
                    }
                    if matches!(ch, '[' | '&' | '~' | '|') {
                        out.push('\\');
                    }
                    out.push(ch);
                    j += 1;
                }
                out.push(']');
                i = close + 1;
            }
            _ => match vim_op(c, &cs, &mut i)? {
                Some(op) => out.push_str(&op),
                None => lit(&mut out, c),
            },
        }
    }
    Some(out)
}

/// Index of the `]` closing a bracket expression whose body starts at `i`. A `]` first in the
/// body is literal, as are `\]` and the brackets of `[:alpha:]` style classes.
fn bracket_end(cs: &[char], i: usize) -> Option<usize> {
    let mut j = i + usize::from(cs.get(i) == Some(&'^'));
    if cs.get(j) == Some(&']') {
        j += 1;
    }
    while j < cs.len() {
        match cs[j] {
            ']' => return Some(j),
            '\\' => j += 2,
            '[' if cs.get(j + 1) == Some(&':') => {
                j = (j + 2..cs.len()).find(|&k| cs[k] == ':' && cs.get(k + 1) == Some(&']')).map_or(j + 1, |k| k + 2);
            }
            _ => j += 1,
        }
    }
    None
}

/// The regex crate's spelling of a Vim operator character.
/// `i` is just past it, and moves past any `{...}` body. Some(None) means it is a literal.
fn vim_op(c: char, cs: &[char], i: &mut usize) -> Option<Option<String>> {
    Some(Some(match c {
        '(' => "(".into(),
        ')' => ")".into(),
        '|' => "|".into(),
        '+' => "+".into(),
        '?' | '=' => "?".into(),
        '<' => r"\b".into(),
        '>' => r"\b".into(),
        '%' if cs.get(*i) == Some(&'(') => {
            *i += 1;
            "(?:".into()
        }
        '{' => {
            let close = (*i..cs.len()).find(|&j| cs[j] == '}')?;
            let mut body: String = cs[*i..close].iter().collect();
            if body.ends_with('\\') {
                body.pop();
            }
            *i = close + 1;
            let lazy = body.starts_with('-');
            let body = body.trim_start_matches('-');
            if !body.chars().all(|ch| ch.is_ascii_digit() || ch == ',') {
                return None;
            }
            let q = match body {
                "" | "," => "*".to_string(),
                b if b.starts_with(',') => format!("{{0{b}}}"),
                b => format!("{{{b}}}"),
            };
            if lazy { format!("{q}?") } else { q }
        }
        _ => return Some(None),
    }))
}

/// Converts Vim's replacement syntax (\1, &, \n) to the regex crate's ($1, $0, newline).
fn vim_replacement(rep: &str) -> String {
    let mut out = String::new();
    let mut chars = rep.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(d @ '0'..='9') => out.push_str(&format!("${{{d}}}")),
                Some('n') | Some('r') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('&') => out.push('&'),
                Some('$') => out.push_str("$$"),
                Some(o) => out.push(o),
                None => out.push('\\'),
            },
            '&' => out.push_str("${0}"),
            '$' => out.push_str("$$"),
            o => out.push(o),
        }
    }
    out
}

fn key_text(k: &Key) -> String {
    match k {
        Key::Char(c) => c.to_string(),
        Key::Ctrl(c) => format!("^{}", c.to_ascii_uppercase()),
        Key::Esc => "⎋".into(),
        Key::Enter => "⏎".into(),
        _ => String::new(),
    }
}

// ---------- parsing ----------

fn read_count(keys: &[Key], mut i: usize) -> (Option<usize>, usize) {
    let mut n: Option<usize> = None;
    while let Some(Key::Char(d)) = keys.get(i) {
        if !d.is_ascii_digit() || (*d == '0' && n.is_none()) {
            break;
        }
        n = Some((n.unwrap_or(0) * 10 + d.to_digit(10).unwrap() as usize).min(99_999));
        i += 1;
    }
    (n, i)
}

fn parse_motion(keys: &[Key], i: usize) -> Parse<Motion> {
    use Key::*;
    let Some(&k) = keys.get(i) else { return Parse::More };
    let one = |m| Parse::Done(m, i + 1);
    let next = keys.get(i + 1).copied();
    match k {
        Char('h') | Left | Backspace => one(Motion::Left),
        Char('l') | Right | Char(' ') => one(Motion::Right),
        Char('j') | Down | Ctrl('n') | Ctrl('j') => one(Motion::Down),
        Char('k') | Up | Ctrl('p') => one(Motion::Up),
        Enter | Char('+') => one(Motion::LineDownFirst),
        Char('-') => one(Motion::LineUpFirst),
        Char('_') => one(Motion::LineFirst),
        Char('w') => one(Motion::WordFwd(false)),
        Char('W') => one(Motion::WordFwd(true)),
        Char('b') => one(Motion::WordBack(false)),
        Char('B') => one(Motion::WordBack(true)),
        Char('e') => one(Motion::WordEnd(false)),
        Char('E') => one(Motion::WordEnd(true)),
        Char('0') | Home => one(Motion::LineStart),
        Char('^') => one(Motion::FirstNonBlank),
        Char('$') | End => one(Motion::LineEnd),
        Char('G') => one(Motion::Bottom),
        Char('}') => one(Motion::ParaFwd),
        Char('{') => one(Motion::ParaBack),
        Char('%') => one(Motion::MatchPair),
        Char('n') => one(Motion::SearchNext(false)),
        Char('N') => one(Motion::SearchNext(true)),
        Char('*') => one(Motion::SearchWord(true)),
        Char('#') => one(Motion::SearchWord(false)),
        Char(';') => one(Motion::RepeatFind(false)),
        Char(',') => one(Motion::RepeatFind(true)),
        Ctrl('d') => one(Motion::HalfPageDown),
        Ctrl('u') => one(Motion::HalfPageUp),
        Ctrl('f') => one(Motion::PageDown),
        Ctrl('b') => one(Motion::PageUp),
        Char(f @ ('f' | 'F' | 't' | 'T')) => match next {
            None => Parse::More,
            Some(Char(c)) => Parse::Done(Motion::Find(f, c), i + 2),
            Some(Tab) => Parse::Done(Motion::Find(f, '\t'), i + 2),
            _ => Parse::Bad,
        },
        Char(m @ ('\'' | '`')) => match next {
            None => Parse::More,
            Some(Char(c)) => Parse::Done(Motion::Mark(c, m == '`'), i + 2),
            _ => Parse::Bad,
        },
        Char('g') => match next {
            None => Parse::More,
            Some(Char('g')) => Parse::Done(Motion::Top, i + 2),
            Some(Char('j')) | Some(Down) => Parse::Done(Motion::DisplayDown, i + 2),
            Some(Char('k')) | Some(Up) => Parse::Done(Motion::DisplayUp, i + 2),
            Some(Char('e')) => Parse::Done(Motion::WordEndBack(false), i + 2),
            Some(Char('E')) => Parse::Done(Motion::WordEndBack(true), i + 2),
            Some(Char('_')) => Parse::Done(Motion::LastNonBlank, i + 2),
            _ => Parse::Bad,
        },
        _ => Parse::Bad,
    }
}

fn parse(keys: &[Key], visual: bool, recording: bool) -> Parse<Cmd> {
    use Key::*;
    let mut i = 0;
    let mut reg = None;
    if keys.first() == Some(&Char('"')) {
        match keys.get(1) {
            None => return Parse::More,
            Some(Char(c)) if c.is_ascii_alphanumeric() || "\"+*_".contains(*c) => reg = Some(*c),
            _ => return Parse::Bad,
        }
        i = 2;
    }
    let (count, ni) = read_count(keys, i);
    i = ni;
    let Some(&k) = keys.get(i) else { return Parse::More };
    let done = |kind, end| Parse::Done(Cmd { reg, count, kind }, end);

    // Operators.
    let op = match k {
        Char('d') => Some((Op::Delete, 1)),
        Char('c') => Some((Op::Change, 1)),
        Char('y') => Some((Op::Yank, 1)),
        Char('>') => Some((Op::Indent, 1)),
        Char('<') => Some((Op::Outdent, 1)),
        Char('g') => match keys.get(i + 1) {
            None => return Parse::More,
            Some(Char('~')) => Some((Op::Toggle, 2)),
            Some(Char('u')) => Some((Op::Lower, 2)),
            Some(Char('U')) => Some((Op::Upper, 2)),
            _ => None,
        },
        _ => None,
    };
    if let Some((op, w)) = op {
        if visual {
            return done(Kind::Op(op, Target::Lines), i + w);
        }
        let j = i + w;
        let Some(&k2) = keys.get(j) else { return Parse::More };
        // Doubled operator: the whole line (dd, >>, guu, gUgU, g~~).
        let last = keys[j - 1];
        if k2 == last || (w == 2 && k2 == Char('g') && keys.get(j + 1).is_none()) {
            if w == 2 && k2 == Char('g') {
                return Parse::More;
            }
            return done(Kind::Op(op, Target::Lines), j + 1);
        }
        if w == 2 && k2 == Char('g') && keys.get(j + 1) == Some(&last) {
            return done(Kind::Op(op, Target::Lines), j + 2);
        }
        let (count2, j) = read_count(keys, j);
        let Some(&k3) = keys.get(j) else { return Parse::More };
        if let Char(io @ ('i' | 'a')) = k3 {
            return match keys.get(j + 1) {
                None => Parse::More,
                Some(Char(o)) => done(Kind::Op(op, Target::Object(io == 'a', *o)), j + 2),
                _ => Parse::Bad,
            };
        }
        return match parse_motion(keys, j) {
            Parse::Done(m, end) => done(Kind::Op(op, Target::Motion(m, count2)), end),
            Parse::More => Parse::More,
            Parse::Bad => Parse::Bad,
        };
    }

    if visual && k == Char('u') {
        return done(Kind::Op(Op::Lower, Target::Lines), i + 1);
    }
    if visual && k == Char('U') {
        return done(Kind::Op(Op::Upper, Target::Lines), i + 1);
    }

    // Text objects extend a visual selection.
    if visual && let Char(io @ ('i' | 'a')) = k {
        return match keys.get(i + 1) {
            None => Parse::More,
            Some(Char(o)) => done(Kind::Op(Op::Yank, Target::Object(io == 'a', *o)), i + 2),
            _ => Parse::Bad,
        };
    }

    match parse_motion(keys, i) {
        Parse::Done(m, end) => return done(Kind::Move(m), end),
        Parse::More => return Parse::More,
        Parse::Bad => {}
    }

    let next = keys.get(i + 1).copied();
    let act = |a| done(Kind::Act(a), i + 1);
    match k {
        Esc | Ctrl('c') | Ctrl('[') => act(Act::Esc),
        Char('x') | Delete => act(Act::DelChar),
        Char('X') => act(Act::DelCharBack),
        Char('s') => act(Act::Subst),
        Char('S') => act(Act::SubstLine),
        Char('C') => act(Act::ChangeEnd),
        Char('D') => act(Act::DelEnd),
        Char('Y') => act(Act::YankEnd),
        Char('J') => act(Act::Join(true)),
        Char('~') => act(Act::Tilde),
        Char('p') => act(Act::Put(false)),
        Char('P') => act(Act::Put(true)),
        Char('o') => act(Act::OpenBelow),
        Char('O') => act(Act::OpenAbove),
        Char('i') => act(Act::Insert),
        Char('a') => act(Act::Append),
        Char('I') => act(Act::InsertFirst),
        Char('A') => act(Act::AppendEnd),
        Char('u') => act(Act::Undo),
        Ctrl('r') => act(Act::Redo),
        Char('.') => act(Act::Repeat),
        Char('v') => act(Act::Visual),
        Char('V') => act(Act::VisualLine),
        Ctrl('v') => act(Act::VisualBlock),
        Char(c @ (':' | '/' | '?')) => act(Act::Cmdline(c)),
        Char('R') => act(Act::ReplaceMode),
        Ctrl('a') => act(Act::Increment(true)),
        Ctrl('x') => act(Act::Increment(false)),
        Char('r') => match next {
            None => Parse::More,
            Some(Char(c)) => done(Kind::Act(Act::Replace(c)), i + 2),
            Some(Enter) => done(Kind::Act(Act::Replace('\n')), i + 2),
            Some(Tab) => done(Kind::Act(Act::Replace('\t')), i + 2),
            _ => Parse::Bad,
        },
        Char('m') => match next {
            None => Parse::More,
            Some(Char(c)) if c.is_ascii_alphabetic() => done(Kind::Act(Act::SetMark(c)), i + 2),
            _ => Parse::Bad,
        },
        Char('z') => match next {
            None => Parse::More,
            Some(Char('z')) | Some(Char('.')) => done(Kind::Act(Act::Scroll(ScrollTo::Center)), i + 2),
            Some(Char('t')) | Some(Enter) => done(Kind::Act(Act::Scroll(ScrollTo::Top)), i + 2),
            Some(Char('b')) | Some(Char('-')) => done(Kind::Act(Act::Scroll(ScrollTo::Bottom)), i + 2),
            _ => Parse::Bad,
        },
        Char('q') if !visual && recording => act(Act::StopRecord),
        Char('q') if !visual => match next {
            None => Parse::More,
            Some(Char(c)) if c.is_ascii_alphanumeric() || c == '"' => done(Kind::Act(Act::Record(c)), i + 2),
            _ => Parse::Bad,
        },
        Char('@') if !visual => match next {
            None => Parse::More,
            Some(Char(c)) if c.is_ascii_alphanumeric() || c == '@' || c == ':' || c == '"' => done(Kind::Act(Act::Play(c)), i + 2),
            _ => Parse::Bad,
        },
        Char('Z') => match next {
            None => Parse::More,
            Some(Char('Z')) => done(Kind::Act(Act::WriteQuit), i + 2),
            Some(Char('Q')) => done(Kind::Act(Act::Quit), i + 2),
            _ => Parse::Bad,
        },
        Char('g') => match next {
            None => Parse::More,
            Some(Char('i')) => done(Kind::Act(Act::InsertLast), i + 2),
            Some(Char('v')) => done(Kind::Act(Act::Reselect), i + 2),
            Some(Char('J')) => done(Kind::Act(Act::Join(false)), i + 2),
            _ => Parse::Bad,
        },
        _ => Parse::Bad,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs keys on text whose cursor is marked with `|`; returns the result with the cursor marked.
    fn run(text: &str, keys: &str) -> String {
        let (t, _) = run_vim(text, keys);
        t
    }

    fn run_vim(text: &str, keys: &str) -> (String, Vim) {
        run_with(text, keys, false)
    }

    /// The vimrc lines that give stock Vim behaviour.
    const STOCK: &str = "set clipboard= \" registers stay inside\nset noignorecase nosmartcase noautoindent fo-=ro";

    /// Like [`run`], with [`STOCK`] options.
    fn strict(text: &str, keys: &str) -> String {
        run_with(text, keys, true).0
    }

    fn run_with(text: &str, keys: &str, stock: bool) -> (String, Vim) {
        let c = text.chars().position(|c| c == '|').expect("cursor mark");
        let mut s: String = text.replacen('|', "", 1);
        let mut v = Vim { cursor: c, ..Vim::default() };
        if stock {
            let notes = v.load_config(STOCK, &|_| None);
            assert!(notes.is_empty(), "{notes:?}");
        }
        let env = Env { display_move: &|i, _| i, page_rows: 20 };
        let ks = parse_keys(keys);
        for k in ks {
            v.feed(&[k], &mut s, &env);
            if v.effects.contains(&Effect::RequestPaste) {
                v.effects.retain(|e| *e != Effect::RequestPaste);
                v.clipboard_paste(None, &mut s);
            }
        }
        let b = byte_of(&s, v.cursor);
        s.insert(b, '|');
        (s, v)
    }

    /// `<esc>`, `<cr>`, `<bs>`, `<c-r>` style names; anything else is literal.
    fn parse_keys(s: &str) -> Vec<Key> {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(c) = rest.chars().next() {
            if c == '<'
                && let Some(end) = rest.find('>')
            {
                let name = &rest[1..end];
                let k = match name {
                    "esc" => Some(Key::Esc),
                    "cr" => Some(Key::Enter),
                    "bs" => Some(Key::Backspace),
                    _ if name.starts_with("c-") => name.chars().nth(2).map(Key::Ctrl),
                    _ => None,
                };
                if let Some(k) = k {
                    out.push(k);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push(Key::Char(c));
            rest = &rest[c.len_utf8()..];
        }
        out
    }

    #[test]
    fn motions() {
        assert_eq!(run("|one two three", "w"), "one |two three");
        assert_eq!(run("|one two three", "2w"), "one two |three");
        assert_eq!(run("one two |three", "b"), "one |two three");
        assert_eq!(run("|one two", "e"), "on|e two");
        assert_eq!(run("|one two", "$"), "one tw|o");
        assert_eq!(run("  on|e", "0"), "|  one");
        assert_eq!(run("  on|e", "^"), "  |one");
        assert_eq!(run("a\n|b\nc", "j"), "a\nb\n|c");
        assert_eq!(run("abc\n|d\nxyz", "kj"), "abc\n|d\nxyz");
        assert_eq!(run("lon|g\nx\nlonger", "jj"), "long\nx\nlon|ger");
        assert_eq!(run("|a\nb\nc", "G"), "a\nb\n|c");
        assert_eq!(run("a\nb\n|c", "gg"), "|a\nb\nc");
        assert_eq!(run("a\nb\n|c", "2G"), "a\n|b\nc");
        assert_eq!(run("|a b c d", "fc"), "a b |c d");
        assert_eq!(run("|a b c d", "tc"), "a b| c d");
        assert_eq!(run("|a,b,c", "f,;"), "a,b|,c");
        assert_eq!(run("|(a (b) c)", "%"), "(a (b) c|)");
        assert_eq!(run("|a\nb\n\nc", "}"), "a\nb\n|\nc");
        assert_eq!(run("|foo bar foo", "*"), "foo bar |foo");
        assert_eq!(run("|foo bar Foo", "/bar<cr>"), "foo |bar Foo");
        assert_eq!(run("|foo bar foo", "/foo<cr>n"), "|foo bar foo");
        assert_eq!(run("|a\n\nb", "w"), "a\n|\nb");
    }

    #[test]
    fn operators() {
        assert_eq!(run("|one two", "dw"), "|two");
        assert_eq!(run("one |two\nnext", "dw"), "one| \nnext");
        assert_eq!(run("|one two", "cwX<esc>"), "|X two");
        assert_eq!(run("o|ne two", "ciwX<esc>"), "|X two");
        assert_eq!(run("one |two three", "daw"), "one |three");
        assert_eq!(run("a\n|b\nc", "dd"), "a\n|c");
        assert_eq!(run("a\nb\n|c", "dd"), "a\n|b");
        // A note ending in a newline shows an empty last line; dd there takes it (its newline).
        assert_eq!(run("a\nb\n|", "dd"), "a\n|b");
        assert_eq!(run("a\n|", "dd"), "|a");
        assert_eq!(run("a\n|b\n", "dd"), "a\n|");
        assert_eq!(run("|", "dd"), "|");
        assert_eq!(run("a\n|", "yyggP"), "|\na\n");
        assert_eq!(run("a\n\n|b", "kyyjP"), "a\n\n|\nb");
        assert_eq!(run("a\n\n|b", "kyyp"), "a\n\n|\nb");
        assert_eq!(run("a\n\n|b", "kyyjp"), "a\n\nb\n|");
        assert_eq!(run("|a\nb\nc", "2dd"), "|c");
        assert_eq!(run("|a\nb\nc", "dj"), "|c");
        assert_eq!(run("a |b c", "d$"), "a| ");
        assert_eq!(run("a |b c", "D"), "a| ");
        assert_eq!(run("a |b c", "C!<esc>"), "a |!");
        assert_eq!(run("say \"he|llo\" now", "ci\"x<esc>"), "say \"|x\" now");
        assert_eq!(run("say \"he|llo\" now", "da\""), "say |now");
        assert_eq!(run("f(a, |b)", "di("), "f(|)");
        assert_eq!(run("f(a, |b)", "da("), "|f");
        assert_eq!(run("some **bo|ld** text", "ci*X<esc>"), "some **|X** text");
        assert_eq!(run("|hello", "gUiw"), "|HELLO");
        assert_eq!(run("|Hello", "g~~"), "|hELLO");
        assert_eq!(run("|a\nb", ">>"), "\t|a\nb");
        assert_eq!(run("\t|a", "<<"), "|a");
        assert_eq!(run("|abc", "x"), "|bc");
        assert_eq!(run("|abc", "2x"), "|c");
        assert_eq!(run("ab|c", "X"), "a|c");
        assert_eq!(run("|abc", "rX"), "|Xbc");
        assert_eq!(run("|abc", "~~"), "AB|c");
        assert_eq!(run("|a\n  b", "J"), "a| b");
        assert_eq!(run("x |7 y", "<c-a>"), "x |8 y");
        assert_eq!(run("x |9 y", "3<c-x>"), "x |6 y");
        assert_eq!(run("|one\ntwo", "yyp"), "one\n|one\ntwo");
        assert_eq!(run("|one\ntwo", "yyjp"), "one\ntwo\n|one");
        assert_eq!(run("|ab", "ylp"), "a|ab");
        assert_eq!(run("|ab cd", "\"ayiwwviw\"ap"), "ab a|b");
    }

    #[test]
    fn insert_and_repeat() {
        assert_eq!(run("|b", "ia<esc>"), "|ab");
        assert_eq!(run("|b", "ax<esc>"), "b|x");
        assert_eq!(run("  |b", "Ix<esc>"), "  |xb");
        assert_eq!(run("|b", "Ax<esc>"), "b|x");
        assert_eq!(run("|a", "ob<esc>"), "a\n|b");
        assert_eq!(run("|a", "Ob<esc>"), "|b\na");
        assert_eq!(run("|- one", "otwo<esc>"), "- one\n- tw|o");
        assert_eq!(run("|1. one\n2. two", "oins<esc>"), "1. one\n2. in|s\n3. two");
        assert_eq!(run("|a a a", "cwb<esc>w."), "b |b a");
        assert_eq!(run("|abcd", "x.."), "|d");
        assert_eq!(run("|a\nb\nc\nd", "dd2."), "|d");
        assert_eq!(run("|x", "A!<esc>."), "x!|!");
    }

    #[test]
    fn undo_redo() {
        assert_eq!(run("|one two", "dwu"), "|one two");
        assert_eq!(run("|one two", "dwu<c-r>"), "|two");
        // A whole insert session undoes at once.
        assert_eq!(run("|x", "iabc<esc>u"), "|x");
        assert_eq!(run("|a b c", "dwdwuu"), "|a b c");
    }

    #[test]
    fn visual() {
        assert_eq!(run("|one two", "vld"), "|e two");
        assert_eq!(run("|one two", "vey"), "|one two");
        assert_eq!(run("a\n|b\nc\nd", "Vjd"), "a\n|d");
        assert_eq!(run("|ab cd", "viwU"), "|AB cd");
        assert_eq!(run("|ab cd", "veu"), "|ab cd");
        assert_eq!(run("|a\nb", "Vj>"), "\t|a\n\tb");
        assert_eq!(run("|abc", "vlcX<esc>"), "|Xc");
        assert_eq!(run("|abc", "vlrz"), "|zzc");
    }

    #[test]
    fn ex_commands() {
        assert_eq!(run("|a foo\nfoo foo", ":%s/foo/bar/g<cr>"), "a bar\n|bar bar");
        assert_eq!(run("|foo foo", ":s/foo/x/<cr>"), "|x foo");
        assert_eq!(run("|date 2024-01-05", r":s/\v(\d+)-(\d+)-(\d+)/\3.\2.\1/<cr>"), "|date 05.01.2024");
        assert_eq!(run("|a\nb\nc", ":3<cr>"), "a\nb\n|c");
        assert_eq!(run("|c\na\nb", ":sort<cr>"), "|a\nb\nc");
        assert_eq!(run("|a\nb\nc", "Vj:s/$/!/<cr>"), "a!\n|b!\nc");
        let (_, v) = run_vim("|a", ":w<cr>");
        assert_eq!(v.effects, vec![Effect::Save]);
        let (_, v) = run_vim("|a", ":e Ideas<cr>");
        assert_eq!(v.effects, vec![Effect::Open("Ideas".into())]);
        // Ctrl-W after a symbol wider than one byte cuts at a char boundary.
        let (_, v) = run_vim("|a", ":a→b<c-w>");
        assert_eq!(v.cmdline.as_ref().map(|(_, l)| l.as_str()), Some("a→"));
        let (_, v) = run_vim("|a", ":e 👍<c-w>");
        assert_eq!(v.cmdline.as_ref().map(|(_, l)| l.as_str()), Some("e 👍"));
    }

    #[test]
    fn bracket_objects_at_the_end() {
        // The cursor past the last char (an empty note) finds no brackets, and doesn't panic.
        assert_eq!(run("|", "di("), "|");
        assert_eq!(run("|", "ca{"), "|");
    }

    #[test]
    fn one_batch_across_mode_changes() {
        // Keys that arrive in one frame keep their meaning across insert and normal mode.
        let mut s = "|one".replacen('|', "", 1);
        let mut v = Vim::default();
        let env = Env { display_move: &|i, _| i, page_rows: 20 };
        v.feed(&parse_keys("ciwtwo<esc>yiwA <esc>p"), &mut s, &env);
        v.clipboard_paste(None, &mut s);
        assert_eq!(s, "two two");
        assert_eq!(v.mode, Mode::Normal);
    }

    #[test]
    fn macros() {
        // Record "append a semicolon, go down", then play it on the next lines.
        assert_eq!(run("|a\nb\nc", "qqA;<esc>jq2@q"), "a;\nb;\nc|;");
        assert_eq!(run("|a\nb\nc", "qwA!<esc>jq@w@@"), "a!\nb!\nc|!");
        // Uppercase register appends.
        assert_eq!(run("|ab", "qaxqqAxq@a"), "|");
        assert_eq!(run("|x x x", ":s/x/y/<cr>w@:"), "|y y x");
        // A macro that calls itself stops instead of hanging.
        assert_eq!(run("|aaa", "qaxq\"_qbx@bq@b"), "|");
    }

    #[test]
    fn jk_escape() {
        let (s, v) = run_vim("|x", "ihijk");
        assert_eq!(s, "h|ix");
        assert_eq!(v.mode, Mode::Normal);
        // Inside a macro it is stored as Esc and replays the same.
        assert_eq!(run("|a\nb", "qqA.jkjq@q"), "a.\nb|.");
        // Off: the letters stay.
        let mut s = String::from("x");
        let mut v = Vim { jk_escape: false, ..Vim::default() };
        let env = Env { display_move: &|i, _| i, page_rows: 20 };
        v.feed(&parse_keys("ijk"), &mut s, &env);
        assert_eq!((s.as_str(), v.mode), ("jkx", Mode::Insert));
    }

    #[test]
    fn yank_goes_to_clipboard() {
        let (_, v) = run_vim("|hello world", "yiw");
        assert_eq!(v.effects, vec![Effect::Copy("hello".into())]);
        let (_, v) = run_vim("|hello world", "\"_dw");
        assert!(v.effects.is_empty());
    }

    /// Runs keys after a vimrc; flushes keys left waiting on a mapping, as the timeout would.
    fn mapped(rc: &str, text: &str, keys: &str) -> String {
        let c = text.chars().position(|c| c == '|').expect("cursor mark");
        let mut s: String = text.replacen('|', "", 1);
        let mut v = Vim { cursor: c, ..Vim::default() };
        let notes = v.load_config(rc, &|_| None);
        assert!(notes.is_empty(), "{notes:?}");
        let env = Env { display_move: &|i, _| i, page_rows: 20 };
        for k in parse_keys(keys) {
            v.feed(&[k], &mut s, &env);
        }
        v.with_text(&mut s, |v, t| v.run_typeahead(t, &env, true));
        let b = byte_of(&s, v.cursor);
        s.insert(b, '|');
        s
    }

    #[test]
    fn mappings() {
        // Normal mode, with the leader and an ex command in the rhs.
        assert_eq!(mapped("let mapleader = \",\"\nnnoremap ,d dd", "|a\nb", ",d"), "|b");
        assert_eq!(mapped("let mapleader = \"\\<Space>\"\nnnoremap <leader>x x", "|ab", " x"), "|b");
        assert_eq!(mapped("nnoremap <leader>u :s/a/b/<CR>", "|aa", "\\u"), "|ba");
        // noremap doesn't map its result again; map does.
        assert_eq!(mapped("nnoremap x dd\nnnoremap y x", "|ab\nc", "y"), "|b\nc");
        assert_eq!(mapped("nnoremap x dd\nnmap y x", "|ab\nc", "y"), "|c");
        // A rhs that starts with its lhs doesn't map that lhs again.
        assert_eq!(mapped("nmap x xl", "|abc", "x"), "b|c");
        // A real loop is stopped, not hung.
        assert_eq!(mapped("nmap x xx", "|abc", "x"), "|");
        // Swapping keys.
        assert_eq!(mapped("nnoremap ; :\nnnoremap : ;", "|a\nb", ";2<cr>"), "a\n|b");
        // A shorter mapping waits for the longer one, then runs on the timeout.
        assert_eq!(mapped("nnoremap d x\nnnoremap dd X", "a|bc", "d"), "a|c");
        assert_eq!(mapped("nnoremap d x\nnnoremap dd X", "a|bc", "dd"), "|bc");
        // Insert mode, and the key after f is never mapped.
        assert_eq!(mapped("inoremap jj <Esc>", "|", "ihijjx"), "|h");
        assert_eq!(mapped("inoremap jj <Esc>", "|", "ijx<esc>"), "j|x");
        assert_eq!(mapped("nnoremap a b", "|xa ya", "fa"), "x|a ya");
        // Operator-pending and visual mappings.
        assert_eq!(mapped("onoremap w e", "|one two", "dw"), "| two");
        assert_eq!(mapped("xnoremap x d", "|abc", "vlx"), "|c");
        // <Nop> disables a key; unmap and mapclear remove mappings.
        assert_eq!(mapped("nnoremap x <Nop>", "|ab", "x"), "|ab");
        assert_eq!(mapped("nnoremap x <Nop>\nnunmap x", "|ab", "x"), "|b");
        assert_eq!(mapped("nnoremap x <Nop>\nmapclear", "|ab", "x"), "|b");
        // Macros record typed keys and replay through mappings.
        assert_eq!(mapped("nnoremap Q A!<Esc>j", "|a\nb", "qqQq@q"), "a!\nb|!");
    }

    #[test]
    fn vimrc_notes() {
        let mut v = Vim::default();
        let notes = v.load_config("\" comment\nset number\nnnoremap <expr> x y\nlet foo = 1\nset timeoutlen=300\nsource x.vim", &|_| None);
        assert_eq!(notes.len(), 4, "{notes:?}");
        assert_eq!(v.timeout, Some(Duration::from_millis(300)));
        let notes = v.load_config("source a", &|f| (f == "a").then(|| "nnoremap x y".to_string()));
        assert!(notes.is_empty());
        assert_eq!(v.map_count(), 1);
        assert_eq!(parse_notation("<C-w>h<lt><CR><Bar>", &[]), vec![Key::Ctrl('w'), Key::Char('h'), Key::Char('<'), Key::Enter, Key::Char('|')]);
        assert_eq!(map_cmd("nn", false), Some(("n", MapKind::Noremap)));
        assert_eq!(map_cmd("map", true), Some(("ic", MapKind::Map)));
        assert_eq!(map_cmd("noh", false), None);
    }

    #[test]
    fn strict_registers() {
        // The unnamed register stays inside; only "+ and "* reach the clipboard.
        let (_, v) = run_with("|hello world", "yiw", true);
        assert!(v.effects.is_empty());
        let (_, v) = run_with("|hello world", "\"+yiw", true);
        assert_eq!(v.effects, vec![Effect::Copy("hello".into())]);
        assert_eq!(strict("|hello world", "yiwwP"), "hello hell|oworld");
        assert_eq!(strict("|one\ntwo", "ddp"), "two\n|one");
        // "+p asks the clipboard, which is empty in tests: nothing is pasted.
        assert_eq!(strict("|hello", "yiw\"+p"), "|hello");
    }

    #[test]
    fn strict_editing() {
        assert_eq!(strict("|- item", "oa<esc>"), "- item\n|a");
        assert_eq!(strict("  |indented", "ox<esc>"), "  indented\n|x");
        assert_eq!(strict("- it|em", "A<cr>b<esc>"), "- item\n|b");
        assert_eq!(run("|- item", "oa<esc>"), "- item\n- |a");
        // No Markdown text objects.
        assert_eq!(run("  |indented", "ox<esc>"), "  indented\n  |x");
        assert_eq!(strict("  |indented", "A<cr>x<esc>"), "  indented\n|x");
        assert_eq!(run("  |indented", "A<cr>x<esc>"), "  indented\n  |x");
        // Markdown text objects stay on: stock Vim has no i* to clash with.
        assert_eq!(strict("a **bo|ld** c", "ci*x<esc>"), "a **|x** c");
        assert_eq!(strict("say \"h|i\" now", "ci\"yo<esc>"), "say \"y|o\" now");
    }

    #[test]
    fn strict_patterns() {
        // Case is matched exactly, \c ignores it.
        assert_eq!(strict("|Foo foo", "/foo<cr>"), "Foo |foo");
        assert_eq!(strict("|x Foo foo", "/\\cfoo<cr>"), "x |Foo foo");
        // The default: ignorecase with smartcase; \C and :s///I match exactly.
        assert_eq!(run("|x Foo foo", "/foo<cr>"), "x |Foo foo");
        assert_eq!(run("|x foo Foo", "/Foo<cr>"), "x foo |Foo");
        assert_eq!(run("|x Foo foo", "/\\Cfoo<cr>"), "x Foo |foo");
        assert_eq!(run("|x Sfoo", "/\\Sfoo<cr>"), "x |Sfoo");
        assert_eq!(run("|Ab ab", r":s/ab/x/gI<cr>"), "|Ab x");
        // Magic: ( and + are literal, \( \+ \| are operators.
        assert_eq!(strict("|ab (c) d", "/(c)<cr>"), "ab |(c) d");
        assert_eq!(strict("|x aaa y", "/a\\+ y<cr>"), "x |aaa y");
        assert_eq!(strict("|one two three", "/three\\|two<cr>"), "one |two three");
        assert_eq!(strict("|cat category", "/\\<cat\\><cr>n"), "|cat category");
        assert_eq!(strict("|x a.b", "/a\\.b<cr>"), "x |a.b");
        assert_eq!(strict("|x a{2}", "/a{2}<cr>"), "x |a{2}");
        assert_eq!(strict("|x baab", "/a\\{2}<cr>"), "x b|aab");
        // \v very magic reads like other regex flavours.
        assert_eq!(strict("|x 12-34", r"/\v(\d+)-(\d+)<cr>"), "x |12-34");
        assert_eq!(strict("|date 2024-01-05", r":s/\(\d\+\)-\(\d\+\)-\(\d\+\)/\3.\2.\1/<cr>"), "|date 05.01.2024");
        assert_eq!(strict("|a.b.c", r":s/\./-/g<cr>"), "|a-b-c");
        assert_eq!(strict("|<b>x</b>", r":s/<.\{-}>//g<cr>"), "|x");
        assert_eq!(strict("|[x] [y]", r":s/\[[xy]\]/z/g<cr>"), "|z z");
        // * searches the whole word, as \<word\>.
        assert_eq!(strict("|cat category cat", "*"), "cat category |cat");
    }

    #[test]
    fn vim_pattern_translation() {
        assert_eq!(vim_pattern(r"a\(b\|c\)\+").as_deref(), Some(r"a(b|c)+"));
        assert_eq!(vim_pattern(r"\%(ab\)\=").as_deref(), Some(r"(?:ab)?"));
        assert_eq!(vim_pattern(r"\Va.b*").as_deref(), Some(r"a\.b\*"));
        assert_eq!(vim_pattern(r"x\{,3}").as_deref(), Some(r"x{0,3}"));
        assert_eq!(vim_pattern(r"[[:alpha:]-]").as_deref(), Some(r"[[:alpha:]-]"));
        assert_eq!(vim_pattern(r"foo\zsbar"), None);
    }
    /// Random keys over text with multi-byte characters never panic (byte offsets landing
    /// inside a character are the usual way an editor crashes), and the cursor stays in range.
    #[test]
    fn random_keys_on_unicode_text_never_panic() {
        const KEYS: &[&str] = &[
            "h",
            "j",
            "k",
            "l",
            "w",
            "b",
            "e",
            "W",
            "B",
            "E",
            "0",
            "$",
            "^",
            "gg",
            "G",
            "x",
            "X",
            "dd",
            "dw",
            "de",
            "cw",
            "cc",
            "C",
            "D",
            "s",
            "S",
            "ré",
            "~",
            "J",
            "u",
            "<c-r>",
            ".",
            "p",
            "P",
            "yy",
            "yw",
            "v",
            "V",
            "o",
            "O",
            "a",
            "A",
            "i",
            "I",
            "fä",
            "tα",
            "F😀",
            ";",
            ",",
            "%",
            "*",
            "#",
            "n",
            "N",
            ">>",
            "<<",
            "diw",
            "daw",
            "ci(",
            "di\"",
            "3l",
            "2dd",
            "α😀",
            "\u{301}",
            "<esc>",
            "<cr>",
            "<bs>",
            "<c-w>",
            "<c-u>",
            "/é<cr>",
            "?a<cr>",
            ":s/ä/xy/g<cr>",
            "zz",
            "{",
            "}",
            "(",
            ")",
        ];
        let base = "héllo wörld 😀 (αβγ)\n日本語 \"qüote\" e\u{301}\n\n—end—";
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let env = Env { display_move: &|i, _| i, page_rows: 20 };
        for _ in 0..300 {
            let mut text = base.to_string();
            let mut v = Vim { cursor: (next() as usize) % text.chars().count(), ..Vim::default() };
            for _ in 0..60 {
                let k = KEYS[(next() as usize) % KEYS.len()];
                for key in parse_keys(k) {
                    v.feed(&[key], &mut text, &env);
                    if v.effects.contains(&Effect::RequestPaste) {
                        v.effects.retain(|e| *e != Effect::RequestPaste);
                        v.clipboard_paste(Some("päsé".into()), &mut text);
                    }
                    assert!(v.cursor <= text.chars().count(), "cursor {} past {:?}", v.cursor, text);
                }
            }
        }
    }
}
