//! Attachments: pasted and dropped files and images.

use super::*;

/// An image on the system clipboard, as encoded bytes and a file extension. Uses wl-paste on
/// Wayland and xclip on X11; None when there's no image or no tool to read one.
pub(super) fn clipboard_image() -> Option<(Vec<u8>, &'static str)> {
    use std::process::Command;
    const TYPES: [(&str, &str); 4] = [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif")];
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let list = if wayland {
        Command::new("wl-paste").arg("--list-types").output().ok()?
    } else {
        Command::new("xclip").args(["-selection", "clipboard", "-t", "TARGETS", "-o"]).output().ok()?
    };
    let list = String::from_utf8_lossy(&list.stdout);
    let (ty, ext) = TYPES.into_iter().find(|(ty, _)| list.lines().any(|l| l.trim() == *ty))?;
    let out = if wayland {
        Command::new("wl-paste").args(["--no-newline", "--type", ty]).output().ok()?
    } else {
        Command::new("xclip").args(["-selection", "clipboard", "-t", ty, "-o"]).output().ok()?
    };
    (out.status.success() && !out.stdout.is_empty()).then_some((out.stdout, ext))
}

/// The attachment folder setting as a path inside the vault ("" is its top). One that leaves
/// the vault, or is hidden (the vault doesn't list hidden files), is refused.
pub(super) fn attachment_folder(setting: &str) -> std::io::Result<String> {
    let folder = crate::vault::normalize(setting.trim());
    match folder {
        Some(f) if !f.split('/').any(|p| p.starts_with('.')) => Ok(f),
        _ => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the attachment folder (in Settings) must be a folder inside the vault whose name doesn't start with a dot",
        )),
    }
}

/// Copies of dropped files into the vault, which run on other threads: a big file would hold
/// the window up, and reading it whole first would take as much memory as its size.
pub(super) struct Copies {
    tx: std::sync::mpsc::Sender<CopyDone>,
    rx: std::sync::mpsc::Receiver<CopyDone>,
    /// The files still being written.
    running: Vec<PathBuf>,
    /// The window was closed while copies ran: it closes once they are done, or at once when
    /// closed again.
    close_after: bool,
}

/// A finished copy: the file in the vault (relative and absolute), and how it went.
struct CopyDone {
    rel: String,
    abs: PathBuf,
    result: std::io::Result<()>,
}

impl Default for Copies {
    fn default() -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        Copies { tx, rx, running: Vec::new(), close_after: false }
    }
}

impl App {
    /// Takes in copies that finished: a finished image is read again (a preview may have tried
    /// it half written), and a failed copy's partial file is removed.
    pub(super) fn poll_copies(&mut self) {
        while let Ok(done) = self.copies.rx.try_recv() {
            self.copies.running.retain(|p| *p != done.abs);
            self.media.forget(&done.abs);
            if let Err(e) = done.result {
                let _ = std::fs::remove_file(&done.abs);
                self.vault.reload_path(&done.abs);
                let name = done.rel.rsplit('/').next().unwrap_or(&done.rel).to_string();
                self.toast_error(format!("Could not copy “{name}” into the vault: {e}"));
            }
        }
    }

    /// When the window is asked to close while copies run: it stays open, saying so, and
    /// closes by itself when they are done. Closing it again doesn't wait (see `finish_copies`).
    /// Call each frame.
    pub(super) fn close_after_copies(&mut self, ctx: &egui::Context) {
        let close = ctx.input(|i| i.viewport().close_requested());
        if close && !self.copies.running.is_empty() && !self.copies.close_after {
            self.copies.close_after = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            let n = self.copies.running.len();
            let what = if n == 1 { "a file".to_string() } else { format!("{n} files") };
            self.toast(format!("Closing once {what} has finished copying into the vault (close again to stop now)"));
        } else if self.copies.close_after && self.copies.running.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// At exit: removes the files of copies that didn't finish, rather than leave half a file
    /// in the vault. Waits a while for them first, unless the window was closed a second time
    /// to stop waiting (see `close_after_copies`).
    pub(super) fn finish_copies(&mut self) {
        let wait = if self.copies.close_after { Duration::ZERO } else { Duration::from_secs(60) };
        let deadline = Instant::now() + wait;
        while !self.copies.running.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.copies.rx.recv_timeout(left) {
                Ok(done) => {
                    self.copies.running.retain(|p| *p != done.abs);
                    if done.result.is_err() {
                        let _ = std::fs::remove_file(&done.abs);
                    }
                }
                Err(_) => break,
            }
        }
        for p in self.copies.running.drain(..) {
            eprintln!("musubi: {} wasn't copied in full before exit, so it was removed", p.display());
            let _ = std::fs::remove_file(&p);
        }
    }

