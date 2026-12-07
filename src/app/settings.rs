//! Settings: what is stored between runs, the theme and vimrc, and the settings page.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    Appearance,
    Editor,
    Vim,
    Vault,
    Shortcuts,
}

impl SettingsTab {
    const ALL: [(SettingsTab, Icon, &'static str); 5] = [
        (SettingsTab::Appearance, Icon::Palette, "Appearance"),
        (SettingsTab::Editor, Icon::Edit, "Editor"),
        (SettingsTab::Vim, Icon::Keyboard, "Vim"),
        (SettingsTab::Vault, Icon::Folder, "Vault"),
        (SettingsTab::Shortcuts, Icon::Command, "Shortcuts"),
    ];
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub(super) vault: Option<PathBuf>,
    pub(super) dark: bool,
    pub(super) accent: Accent,
    pub(super) mode: Mode,
    pub(super) left_open: bool,
    pub(super) right_open: bool,
    pub(super) font_size: f32,
    pub(super) last_note: Option<String>,
    pub(super) vim: bool,
    /// In vim's insert mode, typing `jk` quickly goes back to normal mode.
    pub(super) vim_jk: bool,
    /// Keep note text to a comfortable reading width instead of filling the window.
    pub(super) readable_width: bool,
    /// Seconds without typing before a note is saved.
    pub(super) save_delay: u32,
    /// Notes open in tabs when the app was closed, and which tab was in front.
    pub(super) tabs: Vec<String>,
    pub(super) active_tab: usize,
    /// Folder whose notes are templates.
    pub(super) templates_folder: String,
    /// Note that new daily notes start from; empty for the built-in layout.
    pub(super) daily_template: String,
    /// Bookmarked notes, per vault (keyed by the vault's path), in the order they were added.
    pub(super) bookmarks: std::collections::BTreeMap<String, Vec<String>>,
    /// Custom theme file name (without `.theme`); empty for the built-in colors.
    pub(super) theme_name: String,
    /// An accent picked with the color picker, used instead of `accent`.
    pub(super) accent_rgb: Option<[u8; 3]>,
    /// The color scheme's own accent is in use: none was picked since the scheme was chosen.
    /// Only ever true with the default `accent` and no `accent_rgb` (see `normalize`).
    pub(super) scheme_accent: bool,
    /// Folder that pasted and dropped files are saved to.
    pub(super) attachment_folder: String,
    /// The file tree lists every file, not only notes and the file types the app knows.
    pub(super) show_all_files: bool,
    /// Every vault opened so far, in the order they were added. `vault` is the open one.
    pub(super) vaults: Vec<PathBuf>,
    /// The tabs and last note of each vault that isn't open (keyed by the vault's path), so
    /// switching back brings them back. The open vault's are in `tabs` and `last_note`.
    pub(super) sessions: std::collections::BTreeMap<String, VaultSession>,
    /// Files of edits rescued at an exit (see `rescue_unsaved`) that a start has already
    /// pointed out, so each is announced once rather than at every start.
    pub(super) rescued_seen: Vec<String>,
}

enum VaultAction {
    Switch,
    Forget,
    Reveal,
}

/// Where one vault was left: its tabs, the one in front, and the last note opened.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub(super) struct VaultSession {
    pub(super) tabs: Vec<String>,
    pub(super) active_tab: usize,
    pub(super) last_note: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            vault: None,
            dark: true,
            accent: Accent::default(),
            mode: Mode::Edit,
            left_open: true,
            right_open: true,
            font_size: 16.0,
            last_note: None,
            vim: false,
            vim_jk: true,
            readable_width: true,
            save_delay: 3,
            tabs: Vec::new(),
            active_tab: 0,
            templates_folder: "Templates".into(),
            daily_template: String::new(),
            bookmarks: Default::default(),
            theme_name: String::new(),
            accent_rgb: None,
            // Settings saved before this field existed: a scheme with the default accent used
            // the scheme's accent, which `normalize` keeps.
            scheme_accent: true,
            attachment_folder: "attachments".into(),
            show_all_files: false,
            vaults: Vec::new(),
            sessions: Default::default(),
            rescued_seen: Vec::new(),
        }
    }
}

impl Settings {
    /// Keeps `scheme_accent` consistent with the picked accent, including in settings saved
    /// before it existed, where any picked accent beat the scheme's.
    pub(super) fn normalize(&mut self) {
        if self.accent != Accent::default() || self.accent_rgb.is_some() {
            self.scheme_accent = false;
        }
    }

