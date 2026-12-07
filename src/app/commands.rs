//! Commands: the palette, keyboard shortcuts, and editor actions.

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Cmd {
    Home,
    NewNote,
    NewFolder,
    Daily,
    Switcher,
    Search,
    Graph,
    Focus,
    Edit,
    Split,
    Read,
    LeftPanel,
    RightPanel,
    Theme,
    Accent(Accent),
    FontUp,
    FontReset,
    FontDown,
    OpenVault,
    /// Open a vault by typing its path, for systems without a folder picker.
    OpenVaultPath,
    RevealVault,
    ToggleVim,
    ToggleJk,
    VimMappings,
    Settings,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    ReopenTab,
    InsertTemplate,
    NewFromTemplate,
    Bookmark,
    Bookmarks,
    Find,
    Replace,
    ExportPdf,
    AttachFile,
    Format(EditAction),
}

impl Cmd {
    pub(super) fn all() -> Vec<Cmd> {
        let mut v = vec![
            Cmd::NewNote,
            Cmd::Daily,
            Cmd::Switcher,
            Cmd::Search,
            Cmd::Home,
            Cmd::Graph,
            Cmd::Focus,
            Cmd::Edit,
            Cmd::Split,
            Cmd::Read,
            Cmd::LeftPanel,
            Cmd::RightPanel,
            Cmd::Theme,
            Cmd::NewTab,
            Cmd::CloseTab,
            Cmd::NextTab,
            Cmd::PrevTab,
            Cmd::ReopenTab,
            Cmd::InsertTemplate,
            Cmd::NewFromTemplate,
            Cmd::Bookmark,
            Cmd::Bookmarks,
            Cmd::Find,
            Cmd::Replace,
            Cmd::ExportPdf,
            Cmd::AttachFile,
        ];
        v.extend(Accent::ALL.iter().map(|a| Cmd::Accent(*a)));
        v.extend([
            Cmd::FontUp,
            Cmd::FontDown,
            Cmd::FontReset,
            Cmd::NewFolder,
            Cmd::OpenVault,
            Cmd::OpenVaultPath,
            Cmd::RevealVault,
            Cmd::ToggleVim,
            Cmd::ToggleJk,
            Cmd::VimMappings,
            Cmd::Settings,
        ]);
        let edits = EditAction::FORMAT.iter().chain(EditAction::PARAGRAPH.iter()).chain(EditAction::INSERT.iter());
        v.extend(edits.map(|(a, _, _)| Cmd::Format(*a)));
        v
    }

    pub(super) fn label(self) -> String {
        match self {
            Cmd::Home => "Go to home".into(),
            Cmd::NewNote => "Create new note".into(),
            Cmd::NewFolder => "Create new folder".into(),
            Cmd::Daily => "Open today's daily note".into(),
            Cmd::Switcher => "Quick switcher: find a note".into(),
            Cmd::Search => "Search all notes".into(),
            Cmd::Graph => "Open graph view".into(),
            Cmd::Focus => "Toggle focus mode".into(),
            Cmd::Edit => "Editing view".into(),
            Cmd::Split => "Split view (source + preview)".into(),
            Cmd::Read => "Reading view".into(),
            Cmd::LeftPanel => "Toggle left sidebar".into(),
            Cmd::RightPanel => "Toggle right panel".into(),
            Cmd::Theme => "Toggle light / dark theme".into(),
            Cmd::Accent(a) => format!("Accent color: {}", a.name()),
            Cmd::FontUp => "Increase font size".into(),
            Cmd::FontDown => "Decrease font size".into(),
            Cmd::FontReset => "Reset font size".into(),
            Cmd::OpenVault => "Add or open a vault…".into(),
            Cmd::OpenVaultPath => "Open a vault by typing its path…".into(),
            Cmd::RevealVault => "Show vault folder in file manager".into(),
            Cmd::ToggleVim => "Toggle Vim key bindings".into(),
            Cmd::ToggleJk => "Vim: toggle jk to leave insert mode".into(),
            Cmd::VimMappings => "Vim: edit key mappings (vimrc)".into(),
            Cmd::Settings => "Open settings".into(),
            Cmd::NewTab => "New tab".into(),
            Cmd::CloseTab => "Close tab".into(),
            Cmd::NextTab => "Go to next tab".into(),
            Cmd::PrevTab => "Go to previous tab".into(),
            Cmd::ReopenTab => "Reopen closed tab".into(),
            Cmd::InsertTemplate => "Templates: insert template".into(),
            Cmd::NewFromTemplate => "Templates: create new note from template".into(),
            Cmd::Bookmark => "Bookmark this note (or remove its bookmark)".into(),
            Cmd::Bookmarks => "Show bookmarks".into(),
            Cmd::Find => "Find in this note".into(),
            Cmd::Replace => "Find and replace in this note".into(),
            Cmd::ExportPdf => "Export this note to PDF".into(),
            Cmd::AttachFile => "Insert file from disk…".into(),
            Cmd::Format(a) => a.describe().1,
        }
    }