    /// Saves pasted images and dropped files into the attachment folder and links them from
    /// the open note, at the caret (or at the end, while reading).
    pub(super) fn attachments(&mut self, ctx: &egui::Context) {
        let in_note = self.view == View::Note && self.open.is_some();
        #[cfg(all(unix, not(target_os = "macos")))]
        if let Some(dnd) = &self.wayland_dnd {
            for e in dnd.rx.try_iter() {
                match e {
                    crate::wayland_dnd::DndEvent::Hover(on) => self.drag_hover = on,
                    crate::wayland_dnd::DndEvent::Drop(files) => self.pending_attach.extend(files),
                }
            }
        }
        let hovering = self.drag_hover || ctx.input(|i| !i.raw.hovered_files.is_empty());
        if hovering && in_note {
            let r = ctx.content_rect();
            let t = &self.theme;
            let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("drop-overlay")));
            p.rect_filled(r, 0.0, with_alpha(t.bg, 0.7));
            let card = Rect::from_center_size(r.center(), vec2(320.0, 120.0));
            p.rect(card, R_LG, t.card, egui::Stroke::new(2.0_f32, t.accent), egui::StrokeKind::Inside);
            paint_icon(&p, Rect::from_center_size(card.center() - vec2(0.0, 18.0), vec2(28.0, 28.0)), Icon::Image, t.accent);
            p.text(card.center() + vec2(0.0, 24.0), Align2::CENTER_CENTER, "Drop to add to this note", egui::FontId::proportional(15.0), t.strong);
        }
        self.poll_copies();
        let mut dropped: Vec<PathBuf> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        dropped.append(&mut self.pending_attach);
        if !dropped.is_empty() {
            if !in_note {
                self.toast("Open a note first, then drop files on it");
            } else {
                let mut links = Vec::new();
                for path in dropped {
                    match self.attach_file(ctx, &path) {
                        Ok(link) => links.push(link),
                        Err(e) => self.toast_error(format!("Could not add {}: {e}", path.display())),
                    }
                }
                self.insert_links(&links);
            }
        }
        if std::mem::take(&mut self.image_paste_pending) && in_note {
            let editing = self.settings.mode != Mode::Read && ctx.memory(|m| m.has_focus(Id::unique(EDITOR_ID)));
            if (editing || self.settings.mode == Mode::Read && ctx.memory(|m| m.focused().is_none()))
                && let Some((bytes, ext)) = clipboard_image()
            {
                let name = format!("Pasted image {}", chrono::Local::now().format("%Y%m%d%H%M%S"));
                match self.save_attachment(&bytes, &name, ext) {
                    Ok(link) => self.insert_links(&[link]),
                    Err(e) => self.toast_error(format!("Could not save the pasted image: {e}")),
                }
            }
        }
    }

    /// Links a dropped file: one already in the vault is linked where it is; anything else is
    /// copied into the attachment folder. The name there is claimed at once, so the link can be
    /// written now; the copy itself runs on another thread (see `Copies`).
    pub(super) fn attach_file(&mut self, ctx: &egui::Context, path: &std::path::Path) -> std::io::Result<String> {
        // A file in a hidden folder of the vault (`.trash`, say) isn't listed, so a link to it
        // wouldn't open: it is copied in like a file from outside.
        if let Some(rel) = crate::vault::canonical(path).ok().and_then(|p| self.vault.rel_of(&p))
            && !rel.split('/').any(|p| p.starts_with('.'))
        {
            return Ok(link_for(&rel));
        }
        if path.is_dir() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "folders can't be added, only files"));
        }
        // Opened first: a file that can't be read claims no name.
        let mut src = std::fs::File::open(path)?;
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        let (rel, abs, mut dest) = self.claim_attachment(&stem, &ext)?;
        let (tx, ctx) = (self.copies.tx.clone(), ctx.clone());
        self.copies.running.push(abs.clone());
        let done = CopyDone { rel: rel.clone(), abs, result: Ok(()) };
        std::thread::spawn(move || {
            let result = std::io::copy(&mut src, &mut dest).and_then(|_| dest.sync_all());
            let _ = tx.send(CopyDone { result, ..done });
            ctx.request_repaint();
        });
        self.vault.add_file(&rel);
        Ok(link_for(&rel))
    }

    pub(super) fn save_attachment(&mut self, bytes: &[u8], stem: &str, ext: &str) -> std::io::Result<String> {
        let (rel, abs, mut file) = self.claim_attachment(stem, ext)?;
        use std::io::Write;
        if let Err(e) = file.write_all(bytes) {
            drop(file);
            let _ = std::fs::remove_file(&abs);
            return Err(e);
        }
        self.vault.add_file(&rel);
        Ok(link_for(&rel))
    }

    /// Makes a new, empty file in the attachment folder named after `stem` and `ext` (with a
    /// number added when the name is taken). Returns its relative and absolute paths, open.
    fn claim_attachment(&mut self, stem: &str, ext: &str) -> std::io::Result<(String, PathBuf, std::fs::File)> {
        let folder = attachment_folder(&self.settings.attachment_folder)?;
        let dir = if folder.is_empty() { self.vault.root.clone() } else { self.vault.root.join(&folder) };
        std::fs::create_dir_all(&dir)?;
        let dot = if ext.is_empty() { String::new() } else { format!(".{ext}") };
        // A name starting with a dot (`.notes.png`) would be hidden: the vault never lists it.
        let stem = match stem.trim_start_matches('.') {
            "" => "file",
            s => s,
        };
        // `create_new` claims the name: nothing already there is written over, not even
        // through a broken link.
        let mut n = 0;
        let (name, file) = loop {
            let name = if n == 0 { format!("{stem}{dot}") } else { format!("{stem} {n}{dot}") };
            match std::fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&name)) {
                Ok(f) => break (name, f),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => return Err(e),
            }
        };
        let abs = dir.join(&name);
        let rel = if folder.is_empty() { name } else { format!("{folder}/{name}") };
        Ok((rel, abs, file))
    }

    pub(super) fn insert_links(&mut self, links: &[String]) {
        if links.is_empty() {
            return;
        }
        let Some(open) = &mut self.open else { return };
        let text = links.join("\n");
        if self.settings.mode == Mode::Read {
            let sep = if open.buffer.is_empty() || open.buffer.ends_with("\n\n") {
                ""
            } else if open.buffer.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            open.buffer.push_str(&format!("{sep}{text}\n"));
        } else {
            let at = char_to_byte(&open.buffer, self.editor_cursor.min(open.buffer.chars().count()));
            open.buffer.insert_str(at, &text);
            self.pending_cursor = Some(self.editor_cursor + text.chars().count());
        }
        open.edited();
        let n = links.len();
        self.toast(if n == 1 { "Added to the note".to_string() } else { format!("Added {n} files to the note") });
    }

    // ---------- bookmarks ----------
}