    /// The accent in use comes from the color scheme (which has one for this light/dark mode).
    pub(super) fn accent_from_scheme(&self, themes: &[crate::theme::ThemeFile]) -> bool {
        self.scheme_accent && themes.iter().any(|f| f.name == self.theme_name && f.color("accent", self.dark).is_some())
    }
}

/// What a new vimrc starts as: everything commented out.
pub(super) const VIMRC_TEMPLATE: &str = r#"" Key mappings for Musubi, written like a vimrc.
" Supported: map, noremap and their n/x/v/o/i/c and unmap/mapclear forms,
" let mapleader, set, and source.
"
" let mapleader = " "
" nnoremap <leader>w :w<CR>
" nnoremap j gj
" nnoremap k gk
" inoremap jj <Esc>
" source ~/.vimrc
"
" Without these lines the editor starts with settings made for notes.
" Uncomment them for stock Vim behaviour:
" set clipboard=          " yanks stay in Vim's registers; "+y reaches the clipboard
" set noignorecase nosmartcase
" set noautoindent
" set formatoptions-=ro   " Enter, o and O don't continue lists
"#;

pub(super) fn make_theme(settings: &Settings, themes: &[crate::theme::ThemeFile]) -> Theme {
    let accent = settings.accent_rgb.map_or(settings.accent.color(), |[r, g, b]| egui::Color32::from_rgb(r, g, b));
    let file = themes.iter().find(|f| f.name == settings.theme_name);
    let mut t = Theme::new(settings.dark, accent, settings.font_size, file);
    // A theme's accent gives way to one the user picked after choosing the theme.
    if file.is_some() && !settings.scheme_accent {
        let picked = Theme::new(settings.dark, accent, settings.font_size, None);
        t.accent = picked.accent;
        t.accent_solid = picked.accent_solid;
        t.link = crate::theme::ensure_contrast(accent, t.bg, if t.dark { egui::Color32::WHITE } else { egui::Color32::BLACK }, 4.6);
    }
    t
}

/// Where the vimrc lives: `~/.config/musubi/vimrc`, or under $XDG_CONFIG_HOME.
pub(super) fn vimrc_path() -> Option<PathBuf> {
    crate::config_dir().map(|d| d.join("musubi").join("vimrc"))
}

/// Reads a file named in a vimrc, expanding `~`.
pub(super) fn read_vim_file(name: &str) -> Option<String> {
    let path = match name.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => PathBuf::from(name),
    };
    std::fs::read_to_string(path).ok()
}

impl App {
    /// Reads the vimrc from disk and runs it from scratch. A missing file means no mappings.
    pub(super) fn reload_vimrc(&mut self) {
        let text = vimrc_path().and_then(|p| std::fs::read_to_string(p).ok());
        self.vimrc_notes = self.vim.load_config(text.as_deref().unwrap_or(""), &read_vim_file);
        self.vimrc_saved = text.unwrap_or_else(|| VIMRC_TEMPLATE.to_string());
        self.vimrc_text = self.vimrc_saved.clone();
    }