    pub(super) fn shortcut(self) -> &'static str {
        match self {
            Cmd::Home => "Ctrl+Shift+H",
            Cmd::NewNote => "Ctrl+N",
            Cmd::Daily => "Ctrl+D",
            Cmd::Switcher => "Ctrl+O",
            Cmd::Search => "Ctrl+Shift+F",
            Cmd::Graph => "Ctrl+G",
            Cmd::Focus => "Ctrl+.",
            Cmd::Edit | Cmd::Read => "Ctrl+E",
            Cmd::LeftPanel => "Ctrl+\\",
            Cmd::FontUp => "Ctrl+=",
            Cmd::FontDown => "Ctrl+-",
            Cmd::FontReset => "Ctrl+0",
            Cmd::Format(a) => a.shortcut(),
            Cmd::Settings => "Ctrl+,",
            Cmd::NewTab => "Ctrl+T",
            Cmd::CloseTab => "Ctrl+W",
            Cmd::NextTab => "Ctrl+Tab",
            Cmd::PrevTab => "Ctrl+Shift+Tab",
            Cmd::ReopenTab => "Ctrl+Shift+T",
            Cmd::InsertTemplate => "Alt+T",
            Cmd::Bookmark => "Ctrl+Shift+B",
            Cmd::Find => "Ctrl+F",
            Cmd::Replace => "Ctrl+H",
            _ => "",
        }
    }

    pub(super) fn icon(self) -> Icon {
        match self {
            Cmd::Home => Icon::Home,
            Cmd::NewNote => Icon::Plus,
            Cmd::NewFolder => Icon::FolderPlus,
            Cmd::Daily => Icon::Calendar,
            Cmd::Switcher => Icon::Files,
            Cmd::Search => Icon::Search,
            Cmd::Graph => Icon::Graph,
            Cmd::Focus => Icon::Focus,
            Cmd::Edit => Icon::Edit,
            Cmd::Split => Icon::Split,
            Cmd::Read => Icon::Book,
            Cmd::LeftPanel => Icon::PanelLeft,
            Cmd::RightPanel => Icon::PanelRight,
            Cmd::Theme => Icon::Sun,
            Cmd::Accent(_) => Icon::Palette,
            Cmd::FontUp | Cmd::FontDown | Cmd::FontReset => Icon::Edit,
            Cmd::OpenVault | Cmd::OpenVaultPath | Cmd::RevealVault => Icon::Folder,
            Cmd::ToggleVim | Cmd::ToggleJk | Cmd::VimMappings => Icon::Keyboard,
            Cmd::Settings => Icon::Settings,
            Cmd::NewTab | Cmd::ReopenTab => Icon::Plus,
            Cmd::CloseTab => Icon::Close,
            Cmd::NextTab | Cmd::PrevTab => Icon::Files,
            Cmd::InsertTemplate | Cmd::NewFromTemplate => Icon::Insert,
            Cmd::Bookmark | Cmd::Bookmarks => Icon::Star,
            Cmd::Find => Icon::Search,
            Cmd::Replace => Icon::Replace,
            Cmd::ExportPdf => Icon::Pdf,
            Cmd::AttachFile => Icon::Image,
            Cmd::Format(a) => a.describe().0,
        }
    }
}