#[cfg(test)]
mod tests {
    use super::attachment_folder;

    #[test]
    fn attachment_folder_stays_in_the_vault() {
        assert_eq!(attachment_folder(" /attachments/ ").unwrap(), "attachments");
        assert_eq!(attachment_folder("a/./b/../c").unwrap(), "a/c");
        assert_eq!(attachment_folder("").unwrap(), "");
        for bad in ["../x", "a/../../x", ".assets", "a/.hidden"] {
            assert!(attachment_folder(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    /// A dropped file is linked at once and copied in full on another thread; at exit, a copy
    /// still running is waited for, and closing the window waits for it too, unless closed again.
    #[test]
    fn dropped_files_are_copied_in_the_background() {
        let root = std::env::temp_dir().join(format!("rn-attach-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (dir, outside) = (root.join("v"), root.join("out"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        // Bigger than any copy buffer, with no repeating pattern a short copy could hide.
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        std::fs::write(outside.join("clip.bin"), &big).unwrap();
        std::fs::write(outside.join("small.png"), b"png").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);

        let link = app.attach_file(&ctx, &outside.join("clip.bin")).unwrap();
        assert_eq!(link, "[[clip.bin]]");
        assert!(app.vault.files.contains("attachments/clip.bin"), "listed before the copy ends");
        let link = app.attach_file(&ctx, &outside.join("small.png")).unwrap();
        assert_eq!(link, "![[small.png]]");
        app.finish_copies();
        assert!(app.copies.running.is_empty());
        assert_eq!(std::fs::read(dir.join("attachments/clip.bin")).unwrap(), big);
        assert_eq!(std::fs::read(dir.join("attachments/small.png")).unwrap(), b"png");
        // The same name again gets a number.
        assert_eq!(app.attach_file(&ctx, &outside.join("small.png")).unwrap(), "![[small 1.png]]");
        app.finish_copies();

        // A file in a hidden folder of the vault isn't listed there, so it is copied in.
        std::fs::create_dir_all(dir.join(".trash")).unwrap();
        std::fs::write(dir.join(".trash/old.png"), b"old").unwrap();
        assert_eq!(app.attach_file(&ctx, &dir.join(".trash/old.png")).unwrap(), "![[old.png]]");
        app.finish_copies();
        assert_eq!(std::fs::read(dir.join("attachments/old.png")).unwrap(), b"old");

        // A file that can't be read claims no name.
        assert!(app.attach_file(&ctx, &outside.join("missing.txt")).is_err());
        assert!(!dir.join("attachments/missing.txt").exists());

        // A copy that fails takes its partial file away again.
        let (tx, abs) = (app.copies.tx.clone(), dir.join("attachments/clip.bin"));
        app.copies.running.push(abs.clone());
        tx.send(CopyDone { rel: "attachments/clip.bin".into(), abs: abs.clone(), result: Err(std::io::Error::other("disk full")) }).unwrap();
        app.poll_copies();
        assert!(!abs.exists() && !app.vault.files.contains("attachments/clip.bin"));
        assert!(app.toasts.last().is_some_and(|t| t.error && t.text.contains("disk full")));

        // Closing while a copy runs: the window stays until it is done, then closes itself.
        let close_input = || {
            let mut input = egui::RawInput::default();
            input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            input
        };
        let commands = |out: egui::FullOutput| out.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
        app.copies.running.push(abs.clone());
        let mut out = ctx.run_pass(close_input(), |ctx| app.close_after_copies(ctx));
        out.textures_delta.clear();
        assert!(commands(out).contains(&egui::ViewportCommand::CancelClose));
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| app.close_after_copies(ctx));
        out.textures_delta.clear();
        assert!(!commands(out).contains(&egui::ViewportCommand::Close), "still copying");
        tx.send(CopyDone { rel: "attachments/clip.bin".into(), abs: abs.clone(), result: Ok(()) }).unwrap();
        app.poll_copies();
        let mut out = ctx.run_pass(egui::RawInput::default(), |ctx| app.close_after_copies(ctx));
        out.textures_delta.clear();
        assert!(commands(out).contains(&egui::ViewportCommand::Close));
        // Closed a second time instead, it closes at once, and doesn't wait at exit.
        app.copies.running.push(abs.clone());
        let mut out = ctx.run_pass(close_input(), |ctx| app.close_after_copies(ctx));
        out.textures_delta.clear();
        assert!(!commands(out).contains(&egui::ViewportCommand::CancelClose));
        let started = Instant::now();
        app.finish_copies();
        assert!(started.elapsed() < Duration::from_secs(5) && app.copies.running.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