    pub(super) fn save_vimrc(&mut self) {
        let Some(path) = vimrc_path() else {
            self.toast_error("No config folder to save the vimrc in");
            return;
        };
        let res = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| crate::vault::write_atomic(&path, self.vimrc_text.as_bytes()).map(|_| ()));
        if let Err(e) = res {
            self.toast_error(format!("Could not save the vimrc: {e}"));
            return;
        }
        self.reload_vimrc();
        let n = self.vim.map_count();
        match self.vimrc_notes.len() {
            0 => self.toast(format!("vimrc saved · {n} mapping{}", if n == 1 { "" } else { "s" })),
            k => self.toast(format!("vimrc saved · {k} line{} not used", if k == 1 { "" } else { "s" })),
        }
    }

    pub(super) fn set_font_size(&mut self, ctx: &egui::Context, size: f32) {
        self.settings.font_size = size.clamp(10.0, 28.0);
        self.rebuild_theme(ctx);
    }

    pub(super) fn rebuild_theme(&mut self, ctx: &egui::Context) {
        self.theme = make_theme(&self.settings, &self.themes);
        self.theme.apply(ctx);
        self.editor_layout.clear();
    }

    pub(super) fn settings_ui(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let t = self.theme.clone();
        let mut run: Vec<Cmd> = Vec::new();
        let screen = ctx.content_rect();
        let size = vec2((screen.width() - 80.0).clamp(560.0, 820.0), (screen.height() - 120.0).clamp(380.0, 560.0));
        let modal = egui::Modal::new(Id::unique("settings"))
            .backdrop_color(with_alpha(Color32::BLACK, if t.dark { 0.5 } else { 0.25 }))
            .frame(egui::Frame::new().fill(t.card).corner_radius(R_LG).stroke(egui::Stroke::new(1.0_f32, t.border)))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                let nav = Rect::from_min_size(rect.min, vec2(196.0, size.y));
                let body = Rect::from_min_max(pos2(nav.right(), rect.top()), rect.max);
                // Sidebar, in the panel color, rounded on the left to match the window.
                let r = R_LG;
                ui.painter().rect_filled(nav, egui::CornerRadius { nw: r, sw: r, ne: 0, se: 0 }, t.panel);
                ui.painter().vline(nav.right(), nav.y_range(), egui::Stroke::new(1.0_f32, t.border));

                let mut nav_ui = ui.new_child(egui::UiBuilder::new().max_rect(nav.shrink2(vec2(10.0, 16.0))));
                nav_ui.label(RichText::new("Settings").font(Theme::bold(17.0)).color(t.strong));
                nav_ui.add_space(14.0);
                nav_ui.spacing_mut().item_spacing.y = 2.0;
                for (tab, icon, label) in SettingsTab::ALL {
                    let resp = Self::picker_row(&mut nav_ui, &t, Id::unique(("settings-tab", label)), icon, label, "", self.settings_tab == tab);
                    if resp.clicked() {
                        self.settings_tab = tab;
                    }
                }

                // Close button, top right.
                let close = Rect::from_min_size(pos2(body.right() - 44.0, body.top() + 12.0), vec2(32.0, 32.0));
                let mut close_ui = ui.new_child(egui::UiBuilder::new().max_rect(close));
                if icon_button(&mut close_ui, Icon::Close, "Close  (Esc)", false, &t).clicked() {
                    self.settings_open = false;
                }

                let mut body_ui = ui.new_child(egui::UiBuilder::new().max_rect(body.shrink2(vec2(32.0, 22.0))));
                let title = SettingsTab::ALL.iter().find(|x| x.0 == self.settings_tab).map_or("", |x| x.2);
                body_ui.label(RichText::new(title).font(Theme::bold(20.0)).color(t.strong));
                body_ui.add_space(10.0);
                egui::ScrollArea::vertical().id_salt("settings-body").auto_shrink(false).show(&mut body_ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.settings_page(ui, &t, &mut run);
                });
            });
        if modal.should_close() {
            self.settings_open = false;
        }
        for c in run {
            self.run(ctx, c);
        }
    }

    /// One settings row: a title and a line of explanation on the left, the control on the right.
    pub(super) fn setting_row(ui: &mut Ui, t: &Theme, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
        Self::setting_row_status(ui, t, title, desc, None, control);
    }

    /// A section heading on a settings page, with an optional line under it.
    pub(super) fn settings_section(ui: &mut Ui, t: &Theme, title: &str, sub: &str) {
        ui.add_space(18.0);
        ui.label(RichText::new(title).font(Theme::bold(14.0)).color(t.strong));
        if !sub.is_empty() {
            ui.add_space(3.0);
            ui.label(RichText::new(sub).size(12.5).color(t.muted));
        }
        ui.add_space(4.0);
    }

    /// One vault in the list on the Vault page: name and path, with Switch and Remove buttons,
    /// or a "Current" badge and a Show button for the open one.
    fn vault_row(ui: &mut Ui, t: &Theme, name: &str, sub: &str, current: bool, missing: bool) -> Option<VaultAction> {
        let mut action = None;
        let w = ui.available_width();
        let fill = if current { mix(t.card, t.accent, 0.08) } else { t.card };
        let stroke = if current { mix(widgets::control_border(t), t.accent, 0.5) } else { widgets::control_border(t) };
        egui::Frame::new()
            .fill(fill)
            .stroke(egui::Stroke::new(1.0_f32, stroke))
            .corner_radius(R_MD)
            .inner_margin(egui::Margin { left: 12, right: 10, top: 9, bottom: 9 })
            .show(ui, |ui| {
                // The margins and the 1px border on each side.
                ui.set_width(w - 24.0);
                ui.set_max_width(w - 24.0);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                    widgets::paint_icon(ui.painter(), r, Icon::Folder, if current { t.accent } else { t.muted });
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.set_width((w - 300.0).max(160.0));
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(name).size(14.0).color(t.strong));
                            if current {
                                ui.add_space(4.0);
                                let g = ui.painter().layout_no_wrap("Current".into(), egui::FontId::proportional(11.5), t.accent);
                                let (r, _) = ui.allocate_exact_size(g.size() + vec2(12.0, 4.0), Sense::hover());
                                ui.painter().rect_filled(r, R_SM as f32, with_alpha(t.accent, 0.15));
                                ui.painter().galley(r.center() - g.size() / 2.0, g, t.accent);
                            }
                        });
                        ui.label(RichText::new(sub).size(12.5).color(if missing { t.danger } else { t.muted }));
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if current {
                            if widgets::button(ui, Icon::OpenNote, "Show", false, t).on_hover_text("Show the vault in your file manager").clicked() {
                                action = Some(VaultAction::Reveal);
                            }
                        } else {
                            if widgets::square_button(ui, Icon::Close, "Remove from this list (the folder and its notes are kept)", t).clicked() {
                                action = Some(VaultAction::Forget);
                            }
                            if !missing && widgets::button(ui, Icon::Folder, "Switch", false, t).clicked() {
                                action = Some(VaultAction::Switch);
                            }
                        }
                    });
                });
            });
        action
    }

    /// `setting_row` with a line under the description saying what the setting does now:
    /// `(text, problem)`, where a problem is shown in the danger color.
    pub(super) fn setting_row_status(ui: &mut Ui, t: &Theme, title: &str, desc: &str, status: Option<(&str, bool)>, control: impl FnOnce(&mut Ui)) {
        let w = ui.available_width();
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.set_width(w);
            ui.vertical(|ui| {
                ui.set_width((w - 280.0).max(200.0));
                ui.label(RichText::new(title).size(14.5).color(t.strong));
                if !desc.is_empty() {
                    ui.add_space(3.0);
                    ui.label(RichText::new(desc).size(12.5).color(t.muted));
                }
                if let Some((text, problem)) = status {
                    ui.add_space(4.0);
                    let c = if problem { t.danger } else { t.text };
                    ui.label(RichText::new(text).size(12.5).color(c));
                }
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Center), control);
        });
        ui.add_space(14.0);
        let (sep, _) = ui.allocate_exact_size(vec2(w, 1.0), Sense::hover());
        ui.painter().rect_filled(sep, 0.0, t.border);
    }

    /// The vimrc editor on the Vim settings page.
    pub(super) fn vimrc_ui(&mut self, ui: &mut Ui, t: &Theme) {
        ui.add_space(18.0);
        ui.label(RichText::new("Key mappings").font(Theme::bold(14.0)).color(t.strong));
        ui.add_space(4.0);
        let path = vimrc_path().map(|p| p.to_string_lossy().replace(&dirs::home_dir().unwrap_or_default().to_string_lossy().into_owned(), "~"));
        ui.label(
            RichText::new(format!(
                "Written like a vimrc and saved to {}. :source reloads it after editing it elsewhere.",
                path.as_deref().unwrap_or("the config folder")
            ))
            .size(12.5)
            .color(t.muted),
        );
        ui.add_space(8.0);
        egui::Frame::new().fill(t.panel).stroke(egui::Stroke::new(1.0_f32, t.border)).corner_radius(8.0).inner_margin(egui::Margin::same(10)).show(
            ui,
            |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.vimrc_text)
                        .id(Id::unique("vimrc-edit"))
                        .font(egui::FontId::monospace(13.0))
                        .text_color(t.text)
                        .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(4, 2)))
                        .desired_rows(10)
                        .desired_width(f32::INFINITY)
                        .lock_focus(true),
                );
            },
        );
        ui.add_space(10.0);
        let dirty = self.vimrc_text != self.vimrc_saved;
        ui.horizontal(|ui| {
            if widgets::button(ui, Icon::Keyboard, "Save and apply", dirty, t).clicked() {
                self.save_vimrc();
            }
            if dirty && widgets::button(ui, Icon::Close, "Discard changes", false, t).clicked() {
                self.vimrc_text = self.vimrc_saved.clone();
            }
            ui.add_space(6.0);
            let n = self.vim.map_count();
            let status = if dirty { "Unsaved changes".to_string() } else { format!("{n} mapping{} active", if n == 1 { "" } else { "s" }) };
            ui.label(RichText::new(status).size(12.5).color(t.muted));
        });
        if !self.vimrc_notes.is_empty() {
            ui.add_space(8.0);
            let warn = crate::theme::ensure_contrast(Accent::Rose.color(), t.card, t.strong, 4.5);
            let shown = 6;
            for n in self.vimrc_notes.iter().take(shown) {
                ui.label(RichText::new(format!("Not used · {n}")).size(12.5).color(warn));
            }
            if self.vimrc_notes.len() > shown {
                ui.label(RichText::new(format!("…and {} more", self.vimrc_notes.len() - shown)).size(12.5).color(t.muted));
            }
        }
    }

    pub(super) fn settings_page(&mut self, ui: &mut Ui, t: &Theme, run: &mut Vec<Cmd>) {
        match self.settings_tab {
            SettingsTab::Appearance => {
                Self::setting_row(ui, t, "Theme", "Light or dark colors for the whole app.", |ui| {
                    let opts = [(Icon::Moon, "Dark"), (Icon::Sun, "Light")];
                    let sel = if t.dark { 0 } else { 1 };
                    if let Some(i) = widgets::segmented_sized(ui, Id::unique("set-theme"), &opts, Some(sel), 200.0, t)
                        && i != sel
                    {
                        run.push(Cmd::Theme);
                    }
                });
                // Custom themes: files in the themes folder, plus the built-in colors.
                let names: Vec<String> = self.themes.iter().map(|f| f.name.clone()).collect();
                let current = self.settings.theme_name.clone();
                let mut pick: Option<String> = None;
                let mut reload = false;
                Self::setting_row(
                    ui,
                    t,
                    "Color scheme",
                    "Custom themes are .theme files in the themes folder: a few “key = #color” lines. Open the folder to see the examples.",
                    |ui| {
                        if widgets::outline_icon_button(ui, Icon::Folder, "Open themes folder", t).clicked()
                            && let Some(dir) = crate::theme::themes_dir()
                        {
                            let _ = std::fs::create_dir_all(&dir);
                            open_external(&dir.to_string_lossy());
                        }
                        if widgets::outline_icon_button(ui, Icon::Replace, "Reload themes", t).clicked() {
                            reload = true;
                        }
                        // "Default" (the built-in colors), then the theme files.
                        let items: Vec<String> = std::iter::once("Default".to_string()).chain(names.iter().cloned()).collect();
                        let sel = if current.is_empty() { Some(0) } else { names.iter().position(|n| *n == current).map(|i| i + 1) };
                        if let Some(i) = widgets::dropdown(ui, Id::unique("set-scheme"), &items, sel, 160.0, t) {
                            pick = Some(if i == 0 { String::new() } else { names[i - 1].clone() });
                        }
                    },
                );
                if let Some(f) = self.themes.iter().find(|f| f.name == current) {
                    if !f.problems.is_empty() {
                        ui.label(
                            RichText::new(format!("Lines in {}.theme that couldn't be read: {}", f.name, f.problems.join("; ")))
                                .size(12.5)
                                .color(t.danger),
                        );
                    } else if !f.covers(t.dark) {
                        let mode = if t.dark { "dark" } else { "light" };
                        ui.label(
                            RichText::new(format!("{} has no {mode} colors, so the default {mode} colors are shown.", f.name))
                                .size(12.5)
                                .color(t.muted),
                        );
                    }
                }
                if reload {
                    self.themes = crate::theme::load_themes();
                    self.theme_dirty = true;
                }
                if let Some(n) = pick {
                    self.settings.theme_name = n;
                    // The scheme brings its own accent; a swatch picked afterwards still wins.
                    self.settings.accent = Accent::default();
                    self.settings.accent_rgb = None;
                    self.settings.scheme_accent = true;
                    self.theme_dirty = true;
                }
                let accent = self.settings.accent;
                let custom = self.settings.accent_rgb;
                let from_scheme = self.settings.accent_from_scheme(&self.themes);
                let mut picked_rgb: Option<[u8; 3]> = None;
                Self::setting_row(ui, t, "Accent color", "Used for links, selection and highlights.", |ui| {
                    // A color picker for any other accent, after the five presets. It also stands
                    // for the color scheme's own accent while that is the one in use.
                    let mut c = custom.map_or(t.accent, |[r, g, b]| Color32::from_rgb(r, g, b));
                    let tip = if from_scheme { "The color scheme's accent. Click to pick any color" } else { "Pick any color" };
                    if widgets::color_swatch(ui, &mut c, custom.is_some() || from_scheme, tip, t).changed() {
                        picked_rgb = Some([c.r(), c.g(), c.b()]);
                    }
                    // Laid out right to left, so walk the swatches backwards to keep their order.
                    for (i, a) in Accent::ALL.into_iter().enumerate().rev() {
                        let (r, resp) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
                        let h = anim(ui, Id::unique(("set-accent", i)), resp.hovered());
                        let p = ui.painter();
                        let selected = accent == a && custom.is_none() && !from_scheme;
                        if selected {
                            p.circle_stroke(r.center(), 13.5, egui::Stroke::new(2.0_f32, a.color()));
                        }
                        p.circle_filled(r.center(), if selected { 9.5 } else { 10.5 + h }, a.color());
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(a.name()).clicked() {
                            run.push(Cmd::Accent(a));
                        }
                    }
                });
                if let Some(rgb) = picked_rgb {
                    self.settings.accent_rgb = Some(rgb);
                    self.settings.scheme_accent = false;
                    self.theme_dirty = true;
                }
                let size = self.settings.font_size;
                Self::setting_row(
                    ui,
                    t,
                    "Text size",
                    "Size of note text, in points. Ctrl+= and Ctrl+- also change it, and Ctrl+0 resets it.",
                    |ui| {
                        if widgets::outline_icon_button(ui, Icon::Plus, "Larger", t).clicked() {
                            run.push(Cmd::FontUp);
                        }
                        ui.add_sized([40.0, 28.0], egui::Label::new(RichText::new(format!("{size:.0}")).size(14.5).color(t.strong)));
                        if widgets::outline_icon_button(ui, Icon::Divider, "Smaller", t).clicked() {
                            run.push(Cmd::FontDown);
                        }
                    },
                );
                let mut readable = self.settings.readable_width;
                Self::setting_row(ui, t, "Readable line width", "Keep lines to a comfortable length instead of filling the window.", |ui| {
                    if widgets::switch(ui, Id::unique("set-readable"), readable, t).clicked() {
                        readable = !readable;
                    }
                });
                self.settings.readable_width = readable;
            }
            SettingsTab::Editor => {
                let mode = self.settings.mode;
                Self::setting_row(ui, t, "Open notes in", "How a note shows when you open it. Ctrl+E switches between editing and reading.", |ui| {
                    let opts = [(Icon::Edit, "Edit"), (Icon::Split, "Split"), (Icon::Book, "Read")];
                    let sel = match mode {
                        Mode::Edit => 0,
                        Mode::Split => 1,
                        Mode::Read => 2,
                    };
                    if let Some(i) = widgets::segmented_sized(ui, Id::unique("set-mode"), &opts, Some(sel), 240.0, t) {
                        run.push([Cmd::Edit, Cmd::Split, Cmd::Read][i]);
                    }
                });
                let delay = self.settings.save_delay;
                let mut new_delay = delay;
                Self::setting_row(
                    ui,
                    t,
                    "Save after a pause of",
                    "Notes are written to disk once you stop typing this long, during long typing runs at least every 30 seconds, and whenever you switch notes, leave the window or quit.",
                    |ui| {
                        let labels: Vec<String> = SAVE_DELAYS.iter().map(|d| format!("{d}s")).collect();
                        let opts: Vec<(Icon, &str)> = labels.iter().map(|l| (Icon::None, l.as_str())).collect();
                        let sel = SAVE_DELAYS.iter().position(|d| *d == delay);
                        if let Some(i) = widgets::segmented_sized(ui, Id::unique("set-save"), &opts, sel, 240.0, t) {
                            new_delay = SAVE_DELAYS[i];
                        }
                    },
                );
                self.settings.save_delay = new_delay;
            }
            SettingsTab::Vim => {
                let (mut vim, mut jk) = (self.settings.vim, self.settings.vim_jk);
                Self::setting_row(
                    ui,
                    t,
                    "Vim key bindings",
                    "Normal, insert and visual modes, operators, text objects, macros and : commands in the editor.",
                    |ui| {
                        if widgets::switch(ui, Id::unique("set-vim"), vim, t).clicked() {
                            vim = !vim;
                        }
                    },
                );
                Self::setting_row(ui, t, "Leave insert mode with jk", "Typing j then k within a second acts like Esc.", |ui| {
                    if widgets::switch(ui, Id::unique("set-jk"), jk, t).clicked() {
                        jk = !jk;
                    }
                });
                if vim != self.settings.vim {
                    run.push(Cmd::ToggleVim);
                }
                self.settings.vim_jk = jk;
                self.vimrc_ui(ui, t);
                ui.add_space(18.0);
                let heading = "Defaults for notes";
                let lines: &[&str] = &[
                    "Yanks go to the system clipboard. set clipboard= keeps them in Vim's registers.",
                    "Search ignores case unless you type a capital. set noignorecase matches it exactly.",
                    "Enter, o and O continue lists and quotes and keep the indent. set fo-=ro noautoindent turns that off.",
                    "ci*, da= and friends work inside **bold**, _italic_, ~~strike~~ and ==highlight==.",
                    ":e Note opens or creates a note; :w saves; :sort sorts lines.",
                ];
                ui.label(RichText::new(heading).font(Theme::bold(14.0)).color(t.strong));
                ui.add_space(8.0);
                for line in lines {
                    ui.label(RichText::new(format!("•  {line}")).size(13.0).color(t.text));
                    ui.add_space(5.0);
                }
            }
            SettingsTab::Vault => {
                let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
                let tilde = |p: &std::path::Path| {
                    let s = p.to_string_lossy().into_owned();
                    match s.strip_prefix(&home) {
                        Some(rest) if !home.is_empty() => format!("~{rest}"),
                        _ => s,
                    }
                };
                let vault_name = self.vault.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tilde(&self.vault.root));
                Self::settings_section(
                    ui,
                    t,
                    "Vaults",
                    "Each vault is a folder of notes. Switching back to one reopens the tabs you left open there.",
                );
                ui.add_space(8.0);
                let mut switch: Option<PathBuf> = None;
                let mut forget: Option<PathBuf> = None;
                for path in self.settings.vaults.clone() {
                    let current = path == self.vault.root;
                    let missing = !current && !path.is_dir();
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| tilde(&path));
                    let sub = if missing { "Folder not found".to_string() } else { tilde(&path) };
                    match Self::vault_row(ui, t, &name, &sub, current, missing) {
                        Some(VaultAction::Switch) => switch = Some(path.clone()),
                        Some(VaultAction::Forget) => forget = Some(path.clone()),
                        Some(VaultAction::Reveal) => run.push(Cmd::RevealVault),
                        None => {}
                    }
                    ui.add_space(6.0);
                }
                ui.add_space(4.0);
                if widgets::button(ui, Icon::FolderPlus, "Add a vault…", false, t).clicked() {
                    run.push(Cmd::OpenVault);
                }
                if let Some(p) = switch {
                    self.load_vault(ui.ctx(), p);
                }
                if let Some(p) = forget {
                    self.settings.vaults.retain(|v| *v != p);
                }

                Self::settings_section(
                    ui,
                    t,
                    "Inside this vault",
                    &format!("These names are inside “{vault_name}”. Use / for subfolders, like Projects/Templates."),
                );
                let field_w = 240.0;

                let folder = self.settings.templates_folder.trim().trim_matches('/').to_string();
                let status = if folder.is_empty() {
                    ("No folder set: templates are off".to_string(), true)
                } else if !self.vault.root.join(&folder).is_dir() {
                    (format!("No “{folder}” folder in the vault"), true)
                } else {
                    let n = self.template_results("").len();
                    (format!("{n} template{} in {vault_name}/{folder}", if n == 1 { "" } else { "s" }), false)
                };
                Self::setting_row_status(
                    ui,
                    t,
                    "Templates folder",
                    "Alt+T inserts a note from this folder into the open note.",
                    Some((&status.0, status.1)),
                    |ui| {
                        widgets::text_field(ui, Icon::Folder, &mut self.settings.templates_folder, "Templates", field_w, t);
                    },
                );

                let tpl = self.settings.daily_template.trim().to_string();
                let status = if tpl.is_empty() {
                    ("Uses the built-in layout".to_string(), false)
                } else {
                    match self.vault.resolve(&tpl).filter(|r| self.vault.notes.contains_key(r)) {
                        Some(r) => (format!("Uses {}", r.strip_suffix(".md").unwrap_or(&r)), false),
                        None => (format!("No note called “{tpl}”"), true),
                    }
                };
                Self::setting_row_status(
                    ui,
                    t,
                    "Daily note template",
                    "New daily notes (Ctrl+D) start as a copy of this note. They're saved in Daily/.",
                    Some((&status.0, status.1)),
                    |ui| {
                        widgets::text_field(ui, Icon::File, &mut self.settings.daily_template, "e.g. Templates/Daily", field_w, t);
                    },
                );

                let status = match super::attach::attachment_folder(&self.settings.attachment_folder) {
                    Ok(f) if f.is_empty() => (format!("Saved at the top of {vault_name}"), false),
                    Ok(f) => (format!("Saved in {vault_name}/{f}"), false),
                    Err(_) => ("Must be inside the vault, and not start with a dot".to_string(), true),
                };
                Self::setting_row_status(
                    ui,
                    t,
                    "Attachment folder",
                    "Where pasted images and dropped files are saved. Leave empty for the top of the vault.",
                    Some((&status.0, status.1)),
                    |ui| {
                        widgets::text_field(ui, Icon::Folder, &mut self.settings.attachment_folder, "Top of the vault", field_w, t);
                    },
                );
                let mut all = self.settings.show_all_files;
                Self::setting_row(
                    ui,
                    t,
                    "Show all file types",
                    "List every file in the file tree, not only notes, images, PDFs, audio and video.",
                    |ui| {
                        if widgets::switch(ui, Id::unique("set-all-files"), all, t).clicked() {
                            all = !all;
                        }
                    },
                );
                if all != self.settings.show_all_files {
                    self.settings.show_all_files = all;
                    self.tree_rev = u64::MAX;
                }
            }
            SettingsTab::Shortcuts => {
                ui.add_space(6.0);
                let mut rows: Vec<(String, &str)> =
                    Cmd::all().into_iter().filter(|c| !c.shortcut().is_empty()).map(|c| (c.label(), c.shortcut())).collect();
                rows.dedup_by(|a, b| a.1 == b.1);
                rows.extend([
                    ("Go back / forward".to_string(), "Alt+← / Alt+→"),
                    ("Save now".to_string(), "Ctrl+S"),
                    ("Follow link under cursor".to_string(), "Ctrl+Click"),
                    ("Open a link or file in a new tab".to_string(), "Middle-click"),
                    ("Go to tab 1–8 / last tab".to_string(), "Ctrl+1–8 / Ctrl+9"),
                    ("Indent / outdent list item".to_string(), "Tab / Shift+Tab"),
                    ("Select several files".to_string(), "Ctrl+Click / Shift+Click"),
                ]);
                let w = ui.available_width();
                for (label, keys) in rows {
                    let (r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
                    let p = ui.painter();
                    p.text(pos2(r.left(), r.center().y), Align2::LEFT_CENTER, label, egui::FontId::proportional(13.5), t.text);
                    let g = p.layout_no_wrap(keys.to_string(), egui::FontId::monospace(12.0), t.strong);
                    let kb = Rect::from_min_size(pos2(r.right() - g.size().x - 16.0, r.center().y - 11.0), vec2(g.size().x + 16.0, 22.0));
                    p.rect(kb, R_SM, t.panel, egui::Stroke::new(1.0_f32, t.border), egui::StrokeKind::Inside);
                    p.galley(kb.center() - g.size() / 2.0, g, t.strong);
                    p.hline(r.x_range(), r.bottom() - 0.5, egui::Stroke::new(1.0_f32, t.border));
                }
            }
        }
    }
}

