use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use egui::collapsing_header::CollapsingState;
use egui::text::{CCursor, CCursorRange, LayoutJob};
use egui::{Align, Align2, Color32, Id, Key, KeyboardShortcut, Modifiers, Rect, RichText, Sense, Shape, TextBuffer, Ui, pos2, vec2};
use notify::Watcher;
use serde::{Deserialize, Serialize};

use crate::editing::{self, BlockKind, LineKind};
use crate::fuzzy;
use crate::graph::Graph;
use crate::home::{self, HomeAction, HomeCtx};
use crate::markdown::{self, Doc, LinkTarget};
use crate::render::{self, Action};
use crate::theme::{Accent, R_LG, R_MD, R_SM, Theme, mix, with_alpha};
use crate::vault::{self, Relinked, SearchHit, Vault, parent_of, stem_of};
use crate::vim::{self, Vim};
use crate::widgets::{self, Icon, RowKind, anim, ease_out, icon_button, paint_icon, relative_time, ribbon_button, tree_row};

mod attach;
#[cfg(test)]
mod bench;
mod chrome;
mod commands;
mod editor;
mod files;
mod find;
mod links;
mod notes;
mod page;
mod panels;
mod pickers;
mod settings;
#[cfg(test)]
mod shot;
mod tabs;

use attach::Copies;
use chrome::*;
use commands::*;
use editor::*;
use files::*;
use find::*;
pub(crate) use links::file_uris;
use links::*;
use panels::*;
use pickers::*;
use settings::*;
use tabs::*;

const READABLE_WIDTH: f32 = 760.0;

/// During nonstop typing, save at the latest this long after the first unsaved change
/// (or after the chosen pause, if that is longer).
const SAVE_MAX_DELAY: Duration = Duration::from_secs(30);

/// After a save fails, autosave waits this long before trying again, doubling with each failure
/// up to `SAVE_RETRY_MAX`. Without it, a failing save would be tried again on every frame.
const SAVE_RETRY: Duration = Duration::from_secs(5);
const SAVE_RETRY_MAX: Duration = Duration::from_secs(60);

/// Pauses offered for saving, in seconds.
const SAVE_DELAYS: [u32; 4] = [3, 5, 10, 30];

const EDITOR_ID: &str = "note-editor";

const VIM_BAR_H: f32 = 28.0;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum Mode {
    Edit,
    Split,
    Read,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum View {
    Home,
    Note,
    Graph,
    /// A file that isn't a note (an image), shown in the front tab: `App::viewing`.
    File,
}

/// The note's file changed on disk while there were edits not yet saved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Conflict {
    Changed,
    Deleted,
}

struct OpenNote {
    rel: String,
    buffer: String,
    /// The file's text when it was last read or saved: what `buffer`'s edits started from.
    /// When the file no longer holds this, it was changed by something else.
    base: String,
    /// Saving waits while this is set, until the user picks which text to keep.
    conflict: Option<Conflict>,
    doc: Doc,
    doc_stale: bool,
    dirty: bool,
    last_edit: Instant,
    /// When the oldest unsaved change was made.
    dirty_since: Instant,
    /// Saves that failed in a row, and when autosave may try again (see `SAVE_RETRY`).
    save_failures: u32,
    retry_at: Option<Instant>,
    words: usize,
    /// The text changed since `words` was counted.
    words_stale: bool,
    title: String,
}

impl OpenNote {
    fn new(rel: String, content: String) -> Self {
        let title = stem_of(&rel).to_string();
        let mut n = OpenNote {
            rel,
            base: content.clone(),
            conflict: None,
            buffer: content,
            doc: Doc::default(),
            doc_stale: true,
            dirty: false,
            last_edit: Instant::now(),
            dirty_since: Instant::now(),
            save_failures: 0,
            retry_at: None,
            words: 0,
            words_stale: false,
            title,
        };
        n.recount();
        n
    }

    /// Replaces the text with the file's, dropping unsaved edits.
    fn reload(&mut self, content: &str) {
        self.buffer = content.to_string();
        self.base = content.to_string();
        self.dirty = false;
        self.conflict = None;
        self.saved();
        self.doc_stale = true;
        self.recount();
    }

    /// The edits are on disk (or were dropped): autosave stops waiting out earlier failures.
    fn saved(&mut self) {
        self.save_failures = 0;
        self.retry_at = None;
    }

    /// A save failed: autosave waits before trying again, longer after each failure in a row.
    fn save_failed(&mut self) {
        let wait = SAVE_RETRY.saturating_mul(1 << self.save_failures.min(4)).min(SAVE_RETRY_MAX);
        self.save_failures += 1;
        self.retry_at = Some(Instant::now() + wait);
    }

