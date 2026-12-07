//! Following links (and keeping them inside the vault), link previews, and pasted file links.

use super::*;

/// The pop-up preview of a linked note, shown after the pointer rests on the link.
pub(super) struct Preview {
    pub(super) target: String,
    pub(super) anchor: egui::Pos2,
    pub(super) since: f64,
    pub(super) shown: bool,
    pub(super) left_at: Option<f64>,
    pub(super) rect: Option<Rect>,
}

/// How a note links an attachment: images are shown in place, other files as a link.
pub(super) fn link_for(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if crate::media::is_image(name) { format!("![[{name}]]") } else { format!("[[{name}]]") }
}

/// The files in pasted text that is nothing but `file://` links (what file managers copy).
pub fn file_uris(text: &str) -> Option<Vec<PathBuf>> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let path = line.strip_prefix("file://")?;
        // `file://host/path`: only this computer's files can be attached.
        let path = if path.starts_with('/') { path } else { path.strip_prefix("localhost")? };
        let bytes = percent_decode_bytes(path);
        #[cfg(unix)]
        let p = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(&bytes))
        };
        // Windows writes `file:///C:/path`: the drive letter comes after the slash.
        #[cfg(not(unix))]
        let p = {
            let s = String::from_utf8(bytes).ok()?;
            let b = s.as_bytes();
            let drive = b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':';
            PathBuf::from(if drive { &s[1..] } else { &s[..] })
        };
        // A folder is kept, so the drop reports it can't be added rather than dropping
        // everything; a path that doesn't exist means this was text after all.
        if std::fs::symlink_metadata(&p).is_err() {
            return None;
        }
        out.push(p);
    }
    (!out.is_empty()).then_some(out)
}

/// The wikilink target under a byte offset, if the offset is inside `[[...]]`.
pub(super) fn link_at(s: &str, byte: usize) -> Option<String> {
    let line_start = s[..byte].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let line_end = s[byte..].find('\n').map(|p| p + byte).unwrap_or(s.len());
    let line = &s[line_start..line_end];
    let at = byte - line_start;
    let mut from = 0;
    while let Some(open) = line[from..].find("[[") {
        let o = from + open;
        let close = line[o + 2..].find("]]")? + o + 2;
        // `[[ a [[B]]` links only `B`, as the preview and the index read it.
        let o = line[o + 2..close].rfind("[[").map_or(o, |k| o + 2 + k);
        if at >= o && at <= close + 2 {
            let inner = &line[o + 2..close];
            return Some(inner.split('|').next().unwrap_or(inner).to_string());
        }
        from = close + 2;
    }
    None
}

/// What a link in a note leads to.
#[derive(Debug, PartialEq)]
pub(super) enum UrlKind {
    /// http, https or mailto: handed to the browser or mail app.
    Web,
    /// Any other scheme (file:, a custom app's), which isn't opened.
    Scheme(String),
    /// A path to a note or file, percent-decoded, without a `#fragment` (see `md_link_path`).
    Path(String),
}