#[cfg(test)]
mod accent_tests {
    use super::*;

    #[test]
    fn the_highlighted_accent_is_the_one_in_use() {
        let red = Color32::from_rgb(0xff, 0, 0);
        let themes = vec![
            crate::theme::ThemeFile::parse("Red", "accent = #ff0000\n"),
            crate::theme::ThemeFile::parse("Plain", "[dark]\nbackground = #101010\n"),
        ];
        // Choosing a scheme: its accent is in use, so no preset is.
        let mut s = Settings { theme_name: "Red".into(), ..Default::default() };
        assert!(s.accent_from_scheme(&themes));
        assert_eq!(make_theme(&s, &themes).accent, red);
        // Picking the default preset afterwards takes effect, though it's the stored default.
        s.scheme_accent = false;
        assert!(!s.accent_from_scheme(&themes));
        assert_eq!(make_theme(&s, &themes).accent, make_theme(&Settings::default(), &[]).accent);
        // A scheme without an accent: the default preset is the one in use.
        let s = Settings { theme_name: "Plain".into(), ..Default::default() };
        assert!(!s.accent_from_scheme(&themes));
        // Settings saved before the flag (which then reads as its default, true): a picked
        // preset still beats the scheme's accent.
        let mut old = Settings { theme_name: "Red".into(), accent: Accent::Rose, ..Default::default() };
        old.normalize();
        assert!(!old.accent_from_scheme(&themes));
        assert_ne!(make_theme(&old, &themes).accent, red);
        let mut old = Settings { theme_name: "Red".into(), ..Default::default() };
        old.normalize();
        assert!(old.accent_from_scheme(&themes));
    }
}