    fn recount(&mut self) {
        self.words = self.buffer.split_whitespace().count();
        self.words_stale = false;
    }

    /// The word count, counted again once typing pauses: in a long note, counting on every
    /// keystroke cost more than a millisecond each.
    fn words(&mut self, ctx: &egui::Context) -> usize {
        const PAUSE: Duration = Duration::from_millis(300);
        if self.words_stale {
            let since = self.last_edit.elapsed();
            if since >= PAUSE {
                self.recount();
            } else {
                ctx.request_repaint_after(PAUSE - since);
            }
        }
        self.words
    }

    fn doc(&mut self) -> &Doc {
        if self.doc_stale {
            self.doc = markdown::parse(&self.buffer);
            self.doc_stale = false;
        }
        &self.doc
    }

    fn edited(&mut self) {
        if !self.dirty {
            self.dirty_since = Instant::now();
        }
        self.dirty = true;
        self.doc_stale = true;
        self.last_edit = Instant::now();
        self.words_stale = true;
    }
}

/// A file-tree entry: its path and whether it is a folder.
type Item = (String, bool);

pub struct App {
    vault: Vault,
    theme: Theme,
    /// Custom themes found in the themes folder.
    themes: Vec<crate::theme::ThemeFile>,
    /// The theme settings changed; rebuilt at the start of the next frame.
    theme_dirty: bool,
    find: Option<FindBar>,
    /// The note link under the pointer this frame (reading view, or Ctrl+hover in the editor).
    link_hover: Option<(String, egui::Pos2)>,
    preview: Option<Preview>,
    /// When text was last pasted, to tell a Ctrl+V with only an image on the clipboard apart.
    last_text_paste: Option<Instant>,
    image_paste_pending: bool,
    /// Files pasted from a file manager (as file:// links), to attach to the open note.
    pending_attach: Vec<PathBuf>,
    /// Dropped files being copied into the vault on other threads; see `attach_file`.
    copies: Copies,
    /// File drags and drops on Wayland, which winit doesn't report.
    #[cfg(all(unix, not(target_os = "macos")))]
    wayland_dnd: Option<crate::wayland_dnd::DndEvents>,
    /// The file (not a note) the front tab shows; never set together with `open`.
    viewing: Option<String>,
    /// A Wayland drag with files is over the window.
    drag_hover: bool,
    settings: Settings,
    view: View,
    open: Option<OpenNote>,
    history: Vec<String>,
    hist_pos: usize,
    left_tab: LeftTab,
    search_query: String,
    search_results: Vec<SearchHit>,
    focus_search: bool,
    switcher: Option<Switcher>,
    palette: Option<Palette>,
    complete: Option<Complete>,
    complete_click: Option<usize>,
    /// Chosen in the editor's context menu; applied on the next frame, like a shortcut.
    edit_action: Option<EditAction>,
    complete_dismissed: Option<usize>,
    focus_title: bool,
    focus_mode: bool,
    dialog: Option<Dialog>,
    graph: Graph,
    tree: Tree,
    tree_rev: u64,
    reveal: Option<String>,
    editor_layout: crate::highlight::EditorLayout,
    pending_cursor: Option<usize>,
    scroll_to_line: Option<usize>,
    toasts: Vec<Toast>,
    note_switched: Instant,
    home_opened: Instant,
    _watcher: Option<notify::RecommendedWatcher>,
    fs_rx: Option<Receiver<notify::Result<notify::Event>>>,
    /// A full read of the vault running on another thread, after change events were lost.
    rescan: Option<Receiver<std::io::Result<Vault>>>,
    /// Events were lost again while that read ran: another one follows it.
    rescan_again: bool,
    window_focused: bool,
    /// File-tree rows picked for a bulk action.
    marked: Vec<Item>,
    mark_anchor: Option<Item>,
    /// Visible tree rows in order, for Shift-click ranges.
    tree_order: Vec<Item>,
    mover: Option<Mover>,
    /// What the editor-focus check last saw: a popup open, and the note, view and mode.
    focus_seen: (bool, Option<String>, View, Mode),
    /// Frames until the editor takes the keyboard back, after a popup closed or another note
    /// or the editor came up (0: nothing pending).
    refocus: u8,
    /// The folder picker for adding a vault, while it's open: sends the chosen folder, or None.
    vault_pick: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    /// The save dialog of a PDF export, for the note named, while it is open.
    pdf_pick: Option<(String, std::sync::mpsc::Receiver<Option<PathBuf>>)>,
    vim: Vim,
    /// The cursor range vim last gave the editor; a different one means the mouse moved it.
    vim_set: Option<CCursorRange>,
    /// Frames spent waiting for the clipboard after vim asked to paste.
    vim_paste_frames: u8,
    /// Last frame's editor layout, for moving by wrapped lines.
    editor_galley: Option<Arc<egui::Galley>>,
    /// Vim requests handled once the editor is done with the note.
    vim_deferred: Vec<vim::Effect>,
    settings_open: bool,
    settings_tab: SettingsTab,
    /// The vimrc as edited in settings, and as last saved.
    vimrc_text: String,
    vimrc_saved: String,
    /// Lines of the vimrc the engine couldn't use.
    vimrc_notes: Vec<String>,
    /// Images and embedded notes for the preview.
    media: crate::media::Media,
    tabs: Vec<Tab>,
    active_tab: usize,
    /// Recently closed tabs, for Ctrl+Shift+T.
    closed_tabs: Vec<Tab>,
    /// How far the tab strip is scrolled, and the (front tab, tab count, strip width) it last
    /// scrolled to show.
    tab_scroll: f32,
    /// When the mouse wheel (or a touchpad) last scrolled, in egui's input time.
    last_wheel: Option<f64>,
    /// The reader's scroll offset and content height last frame.
    page_scroll: (f32, f32),
    /// The note whose rendered text is all selected (Ctrl+A in the reader).
    read_select_all: Option<String>,
    /// Where the Edit/Split/Read control starts, so the right panel can line up with it.
    mode_seg_left: Option<f32>,
    scroll_accel: crate::scroll::Accel,
    tab_scroll_for: (usize, usize, u32),
    /// The editor's cursor as of the last frame, saved with the tab when another comes to the front.
    editor_cursor: usize,
    template_picker: Option<TemplatePicker>,
    /// Text to insert at the editor's cursor on the next frame (an expanded template).
    pending_insert: Option<String>,
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.scroll_accel.apply_now(raw);
        // egui only hears about Ctrl+V when the clipboard holds text. With just an image on it, the
        // key's release is all that arrives, so that is the cue to look for an image.
        // Files copied in a file manager arrive as file:// links: attach them instead of pasting text.
        if self.view == View::Note && self.open.is_some() {
            let mut files = Vec::new();
            raw.events.retain(|e| match e {
                egui::Event::Paste(text) => match file_uris(text) {
                    Some(paths) => {
                        files.extend(paths);
                        false
                    }
                    None => true,
                },
                _ => true,
            });
            if !files.is_empty() {
                self.last_text_paste = Some(Instant::now());
                self.pending_attach.extend(files);
            }
        }
        for e in &raw.events {
            match e {
                egui::Event::Paste(_) => self.last_text_paste = Some(Instant::now()),
                egui::Event::Key { key: Key::V, pressed: false, modifiers, .. }
                    if modifiers.command && self.last_text_paste.is_none_or(|t| t.elapsed() > Duration::from_millis(800)) =>
                {
                    self.image_paste_pending = true;
                }
                _ => {}
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_current();
        let session = self.session();
        self.settings.tabs = session.tabs;
        self.settings.active_tab = session.active_tab;
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_current();
        self.save_conflict_copy();
        self.rescue_unsaved();
        self.finish_copies();
    }
}

// ---------- helpers ----------

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = a.peek().copied().filter(char::is_ascii_digit) {
                    na.push(c);
                    a.next();
                }
                let mut nb = String::new();
                while let Some(c) = b.peek().copied().filter(char::is_ascii_digit) {
                    nb.push(c);
                    b.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

/// `~` and `~/...` name the home folder. (`~name` is someone else's, which isn't looked up: it
/// stays as typed rather than becoming the home folder with `name` stuck on.)
fn shellexpand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~")
        && (rest.is_empty() || rest.starts_with('/') || cfg!(windows) && rest.starts_with('\\'))
        && let Some(home) = dirs::home_dir()
    {
        return format!("{}{}", home.to_string_lossy(), rest);
    }
    p.to_string()
}

impl App {
    /// `dnd`: the Wayland drop listener's events, when there is one (see `main`).
    pub fn new(cc: &eframe::CreationContext, cli_vault: Option<PathBuf>, dnd: Option<crate::wayland_dnd::DndEvents>) -> Self {
        let settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default();
        #[allow(unused_mut)]
        let mut app = Self::with_settings(&cc.egui_ctx, settings, cli_vault);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            if let Some(d) = &dnd {
                d.attach(&cc.egui_ctx);
            }
            app.wayland_dnd = dnd;
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        let _ = dnd;
        app
    }