pub(super) fn classify_url(u: &str) -> UrlKind {
    let u = u.trim();
    // A scheme is letters, digits, `+`, `-` and `.` before a colon, starting with a letter. A
    // single letter is a Windows drive, which is a path.
    let scheme = u.split_once(':').map(|(s, _)| s).filter(|s| {
        s.len() > 1 && s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    match scheme.map(|s| s.to_ascii_lowercase()) {
        Some(s) if s == "http" || s == "https" || s == "mailto" => UrlKind::Web,
        Some(s) => UrlKind::Scheme(s),
        None => UrlKind::Path(crate::vault::md_link_path(u)),
    }
}

pub(super) use crate::vault::percent_decode_bytes;

/// Whether opening the file would run code instead of showing it: a desktop launcher, a
/// script or program by extension, or a file without an extension marked executable. (On
/// some drives every file is marked executable, so a PDF with the mark still opens.)
pub(super) fn runs_code(path: &std::path::Path) -> bool {
    // Anywhere: launchers, scripts and programs this app could hand to the system.
    const EXT: &[&str] =
        &["desktop", "sh", "bash", "zsh", "fish", "csh", "tcsh", "ksh", "jnlp", "py", "pl", "rb", "appimage", "jar", "run", "exe", "bat", "cmd"];
    // Packages: opening one starts an installer, which can run the package's own scripts.
    const PACKAGES: &[&str] = &["deb", "rpm", "flatpak", "flatpakref", "flatpakrepo", "snap", "apk", "msi", "dmg"];
    // What Windows runs when asked to open it: programs, scripts its script hosts run, and
    // shortcuts that point at either.
    #[cfg(windows)]
    const OS_EXT: &[&str] = &[
        "com",
        "scr",
        "msi",
        "msp",
        "ps1",
        "psm1",
        "vbs",
        "vbe",
        "js",
        "jse",
        "wsf",
        "wsh",
        "hta",
        "lnk",
        "url",
        "pif",
        "cpl",
        "reg",
        "inf",
        "scf",
        "application",
        "appref-ms",
    ];
    #[cfg(target_os = "macos")]
    const OS_EXT: &[&str] = &["command", "tool", "app", "pkg", "terminal", "workflow", "scpt"];
    #[cfg(not(any(windows, target_os = "macos")))]
    const OS_EXT: &[&str] = &[];
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if EXT.contains(&ext.as_str()) || OS_EXT.contains(&ext.as_str()) || PACKAGES.contains(&ext.as_str()) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path)
            && m.is_file()
            && m.permissions().mode() & 0o111 != 0
        {
            // Without an extension, the mark alone says it's a program. With one, the mark may
            // only be the drive's (as above), so the file's first bytes decide: a program
            // (ELF, Mach-O) or a script (`#!`) whatever its name, like `tool.bin`.
            if ext.is_empty() || is_program(path) {
                return true;
            }
        }
    }
    false
}

/// Whether the file starts like a program or a script: the ELF or Mach-O magic, or `#!`.
#[cfg(unix)]
fn is_program(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    if f.read_exact(&mut head).is_err() {
        return false;
    }
    const MAGIC: &[[u8; 4]] = &[
        *b"\x7fELF",
        [0xfe, 0xed, 0xfa, 0xce],
        [0xfe, 0xed, 0xfa, 0xcf],
        [0xce, 0xfa, 0xed, 0xfe],
        [0xcf, 0xfa, 0xed, 0xfe],
        [0xca, 0xfe, 0xba, 0xbe],
    ];
    head.starts_with(b"#!") || MAGIC.contains(&head)
}

pub(super) fn open_external(target: &str) {
    // Linux and the BSDs: the freedesktop.org opener.
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = "xdg-open";
    #[cfg(target_os = "macos")]
    let cmd = "open";
    // Waited for on its own thread: a child nobody waits for stays a zombie process until the
    // app quits, one per link opened.
    #[cfg(unix)]
    if let Ok(mut child) = std::process::Command::new(cmd).arg(target).spawn() {
        std::thread::spawn(move || child.wait());
    }
    // Not `cmd /C start`: cmd.exe reads `&`, `|` and `^` in the target as its own syntax, so a
    // link with `&calc` in it would run a program. The shell opens the target directly.
    #[cfg(target_os = "windows")]
    {
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (verb, file) = (wide("open"), wide(target));
        // It can take a moment (it may start the other app): not on the UI thread.
        std::thread::spawn(move || {
            use windows_sys::Win32::UI::Shell::ShellExecuteW;
            use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            // SAFETY: both strings are NUL-terminated and live until the call returns.
            unsafe {
                ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL);
            }
        });
    }
}

impl App {
    pub(super) fn handle_link(&mut self, target: LinkTarget) {
        match target {
            // Handled inside the reading view.
            LinkTarget::Footnote(_) => {}
            LinkTarget::Wiki(t) => self.open_or_create(&t),
            LinkTarget::Tag(t) => {
                self.left_tab = LeftTab::Search;
                self.settings.left_open = true;
                self.focus_mode = false;
                self.search_query = format!("#{t}");
                self.run_search();
            }
            LinkTarget::Url(u) => match classify_url(&u) {
                UrlKind::Web => open_external(&u),
                UrlKind::Scheme(scheme) => {
                    self.toast_error(format!("Not opening a “{scheme}:” link: only web and mail links open from notes"));
                }
                // Only a `#heading` in this note: nothing to open.
                UrlKind::Path(path) if path.trim().is_empty() => {}
                UrlKind::Path(path) => {
                    let base = parent_of(self.open.as_ref().map(|o| o.rel.as_str()).unwrap_or(""));
                    let joined = if base.is_empty() || path.starts_with('/') { path.clone() } else { format!("{base}/{path}") };
                    // A link must stay inside the vault: one that climbs out with `..` could
                    // open (or run) anything on the computer.
                    let Some(rel) = crate::vault::normalize(&joined) else {
                        self.toast_error("Not opening a link to a file outside the vault");
                        return;
                    };
                    // Read as a rename reads it (`resolve_md_note`), so the links a rename
                    // rewrites are the ones that open the moved note.
                    let from = self.open.as_ref().map(|o| o.rel.clone()).unwrap_or_default();
                    if let Some(r) = self.vault.resolve_md_note(&u, &from) {
                        self.open_note(&r, true);
                    } else {
                        self.open_vault_file(&rel);
                    }
                }
            },
        }
    }