pub(super) struct Palette {
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) results: Vec<Cmd>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum EditAction {
    Wrap(&'static str),
    Lines(LineKind),
    Block(BlockKind),
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl EditAction {
    /// Formatting actions offered in the command palette and the editor's menu.
    pub(super) const FORMAT: [(EditAction, Icon, &'static str); 6] = [
        (EditAction::Wrap("**"), Icon::Bold, "Bold"),
        (EditAction::Wrap("*"), Icon::Italic, "Italic"),
        (EditAction::Wrap("~~"), Icon::Strike, "Strikethrough"),
        (EditAction::Wrap("=="), Icon::Highlight, "Highlight"),
        (EditAction::Wrap("`"), Icon::Code, "Inline code"),
        (EditAction::Wrap("[["), Icon::Link, "Link to note"),
    ];
    pub(super) const PARAGRAPH: [(EditAction, Icon, &'static str); 7] = [
        (EditAction::Lines(LineKind::Bullet), Icon::ListBullets, "Bullet list"),
        (EditAction::Lines(LineKind::Numbered), Icon::ListNumbers, "Numbered list"),
        (EditAction::Lines(LineKind::Task), Icon::Task, "Task list"),
        (EditAction::Lines(LineKind::Heading(1)), Icon::H1, "Heading 1"),
        (EditAction::Lines(LineKind::Heading(2)), Icon::H2, "Heading 2"),
        (EditAction::Lines(LineKind::Heading(3)), Icon::H3, "Heading 3"),
        (EditAction::Lines(LineKind::Quote), Icon::Quote, "Quote"),
    ];
    pub(super) const INSERT: [(EditAction, Icon, &'static str); 4] = [
        (EditAction::Block(BlockKind::Table), Icon::Table, "Table"),
        (EditAction::Block(BlockKind::CodeBlock), Icon::CodeBlock, "Code block"),
        (EditAction::Block(BlockKind::Callout), Icon::Callout, "Callout"),
        (EditAction::Block(BlockKind::Divider), Icon::Divider, "Divider"),
    ];

    pub(super) fn shortcut(self) -> &'static str {
        match self {
            EditAction::Wrap("**") => "Ctrl+B",
            EditAction::Wrap("*") => "Ctrl+I",
            EditAction::Wrap("[[") => "Ctrl+K",
            _ => "",
        }
    }

    pub(super) fn describe(self) -> (Icon, String) {
        let all = Self::FORMAT.iter().chain(Self::PARAGRAPH.iter()).chain(Self::INSERT.iter());
        for (a, icon, label) in all {
            if *a == self {
                let verb = match self {
                    EditAction::Wrap(_) => "Format",
                    EditAction::Lines(_) => "Toggle",
                    _ => "Insert",
                };
                return (*icon, format!("{verb}: {}", label.to_lowercase()));
            }
        }
        (Icon::Edit, String::new())
    }
}

impl App {
    pub(super) fn run(&mut self, ctx: &egui::Context, cmd: Cmd) {
        match cmd {
            Cmd::Home => self.go_home(),
            Cmd::NewNote => {
                let folder = self.current_folder();
                self.new_note_in(&folder, "Untitled");
            }
            Cmd::NewFolder => self.dialog = Some(Dialog::NewFolder { parent: String::new(), input: String::new() }),
            Cmd::Daily => self.open_daily(),
            Cmd::Bookmark => {
                if let Some(rel) = self.open.as_ref().filter(|_| self.view == View::Note).map(|o| o.rel.clone()) {
                    self.toggle_bookmark(&rel);
                }
            }
            Cmd::Bookmarks => {
                self.settings.left_open = true;
                self.left_tab = LeftTab::Bookmarks;
            }
            Cmd::Find => self.open_find(ctx, false),
            Cmd::Replace => self.open_find(ctx, true),
            Cmd::ExportPdf => self.export_pdf(ctx),
            Cmd::AttachFile => {
                if self.open.is_some() {
                    self.show_note_view();
                    let start = dirs::home_dir().map(|_| "~/".to_string()).unwrap_or_default();
                    self.dialog = Some(Dialog::Attach { input: start });
                }
            }
            Cmd::Switcher => self.open_switcher(),
            Cmd::Search => {
                self.settings.left_open = true;
                self.focus_mode = false;
                self.left_tab = LeftTab::Search;
                self.focus_search = true;
            }
            Cmd::Graph => self.toggle_graph(),
            Cmd::Focus => {
                self.focus_mode = !self.focus_mode;
                if self.focus_mode {
                    if self.open.is_some() {
                        self.show_note_view();
                    }
                    self.toast("Focus mode · Ctrl+. or Esc to exit");
                }
            }
            Cmd::Edit | Cmd::Split | Cmd::Read => {
                self.settings.mode = match cmd {
                    Cmd::Edit => Mode::Edit,
                    Cmd::Split => Mode::Split,
                    _ => Mode::Read,
                };
                if self.open.is_some() {
                    self.show_note_view();
                }
            }
            Cmd::LeftPanel => self.settings.left_open = !self.settings.left_open,
            Cmd::RightPanel => self.settings.right_open = !self.settings.right_open,
            Cmd::Theme => {
                self.settings.dark = !self.settings.dark;
                self.rebuild_theme(ctx);
            }
            Cmd::Accent(a) => {
                self.settings.accent = a;
                self.settings.accent_rgb = None;
                self.settings.scheme_accent = false;
                self.rebuild_theme(ctx);
            }
            Cmd::FontUp => self.set_font_size(ctx, self.theme.font_size + 1.0),
            Cmd::FontDown => self.set_font_size(ctx, self.theme.font_size - 1.0),
            Cmd::FontReset => self.set_font_size(ctx, Settings::default().font_size),
            Cmd::OpenVault => self.pick_vault_folder(ctx),
            Cmd::OpenVaultPath => self.dialog = Some(Dialog::OpenVault { input: self.vault.root.to_string_lossy().into_owned() }),
            Cmd::RevealVault => open_external(&self.vault.root.to_string_lossy()),
            Cmd::ToggleVim => {
                self.settings.vim = !self.settings.vim;
                if let Some(o) = &self.open {
                    self.vim.force_normal(&o.buffer);
                }
                self.toast(if self.settings.vim { "Vim key bindings on · Esc for normal mode, i to type" } else { "Vim key bindings off" });
            }
            Cmd::Settings => self.settings_open = true,
            Cmd::VimMappings => {
                self.settings_open = true;
                self.settings_tab = SettingsTab::Vim;
            }
            Cmd::ToggleJk => {
                self.settings.vim_jk = !self.settings.vim_jk;
                self.toast(if self.settings.vim_jk { "Typing jk now leaves insert mode" } else { "jk is plain text again" });
            }
            Cmd::NewTab => {
                self.new_tab(None);
            }
            Cmd::CloseTab => self.close_tab(self.active_tab),
            Cmd::NextTab | Cmd::PrevTab if self.tabs.len() > 1 => {
                let n = self.tabs.len();
                let step = if cmd == Cmd::NextTab { 1 } else { n - 1 };
                self.activate_tab((self.active_tab + step) % n);
            }
            Cmd::NextTab | Cmd::PrevTab => {}
            Cmd::InsertTemplate | Cmd::NewFromTemplate => {
                let new_note = cmd == Cmd::NewFromTemplate || self.open.is_none();
                let results = self.template_results("");
                self.template_picker = Some(TemplatePicker { query: String::new(), selected: 0, results, new_note });
            }
            Cmd::ReopenTab => {
                if let Some(tab) = self.closed_tabs.pop() {
                    if !self.new_tab(None) {
                        self.closed_tabs.push(tab);
                        return;
                    }
                    let i = self.active_tab;
                    self.tabs[i] = tab;
                    self.load_tab(i);
                }
            }
            Cmd::Format(a) => {
                if self.open.is_some() {
                    if self.settings.mode == Mode::Read {
                        self.settings.mode = Mode::Edit;
                    }
                    self.show_note_view();
                    self.edit_action = Some(a);
                }
            }
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        let cmd = Modifiers::COMMAND;
        // Keys vim needs while the editor has focus: Esc, and Ctrl+D outside insert mode.
        let vim_focused = self.settings.vim && self.view == View::Note && ctx.memory(|m| m.has_focus(Id::unique(EDITOR_ID)));
        let vim_wants_esc = vim_focused && !self.vim.idle();
        let vim_wants_ctrl = vim_focused && self.vim.mode != vim::Mode::Insert;
        let sc = |m, k| KeyboardShortcut::new(m, k);
        let pressed = |s: KeyboardShortcut| ctx.input_mut(|i| i.consume_shortcut(&s));

        let mut run: Vec<Cmd> = Vec::new();
        if pressed(sc(cmd, Key::O)) {
            run.push(Cmd::Switcher);
        }
        if pressed(sc(cmd, Key::P)) {
            self.open_palette();
        }
        if pressed(sc(cmd, Key::Comma)) {
            run.push(Cmd::Settings);
        }
        if pressed(sc(cmd, Key::N)) {
            run.push(Cmd::NewNote);
        }
        if pressed(sc(cmd, Key::E)) {
            run.push(if self.settings.mode == Mode::Read { Cmd::Edit } else { Cmd::Read });
        }
        if pressed(sc(cmd | Modifiers::SHIFT, Key::F)) {
            run.push(Cmd::Search);
        }
        if pressed(sc(cmd | Modifiers::SHIFT, Key::H)) {
            run.push(Cmd::Home);
        }
        // Checked after their Shift variants: a plain Ctrl+F shortcut also matches Ctrl+Shift+F.
        // Vim keeps Ctrl+F (page down) outside insert mode and Ctrl+H (backspace) in it.
        if !vim_wants_ctrl && pressed(sc(cmd, Key::F)) {
            run.push(Cmd::Find);
        }
        if !vim_focused && pressed(sc(cmd, Key::H)) {
            run.push(Cmd::Replace);
        }
        if pressed(sc(cmd | Modifiers::SHIFT, Key::B)) {
            run.push(Cmd::Bookmark);
        }
        if pressed(sc(cmd, Key::G)) {
            run.push(Cmd::Graph);
        }
        if pressed(sc(cmd, Key::S)) {
            self.save_current();
        }
        if !vim_wants_ctrl && pressed(sc(cmd, Key::D)) {
            run.push(Cmd::Daily);
        }
        if pressed(sc(cmd, Key::Period)) {
            run.push(Cmd::Focus);
        }
        // Vim's insert mode uses Ctrl+W (delete a word) and Ctrl+T (indent).
        let vim_insert = vim_focused && self.vim.mode == vim::Mode::Insert;
        if !vim_insert && pressed(sc(cmd, Key::T)) {
            run.push(Cmd::NewTab);
        }
        if !vim_insert && pressed(sc(cmd, Key::W)) {
            run.push(Cmd::CloseTab);
        }
        if pressed(sc(cmd | Modifiers::SHIFT, Key::T)) {
            run.push(Cmd::ReopenTab);
        }
        if pressed(sc(Modifiers::ALT, Key::T)) {
            run.push(Cmd::InsertTemplate);
        }
        if pressed(sc(cmd | Modifiers::SHIFT, Key::Tab)) || pressed(sc(cmd, Key::PageUp)) {
            run.push(Cmd::PrevTab);
        }
        if pressed(sc(cmd, Key::Tab)) || pressed(sc(cmd, Key::PageDown)) {
            run.push(Cmd::NextTab);
        }
        let digits = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (i, k) in digits.into_iter().enumerate() {
            if self.tabs.len() > 1 && pressed(sc(cmd, k)) {
                // Ctrl+9 is always the last tab, as in browsers.
                self.activate_tab(if i == 8 { self.tabs.len() - 1 } else { i });
            }
        }
        if !self.marked.is_empty() && !vim_wants_esc && pressed(sc(Modifiers::NONE, Key::Escape)) {
            self.marked.clear();
            self.mark_anchor = None;
        }
        if self.focus_mode && self.complete.is_none() && !vim_wants_esc && pressed(sc(Modifiers::NONE, Key::Escape)) {
            self.focus_mode = false;
        }
        if pressed(sc(cmd, Key::Backslash)) {
            run.push(Cmd::LeftPanel);
        }
        if pressed(sc(Modifiers::ALT, Key::ArrowLeft)) {
            self.go_back();
        }
        if pressed(sc(Modifiers::ALT, Key::ArrowRight)) {
            self.go_forward();
        }
        if pressed(sc(cmd, Key::Equals)) || pressed(sc(cmd, Key::Plus)) {
            run.push(Cmd::FontUp);
        }
        if pressed(sc(cmd, Key::Minus)) {
            run.push(Cmd::FontDown);
        }
        if pressed(sc(cmd, Key::Num0)) {
            run.push(Cmd::FontReset);
        }
        for c in run {
            self.run(ctx, c);
        }
    }

    /// Whether `cmd` would do something now, so the palette offers it: commands on the open
    /// note only while one is showing, tab commands only when there are tabs to act on.
    pub(super) fn cmd_available(&self, cmd: Cmd) -> bool {
        let note = self.view == View::Note && self.open.is_some();
        match cmd {
            Cmd::Format(_) | Cmd::Find | Cmd::Replace | Cmd::ExportPdf | Cmd::AttachFile | Cmd::InsertTemplate | Cmd::Bookmark | Cmd::RightPanel => {
                note
            }
            Cmd::Edit => note && self.settings.mode != Mode::Edit,
            Cmd::Split => note && self.settings.mode != Mode::Split,
            Cmd::Read => note && self.settings.mode != Mode::Read,
            Cmd::NextTab | Cmd::PrevTab => self.tabs.len() > 1,
            Cmd::ReopenTab => !self.closed_tabs.is_empty(),
            Cmd::ToggleJk => self.settings.vim,
            _ => true,
        }
    }

    /// The commands the palette offers now, in its default order.
    fn palette_commands(&self) -> Vec<Cmd> {
        Cmd::all().into_iter().filter(|&c| self.cmd_available(c)).collect()
    }

    pub(super) fn open_palette(&mut self) {
        self.palette = Some(Palette { query: String::new(), selected: 0, results: self.palette_commands() });
        self.switcher = None;
    }

    pub(super) fn palette_ui(&mut self, ctx: &egui::Context) {
        if self.palette.is_none() {
            ctx.animate_bool_with_time(Id::unique(("palette", "open")), false, 0.0);
            return;
        }
        let (up, down, enter, _, esc) = Self::picker_keys(ctx);
        let t = self.theme.clone();
        let mut pal = self.palette.take().unwrap();
        let n = pal.results.len();
        if down && n > 0 {
            pal.selected = (pal.selected + 1) % n;
        }
        if up && n > 0 {
            pal.selected = (pal.selected + n - 1) % n;
        }
        let mut run: Option<Cmd> = None;
        let max_h = ctx.content_rect().height() * 0.5;
        let (_, outside) = self.picker_frame(ctx, "palette", |ui| {
            let changed = Self::picker_input(ui, &t, Icon::Command, &mut pal.query, "Type a command…").changed();
            if changed {
                // Filter before drawing, so the list never lags one keystroke behind.
                let q = pal.query.clone();
                let mut scored: Vec<(i32, Cmd)> =
                    self.palette_commands().into_iter().filter_map(|c| fuzzy::score(&q, &c.label()).map(|s| (s, c))).collect();
                scored.sort_by_key(|s| std::cmp::Reverse(s.0));
                pal.results = scored.into_iter().map(|(_, c)| c).collect();
                pal.selected = 0;
                ui.ctx().request_repaint();
            }
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, cmd) in pal.results.iter().enumerate() {
                    let selected = i == pal.selected;
                    let resp = Self::picker_row(ui, &t, Id::unique(("pal", i)), cmd.icon(), &cmd.label(), cmd.shortcut(), selected);
                    if selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        run = Some(*cmd);
                    }
                }
            });
        });
        if enter && run.is_none() {
            run = pal.results.get(pal.selected).copied();
        }
        if let Some(c) = run {
            self.run(ctx, c);
        } else if !(esc || outside) {
            self.palette = Some(pal);
        }
    }
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    #[test]
    fn the_palette_offers_what_applies_here() {
        let dir = std::env::temp_dir().join(format!("rn-palette-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A.md"), "text\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), mode: Mode::Edit, vim: false, ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        let bold = Cmd::Format(EditAction::FORMAT[0].0);
        app.go_home();
        app.open_palette();
        let offered = app.palette.as_ref().unwrap().results.clone();
        for c in [bold, Cmd::Find, Cmd::ExportPdf, Cmd::Edit, Cmd::Read, Cmd::NextTab, Cmd::ReopenTab, Cmd::ToggleJk] {
            assert!(!offered.contains(&c), "{c:?} offered on the home page");
        }
        assert!(offered.contains(&Cmd::NewNote) && offered.contains(&Cmd::Graph));
        app.open_note("A.md", true);
        app.open_palette();
        let offered = app.palette.as_ref().unwrap().results.clone();
        for c in [bold, Cmd::Find, Cmd::ExportPdf, Cmd::Read, Cmd::Split] {
            assert!(offered.contains(&c), "{c:?} not offered with a note open");
        }
        assert!(!offered.contains(&Cmd::Edit), "already editing");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