    fn with_settings(ctx: &egui::Context, mut settings: Settings, cli_vault: Option<PathBuf>) -> Self {
        settings.normalize();
        crate::theme::install_fonts(ctx);
        ctx.add_plugin(crate::render::LinkCursor::default());
        let themes = crate::theme::load_themes();
        let theme = make_theme(&settings, &themes);
        theme.apply(ctx);

        let vault_path = cli_vault
            .or_else(|| settings.vault.clone())
            .unwrap_or_else(|| dirs::document_dir().or_else(dirs::home_dir).unwrap_or_default().join("Musubi"));

        let mut app = App {
            vault: Vault::default(),
            theme,
            themes,
            theme_dirty: false,
            find: None,
            link_hover: None,
            preview: None,
            last_text_paste: None,
            image_paste_pending: false,
            pending_attach: Vec::new(),
            copies: Copies::default(),
            #[cfg(all(unix, not(target_os = "macos")))]
            wayland_dnd: None,
            viewing: None,
            drag_hover: false,
            settings,
            view: View::Home,
            open: None,
            history: vec![],
            hist_pos: 0,
            left_tab: LeftTab::Files,
            search_query: String::new(),
            search_results: vec![],
            focus_search: false,
            switcher: None,
            palette: None,
            complete: None,
            complete_click: None,
            edit_action: None,
            complete_dismissed: None,
            focus_title: false,
            focus_mode: false,
            dialog: None,
            graph: Graph::new(),
            tree: HashMap::new(),
            tree_rev: u64::MAX,
            reveal: None,
            editor_layout: Default::default(),
            pending_cursor: None,
            scroll_to_line: None,
            toasts: vec![],
            note_switched: Instant::now(),
            home_opened: Instant::now(),
            _watcher: None,
            fs_rx: None,
            rescan: None,
            rescan_again: false,
            window_focused: true,
            marked: Vec::new(),
            mark_anchor: None,
            tree_order: Vec::new(),
            mover: None,
            vim: Vim::default(),
            vim_set: None,
            vim_paste_frames: 0,
            editor_galley: None,
            vim_deferred: Vec::new(),
            settings_open: false,
            settings_tab: SettingsTab::Appearance,
            vimrc_text: String::new(),
            vimrc_saved: String::new(),
            vimrc_notes: Vec::new(),
            media: Default::default(),
            focus_seen: (false, None, View::Home, Mode::Read),
            refocus: 0,
            vault_pick: None,
            pdf_pick: None,
            tabs: Vec::new(),
            active_tab: 0,
            closed_tabs: Vec::new(),
            tab_scroll: 0.0,
            last_wheel: None,
            page_scroll: (0.0, 0.0),
            read_select_all: None,
            mode_seg_left: None,
            scroll_accel: Default::default(),
            tab_scroll_for: (usize::MAX, 0, 0),
            editor_cursor: 0,
            template_picker: None,
            pending_insert: None,
        };
        app.reload_vimrc();
        app.load_vault(ctx, vault_path);
        app.announce_rescued();
        app
    }