    /// Opens a file of the vault in its default app, unless the file could run something.
    pub(super) fn open_vault_file(&mut self, rel: &str) {
        match self.openable(rel) {
            Ok(abs) => open_external(&abs.to_string_lossy()),
            Err(why) => self.toast_error(why),
        }
    }

    /// The file `open_vault_file` may hand to the system, or why not.
    pub(super) fn openable(&self, rel: &str) -> Result<PathBuf, String> {
        let abs = self.vault.abs(rel);
        // A link (or a folder of links) inside the vault could still lead out of it. A file the
        // vault lists is part of it, though: the vault follows links to folders, as it does for
        // their notes. (`runs_code` reads the file the link leads to, so programs stay refused.)
        let listed = self.vault.files.contains(rel);
        match crate::vault::canonical(&abs).map(|real| listed || real.starts_with(&self.vault.root)) {
            Ok(true) if runs_code(&abs) => {
                let name = rel.rsplit('/').next().unwrap_or(rel);
                Err(format!("Not opening “{name}”: it's a program or launcher"))
            }
            Ok(true) => Ok(abs),
            Ok(false) => Err("Not opening a link to a file outside the vault".into()),
            Err(_) => Err(format!("“{rel}” doesn't exist")),
        }
    }

    /// Shows a linked note in a pop-up after the pointer rests on its link for a moment. The
    /// pop-up stays while the pointer is over the link or the pop-up, so it can be scrolled.
    pub(super) fn preview_ui(&mut self, ctx: &egui::Context) {
        const DELAY: f64 = 0.45;
        const LINGER: f64 = 0.3;
        let now = ctx.input(|i| i.time);
        let hover = self.link_hover.take();
        let pointer = ctx.pointer_hover_pos();
        let over_popup = self.preview.as_ref().and_then(|p| p.rect).zip(pointer).is_some_and(|(r, p)| r.expand(8.0).contains(p));
        let busy = ctx.input(|i| i.pointer.any_down()) || self.dialog.is_some() || self.palette.is_some() || self.switcher.is_some();
        if busy && !over_popup {
            self.preview = None;
            return;
        }
        match hover {
            Some((target, pos)) => match &mut self.preview {
                Some(p) if p.target == target => {
                    p.left_at = None;
                    if !p.shown {
                        p.anchor = pos;
                    }
                }
                Some(p) if p.shown && over_popup => p.left_at = None,
                _ => self.preview = Some(Preview { target, anchor: pos, since: now, shown: false, left_at: None, rect: None }),
            },
            None => {
                if let Some(p) = &mut self.preview {
                    if over_popup {
                        p.left_at = None;
                    } else if !p.shown {
                        self.preview = None;
                    } else {
                        let left = *p.left_at.get_or_insert(now);
                        if now - left >= LINGER {
                            self.preview = None;
                        } else {
                            ctx.request_repaint_after(Duration::from_secs_f64(LINGER - (now - left)));
                        }
                    }
                }
            }
        }
        let Some(p) = &mut self.preview else { return };
        if !p.shown {
            if now - p.since < DELAY {
                ctx.request_repaint_after(Duration::from_secs_f64(DELAY - (now - p.since)));
                return;
            }
            p.shown = true;
        }
        let (name, section) = match p.target.split_once('#') {
            Some((n, s)) => (n.trim().to_string(), Some(s.trim().to_string())),
            None => (p.target.trim().to_string(), None),
        };
        let rel = if name.is_empty() { self.open.as_ref().map(|o| o.rel.clone()) } else { self.vault.resolve(&name) };
        let t = self.theme.clone();
        let screen = ctx.content_rect();
        let w = 460.0_f32.min(screen.width() - 32.0);
        let max_h = 380.0_f32.min(screen.height() * 0.6);
        // Below the pointer, or above it when there's no room below.
        let below = p.anchor.y + 18.0 + max_h < screen.bottom() - 8.0;
        let x = (p.anchor.x - 40.0).clamp(screen.left() + 8.0, screen.right() - w - 8.0);
        let (pivot, y) = if below { (Align2::LEFT_TOP, p.anchor.y + 18.0) } else { (Align2::LEFT_BOTTOM, p.anchor.y - 12.0) };
        let a = ctx.animate_bool_with_time(Id::unique(("preview-in", &p.target)), true, 0.12);
        let mut action: Option<Action> = None;
        let mut open_it = false;
        let area = egui::Area::new(Id::unique("link-preview"))
            .order(egui::Order::Foreground)
            .pivot(pivot)
            .fixed_pos(pos2(x, y + (1.0 - a) * if below { 6.0 } else { -6.0 }))
            .show(ctx, |ui| {
                ui.multiply_opacity(a);
                egui::Frame::new()
                    .fill(t.bg)
                    .stroke(egui::Stroke::new(1.0_f32, t.border))
                    .corner_radius(R_LG)
                    .shadow(egui::Shadow { offset: [0, 10], blur: 32, spread: 0, color: t.shadow })
                    .inner_margin(egui::Margin { left: 18, right: 14, top: 12, bottom: 14 })
                    .show(ui, |ui| {
                        ui.set_width(w - 32.0);
                        let Some(rel) = &rel else {
                            ui.label(RichText::new(format!("“{name}” doesn't exist yet. Click the link to create it.")).color(t.muted));
                            return;
                        };
                        let title = match &section {
                            Some(s) => format!("{} › {}", stem_of(rel), s.trim_start_matches('^')),
                            None => stem_of(rel).to_string(),
                        };
                        let head = ui
                            .horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add(egui::Label::new(RichText::new(title).font(Theme::bold(15.0)).color(t.strong)).truncate());
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                                    paint_icon(ui.painter(), r, Icon::OpenNote, t.faint);
                                });
                            })
                            .response;
                        let head = ui.interact(head.rect, Id::unique("preview-head"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                        if head.on_hover_text("Open note").clicked() {
                            open_it = true;
                        }
                        ui.add_space(4.0);
                        let doc = self.media.doc(&self.vault, rel, section.as_deref());
                        egui::ScrollArea::vertical().id_salt(("preview-scroll", rel, &section)).max_height(max_h - 50.0).show(ui, |ui| {
                            if doc.blocks.is_empty() {
                                let msg = if section.is_some() { "That section isn't in the note." } else { "This note is empty." };
                                ui.label(RichText::new(msg).color(t.faint).italics());
                                return;
                            }
                            let mut cx = render::Ctx::new(&self.theme, &self.vault, &mut self.media, rel.clone());
                            // Read-only, like an embed.
                            cx.embed_depth = 1;
                            render::render_doc(ui, &doc, &mut cx);
                            action = cx.action;
                        });
                    });
            });
        if let Some(p) = &mut self.preview {
            p.rect = Some(area.response.rect);
        }
        if open_it {
            let target = self.preview.take().map(|p| p.target).unwrap_or_default();
            self.open_or_create(&target);
        } else if let Some(Action::Open(target) | Action::OpenInTab(target)) = action {
            self.preview = None;
            self.handle_link(target);
        }
    }

    // ---------- attachments: pasted images and dropped files ----------
}