    /// The open vault's tabs, the one in front, and its last note.
    fn session(&self) -> VaultSession {
        let front = self.front_rel();
        let shows = |i: usize| if i == self.active_tab { front.clone() } else { self.tabs[i].rel.clone() };
        // Tabs on the home page aren't kept, so the front tab's place counts only those that are.
        let tabs: Vec<String> = (0..self.tabs.len()).filter_map(shows).collect();
        let before = (0..self.active_tab.min(self.tabs.len())).filter(|&i| shows(i).is_some()).count();
        let active_tab = before.min(tabs.len().saturating_sub(1));
        VaultSession { tabs, active_tab, last_note: self.settings.last_note.clone() }
    }

    pub(super) fn load_vault(&mut self, ctx: &egui::Context, path: PathBuf) {
        let canonical = crate::vault::canonical(&path).unwrap_or_else(|_| path.clone());
        // The saved path may be written another way (on Windows, with `\\?\` or a short name).
        let same_vault = self.settings.vault.as_ref().is_some_and(|v| *v == canonical || crate::vault::canonical(v).is_ok_and(|v| v == canonical));
        let loaded = !self.vault.root.as_os_str().is_empty();
        if loaded && self.vault.root == canonical {
            return;
        }
        // Starter notes go only into a folder the app makes, or one that is empty: never among
        // someone's own files.
        let new_folder = std::fs::read_dir(&path).map_or(true, |mut d| d.next().is_none());
        match Vault::open(path) {
            Ok(v) => {
                if !self.leave_note() {
                    return;
                }
                // Remember where the vault being left was, and take out the one being opened's.
                if loaded {
                    let key = self.vault.root.to_string_lossy().into_owned();
                    let session = self.session();
                    self.settings.sessions.insert(key, session);
                } else if !same_vault && let Some(old) = &self.settings.vault {
                    // Started on another vault (from the command line): keep the saved one's tabs.
                    let s = VaultSession {
                        tabs: std::mem::take(&mut self.settings.tabs),
                        active_tab: self.settings.active_tab,
                        last_note: self.settings.last_note.take(),
                    };
                    self.settings.sessions.insert(old.to_string_lossy().into_owned(), s);
                }
                if !same_vault {
                    let s = self.settings.sessions.remove(&*v.root.to_string_lossy()).unwrap_or_default();
                    self.settings.tabs = s.tabs;
                    self.settings.active_tab = s.active_tab;
                    self.settings.last_note = s.last_note;
                } else {
                    self.settings.sessions.remove(&*v.root.to_string_lossy());
                }
                if !self.settings.vaults.contains(&v.root) {
                    self.settings.vaults.push(v.root.clone());
                }
                if !v.unreadable.is_empty() {
                    let n = v.unreadable.len();
                    let what = if n == 1 { format!("“{}”", v.unreadable[0]) } else { format!("{n} notes, such as “{}”,", v.unreadable[0]) };
                    self.toast_error(format!("Couldn't read {what} so they're listed as plain files and left alone"));
                }
                self.vault = v;
                // A read of the last vault still running isn't this one's.
                self.rescan = None;
                self.rescan_again = false;
                self.open = None;
                self.viewing = None;
                self.history.clear();
                self.hist_pos = 0;
                self.tabs.clear();
                self.closed_tabs.clear();
                self.active_tab = 0;
                self.graph = Graph::new();
                self.media.clear();
                // A new vault's revision can equal the old one's, so the tree must be rebuilt
                // by hand, and nothing picked in the old vault's tree may carry over.
                self.tree.clear();
                self.tree_rev = u64::MAX;
                self.tree_order.clear();
                self.marked.clear();
                self.mark_anchor = None;
                self.reveal = None;
                self.mover = None;
                self.settings.vault = Some(self.vault.root.clone());
                if new_folder {
                    crate::welcome::seed(&mut self.vault);
                }
                self.start_watcher(ctx);
                self.run_search();
                let last = self.settings.last_note.clone();
                let first = last
                    .filter(|l| self.vault.notes.contains_key(l))
                    .or_else(|| self.vault.resolve("Welcome"))
                    .or_else(|| self.vault.notes.keys().next().cloned());
                // Bring back the tabs from last time, with a new tab in front on the home page,
                // as its name in the strip says.
                let saved: Vec<String> = self.settings.tabs.iter().filter(|r| self.vault.has(r)).cloned().collect();
                if saved.is_empty() {
                    if let Some(rel) = first {
                        self.open_note(&rel, true);
                    }
                } else {
                    self.tabs = saved.into_iter().map(|r| Tab { rel: Some(r), ..Default::default() }).collect();
                    self.tabs.push(Tab::default());
                    self.active_tab = self.tabs.len() - 1;
                }
                self.go_home();
            }
            Err(e) => self.toast_error(format!("Could not open vault: {e}")),
        }
    }

    /// Opens the system's folder picker to add a vault. It runs on its own thread, so the
    /// window keeps drawing; `poll_vault_pick` opens the folder once one is chosen.
    pub(super) fn pick_vault_folder(&mut self, ctx: &egui::Context) {
        if self.vault_pick.is_some() {
            return;
        }
        let start = self.vault.root.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| self.vault.root.clone());
        // Made here: on macOS the dialog has to be created on the main thread.
        let pick = rfd::AsyncFileDialog::new().set_title("Choose a folder for your notes").set_directory(start).pick_folder();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let folder = pollster::block_on(pick).map(|f| f.path().to_path_buf());
            let _ = tx.send(folder);
            ctx.request_repaint();
        });
        self.vault_pick = Some(rx);
    }

    fn poll_vault_pick(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.vault_pick else { return };
        match rx.try_recv() {
            Ok(Some(folder)) => {
                self.vault_pick = None;
                self.load_vault(ctx, folder);
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.vault_pick = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    fn start_watcher(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            // Opening a file is reported too, and reading a changed file opens it: passing those
            // on would make every reload trigger another one, forever.
            if res.as_ref().is_ok_and(|e| matches!(e.kind, notify::EventKind::Access(_))) {
                return;
            }
            let _ = tx.send(res);
            ctx.request_repaint_after(Duration::from_millis(50));
        });
        match watcher {
            Ok(mut w) => match w.watch(&self.vault.root, notify::RecursiveMode::Recursive) {
                Ok(()) => {
                    self._watcher = Some(w);
                    self.fs_rx = Some(rx);
                }
                // Most often the system's limit on watched folders (inotify's
                // max_user_watches), which a big vault can reach.
                Err(e) => {
                    self._watcher = None;
                    self.fs_rx = None;
                    self.toast_error(format!("Changes made outside Musubi won't show until it restarts: {e}"));
                }
            },
            Err(e) => {
                // Not the last vault's watcher either: its events are for other files.
                self._watcher = None;
                self.fs_rx = None;
                self.toast_error(format!("File watching unavailable: {e}"));
            }
        }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toasts.push(Toast { text: msg.into(), error: false, born: Instant::now() });
    }

    fn toast_error(&mut self, msg: impl Into<String>) {
        let text = msg.into();
        // The same error again (a save retried, say) while it is still on screen: once is enough.
        if self.toasts.iter().any(|t| t.error && t.text == text) {
            return;
        }
        self.toasts.push(Toast { text, error: true, born: Instant::now() });
    }

    // ---------- navigation ----------

    fn go_home(&mut self) {
        if self.view != View::Home {
            self.home_opened = Instant::now();
        }
        self.view = View::Home;
        self.complete = None;
    }

    fn show_note_view(&mut self) {
        if self.view != View::Note {
            self.note_switched = Instant::now();
        }
        self.view = View::Note;
    }

    /// The note or file the front tab shows.
    fn front_rel(&self) -> Option<String> {
        self.open.as_ref().map(|o| o.rel.clone()).or_else(|| self.viewing.clone())
    }

    /// Back from home or the graph to the front tab's note or file, if it has one.
    fn show_front_view(&mut self) -> bool {
        if self.open.is_some() {
            self.show_note_view();
        } else if self.viewing.is_some() {
            self.view = View::File;
        } else {
            return false;
        }
        true
    }

    fn toggle_graph(&mut self) {
        if self.view == View::Graph {
            if !self.show_front_view() {
                self.go_home()
            }
        } else {
            self.view = View::Graph;
        }
    }

    // ---------- note operations ----------

    /// One frame of the whole UI.
    /// A popup, palette or dialog is open over the page.
    fn popup_open(&self) -> bool {
        self.switcher.is_some()
            || self.dialog.is_some()
            || self.palette.is_some()
            || self.mover.is_some()
            || self.template_picker.is_some()
            || self.settings_open
    }

    /// Gives the editor the keyboard back after a popup closes, and when a note opens or the
    /// editor comes up, unless a text field took it (a new note's title, the search box).
    /// Without this, vim's keys did nothing until the note was clicked.
    fn refocus_editor(&mut self, ctx: &egui::Context) {
        let popup = self.popup_open();
        let seen = (popup, self.open.as_ref().map(|o| o.rel.clone()), self.view, self.settings.mode);
        let closed = self.focus_seen.0 && !popup;
        let switched = seen.1 != self.focus_seen.1 || seen.2 != self.focus_seen.2 || seen.3 != self.focus_seen.3;
        let editor = Id::unique(EDITOR_ID);
        // One text box shows every note, so its caret is the last note's: forget it for another
        // note, unless the caret was asked for (a restored tab, a jump to a line).
        if seen.1 != self.focus_seen.1
            && self.pending_cursor.is_none()
            && let Some(mut state) = egui::TextEdit::load_state(ctx, editor)
        {
            state.cursor.set_char_range(None);
            state.store(ctx, editor);
        }
        if !popup && (closed || switched) {
            // A closed popup's text box keeps the focus until the end of this frame, and a
            // title field asks for it during this frame: decide on the next.
            self.refocus = 2;
        }
        self.focus_seen = seen;
        if self.refocus == 0 || popup {
            return;
        }
        self.refocus -= 1;
        if self.refocus > 0 {
            ctx.request_repaint();
            return;
        }
        let shown = self.view == View::Note && self.open.is_some() && self.settings.mode != Mode::Read;
        let text_field = ctx.memory(|m| m.focused()).is_some_and(|f| f != editor && egui::TextEdit::load_state(ctx, f).is_some());
        if shown && !text_field {
            ctx.memory_mut(|m| m.request_focus(editor));
            // Without a caret, the text box would put it at the end of the note (on the empty
            // last line, where vim's keys do nothing): start at the top, as vim does.
            let mut state = egui::TextEdit::load_state(ctx, editor).unwrap_or_default();
            if state.cursor.char_range().is_none() && self.pending_cursor.is_none() {
                state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(0))));
                state.store(ctx, editor);
                self.vim.cursor = 0;
                self.vim_set = None;
            }
        }
    }

    fn frame(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        self.scroll_accel.request_repaint(ctx);
        if std::mem::take(&mut self.theme_dirty) {
            self.rebuild_theme(ctx);
        }
        self.process_fs_events(ctx);
        self.poll_vault_pick(ctx);
        self.poll_pdf_pick();
        self.refocus_editor(ctx);
        if !self.popup_open() {
            self.shortcuts(ctx);
        }

        // Writes are batched: a pause in typing, a long typing run, or the window losing focus.
        // Switching notes, Ctrl+S and quitting also save.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
        let blurred = self.window_focused && !focused;
        self.window_focused = focused;
        if let Some(o) = &self.open
            && o.dirty
        {
            let pause = Duration::from_secs(self.settings.save_delay.max(1) as u64);
            let idle = pause.saturating_sub(o.last_edit.elapsed());
            let max = SAVE_MAX_DELAY.max(pause).saturating_sub(o.dirty_since.elapsed());
            let retry = o.retry_at.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()));
            if !retry.is_zero() {
                ctx.request_repaint_after(retry);
            } else if blurred || idle.is_zero() || max.is_zero() {
                self.save_current();
            } else {
                ctx.request_repaint_after(idle.min(max));
            }
        }

        // Panel order matters: outermost first.
        self.ribbon(ui);
        self.tab_bar(ui);
        self.toolbar(ui);
        let below_toolbar = ui.available_rect_before_wrap();
        self.left_panel(ui);
        self.right_panel(ui);
        self.panel_corners(ui, below_toolbar);
        self.central(ui);
        self.preview_ui(ctx);
        self.attachments(ctx);
        self.completion_popup(ctx);
        self.switcher_ui(ctx);
        self.mover_ui(ctx);
        self.palette_ui(ctx);
        self.template_ui(ctx);
        self.settings_ui(ctx);
        self.dialog_ui(ctx);
        self.toasts_ui(ctx);

        if ctx.input(|i| i.viewport().close_requested()) {
            self.commit_title();
            self.save_current();
        }
        self.close_after_copies(ctx);
        self.scroll_bar_visibility(ctx);
    }

    /// Scroll bars show while the wheel scrolls, and fade a moment after it stops; dragging or
    /// hovering the bar itself shows it too (egui's "interact" opacity). Only the pointer being
    /// over a scroll area doesn't. egui would show them then, and keep them until the pointer
    /// leaves, so the opacity it uses for that follows the wheel instead. Set for next frame:
    /// this frame's Uis already copied the style.
    fn scroll_bar_visibility(&mut self, ctx: &egui::Context) {
        const HOLD: f64 = 0.6;
        let (now, wheel) = ctx.input(|i| {
            let wheel = i.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { modifiers, .. } if !modifiers.ctrl && !modifiers.command));
            (i.time, wheel)
        });
        if wheel {
            self.last_wheel = Some(now);
        }
        let since = self.last_wheel.map_or(f64::INFINITY, |t| now - t);
        if since < HOLD {
            ctx.request_repaint_after(Duration::from_secs_f64(HOLD - since));
        }
        let shown = ctx.animate_value_with_time(Id::unique("scroll-bars-wheel"), if since < HOLD { 1.0 } else { 0.0 }, 0.25);
        let solid = egui::style::ScrollStyle::solid();
        let (handle, background) = (solid.active_handle_opacity * shown, solid.active_background_opacity * shown);
        if ctx.global_style().spacing.scroll.active_handle_opacity != handle {
            ctx.global_style_mut(|s| {
                s.spacing.scroll.active_handle_opacity = handle;
                s.spacing.scroll.active_background_opacity = background;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_folder_expands_only_alone_or_before_a_slash() {
        let home = dirs::home_dir().unwrap().to_string_lossy().into_owned();
        assert_eq!(shellexpand_home("~"), home);
        assert_eq!(shellexpand_home("~/notes"), format!("{home}/notes"));
        assert_eq!(shellexpand_home("~other/notes"), "~other/notes");
        assert_eq!(shellexpand_home("/x/~"), "/x/~");
    }

    /// Scroll bars stay hidden while the pointer only rests over a scroll area, show while the
    /// wheel scrolls, and fade out once it stops.
    #[test]
    fn scroll_bars_show_while_the_wheel_scrolls() {
        let dir = std::env::temp_dir().join(format!("rn-scroll-bars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 800.0));
        let frame = |app: &mut App, t: f64, wheel: bool| {
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(600.0, 400.0))];
            if wheel {
                events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, -20.0),
                    modifiers: Default::default(),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                });
            }
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(t), events, ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
            ctx.global_style().spacing.scroll.active_handle_opacity
        };
        let mut t = 0.0;
        // Resting over the page: hidden.
        for _ in 0..30 {
            t += 1.0 / 30.0;
            assert_eq!(frame(&mut app, t, false), 0.0);
        }
        // Scrolling: shown.
        for _ in 0..10 {
            t += 1.0 / 30.0;
            frame(&mut app, t, true);
        }
        assert!(frame(&mut app, t + 0.01, false) > 0.5);
        // Stopped: gone again a moment later, though the pointer is still over the page.
        let mut last = 1.0;
        for _ in 0..40 {
            t += 1.0 / 30.0;
            last = frame(&mut app, t, false);
        }
        assert_eq!(last, 0.0);
        // Ctrl+wheel zooms; it doesn't show them.
        let input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(t + 0.1),
            events: vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0.0, -20.0),
                modifiers: egui::Modifiers::CTRL,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            }],
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
        assert_eq!(frame(&mut app, t + 0.5, false), 0.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn natural_sort() {
        let mut v = vec!["Note 10", "note 2", "Note 1", "Apple"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["Apple", "Note 1", "note 2", "Note 10"]);
    }

    /// Tabs from last time come back with a new tab in front, on the home page; with none,
    /// there's no strip and the app starts on the home page too. At exit, tabs on the home page
    /// aren't kept, and the front tab is still the one that was in front.
    #[test]
    fn restored_tabs_come_back_behind_a_new_tab() {
        let dir = std::env::temp_dir().join(format!("rn-restore-tabs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["A", "B", "C"] {
            std::fs::write(dir.join(format!("{n}.md")), n).unwrap();
        }
        let ctx = egui::Context::default();
        let tabs = vec!["A.md".to_string(), "B.md".to_string(), "C.md".to_string()];
        let settings = Settings { vault: Some(dir.clone()), tabs, active_tab: 1, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        assert_eq!((app.view, app.active_tab, app.tabs.len()), (View::Home, 3, 4));
        assert!(app.open.is_none());
        assert_eq!(app.tab_shows(3).0, None);
        assert_eq!(app.tab_shows(0).0.as_deref(), Some("A.md"));
        app.activate_tab(1);
        assert_eq!(app.open.as_ref().unwrap().rel, "B.md");
        // Home shows the home page in the front tab, named so; Back brings the note back.
        app.run(&ctx, Cmd::Home);
        assert_eq!((app.view, app.tab_shows(1).0), (View::Home, None));
        app.go_back();
        assert_eq!((app.view, app.tab_shows(1).0.as_deref()), (View::Note, Some("B.md")));
        // The new tab, on the home page, is left out at exit; B stays in front.
        let s = app.session();
        assert_eq!((s.tabs.len(), s.tabs[s.active_tab].as_str()), (3, "B.md"));
        // A home-page tab before the front one doesn't shift which one that is.
        app.tabs.insert(0, Tab::default());
        app.active_tab = 2;
        let s = app.session();
        assert_eq!(s.tabs[s.active_tab], "B.md");

        let settings = Settings { vault: Some(dir.clone()), last_note: Some("C.md".into()), ..Default::default() };
        let app = App::with_settings(&ctx, settings, None);
        // (One tab, for the note loaded behind the home page: the strip shows from two.)
        assert_eq!((app.view, app.tabs.len()), (View::Home, 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn link_under_cursor() {
        let s = "a [[One|x]] b [[Two]]";
        assert_eq!(link_at(s, 5).as_deref(), Some("One"));
        assert_eq!(link_at(s, 17).as_deref(), Some("Two"));
        assert_eq!(link_at(s, 12), None);
        // An unclosed `[[` before a link isn't part of it.
        let s = "[[ foo [[Bar]] z";
        assert_eq!(link_at(s, 3), None);
        assert_eq!(link_at(s, 10).as_deref(), Some("Bar"));
    }

    #[test]
    fn commands_have_labels() {
        for c in Cmd::all() {
            assert!(!c.label().is_empty());
        }
    }
}