#[cfg(test)]
mod link_safety_tests {
    use super::*;

    #[test]
    fn only_web_links_open_outside_the_app() {
        assert_eq!(classify_url("https://example.com/a?b"), UrlKind::Web);
        assert_eq!(classify_url("MAILTO:someone@example.com"), UrlKind::Web);
        assert_eq!(classify_url("file:///etc/passwd"), UrlKind::Scheme("file".into()));
        assert_eq!(classify_url("javascript:alert(1)"), UrlKind::Scheme("javascript".into()));
        assert_eq!(classify_url("someapp://open?vault=x"), UrlKind::Scheme("someapp".into()));
        assert_eq!(classify_url("My%20Note.md"), UrlKind::Path("My Note.md".into()));
        assert_eq!(classify_url("../up/a b.pdf"), UrlKind::Path("../up/a b.pdf".into()));
        // The fragment goes before decoding: an escaped `#` is part of the name.
        assert_eq!(classify_url("doc.pdf#page=3"), UrlKind::Path("doc.pdf".into()));
        assert_eq!(classify_url("C%23%20tips.md#Intro"), UrlKind::Path("C# tips.md".into()));
        // A drive letter is a path, not a scheme.
        assert_eq!(classify_url("C:/x.md"), UrlKind::Path("C:/x.md".into()));
    }

    #[test]
    fn links_cannot_climb_out_of_the_vault() {
        assert_eq!(crate::vault::normalize("notes/../../../.local/share/applications/evil.desktop"), None);
        assert_eq!(crate::vault::normalize("a/../b/./c.pdf").as_deref(), Some("b/c.pdf"));
        // A path from the root of the vault stays in it.
        assert_eq!(crate::vault::normalize("/etc/passwd").as_deref(), Some("etc/passwd"));
    }

    #[test]
    fn percent_decoding() {
        use crate::vault::percent_decode;
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        // Not two hex digits: left as written (from_str_radix took "+1" as a number).
        assert_eq!(percent_decode("100%+1 %zz %4"), "100%+1 %zz %4");
        assert_eq!(percent_decode("%C3%84rger"), "Ärger");
    }

    #[test]
    fn programs_are_not_opened() {
        let dir = std::env::temp_dir().join(format!("rn-runs-code-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, mode: u32| {
            let p = dir.join(name);
            std::fs::write(&p, "x").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            }
            #[cfg(not(unix))]
            let _ = mode;
            p
        };
        assert!(runs_code(&file("evil.desktop", 0o644)));
        assert!(runs_code(&file("run.SH", 0o644)));
        assert!(!runs_code(&file("paper.pdf", 0o644)));
        assert!(runs_code(&file("tool.deb", 0o644)));
        assert!(runs_code(&file("App.flatpakref", 0o644)));
        // Some drives mark every file executable; a document still opens.
        assert!(!runs_code(&file("paper2.pdf", 0o755)));
        #[cfg(unix)]
        assert!(runs_code(&file("program", 0o755)));
        assert!(!runs_code(&file("README", 0o644)));
        // With an extension and the mark, the first bytes decide.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let with = |name: &str, bytes: &[u8]| {
                let p = dir.join(name);
                std::fs::write(&p, bytes).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
                p
            };
            assert!(runs_code(&with("tool.bin", b"\x7fELF\x02\x01")));
            assert!(runs_code(&with("game.x86_64", b"\x7fELF\x02\x01")));
            assert!(runs_code(&with("start.txt", b"#!/bin/sh\necho hi\n")));
            assert!(!runs_code(&with("notes.txt", b"plain text")));
            // Without the mark these can't run, so they open.
            std::fs::set_permissions(dir.join("tool.bin"), std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(!runs_code(&dir.join("tool.bin")));
        }
        #[cfg(windows)]
        assert!(runs_code(&file("setup.PS1", 0o644)) && runs_code(&file("x.lnk", 0o644)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pasted_file_links() {
        let dir = std::env::temp_dir().join(format!("rn-file-uris-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a b.png"), "x").unwrap();
        // file:///home/me/x on Unix, file:///C:/Users/me/x on Windows.
        let url_path = |p: &std::path::Path| {
            let s = p.display().to_string().replace('\\', "/");
            if s.starts_with('/') { s } else { format!("/{s}") }
        };
        let uri = format!("file://{}/a%20b.png", url_path(&dir));
        assert_eq!(file_uris(&uri), Some(vec![dir.join("a b.png")]));
        // A folder in the drop is passed on (to be reported), not a reason to drop the files.
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let both = format!("{uri}\r\nfile://{}/sub\r\n", url_path(&dir));
        assert_eq!(file_uris(&both), Some(vec![dir.join("a b.png"), dir.join("sub")]));
        // A path that isn't there means it was text.
        assert_eq!(file_uris(&format!("file://{}/missing.png", url_path(&dir))), None);
        assert_eq!(file_uris(&format!("file://localhost{}/a%20b.png", url_path(&dir))), Some(vec![dir.join("a b.png")]));
        assert_eq!(file_uris(&format!("file://otherhost{}/a%20b.png", url_path(&dir))), None);
        // Not on macOS: APFS refuses file names that aren't UTF-8 ("Illegal byte sequence").
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            // A file name that isn't UTF-8 still attaches.
            use std::os::unix::ffi::OsStrExt;
            let odd = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.png"));
            std::fs::write(&odd, "x").unwrap();
            assert_eq!(file_uris(&format!("file://{}/caf%E9.png", dir.display())), Some(vec![odd]));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
