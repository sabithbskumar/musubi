//! The open note: saving (and outside changes), opening, history, creating, renaming, deleting,
//! following changes on disk, and PDF export.

use super::*;

impl App {
    /// Saves the open note's edits. Returns whether they are on disk now: false when a conflict
    /// is open (or this save found one), or the write failed.
    pub(super) fn save_current(&mut self) -> bool {
        let Some(open) = &mut self.open else { return true };
        if open.conflict.is_some() {
            return !open.dirty;
        }
        if !open.dirty {
            return true;
        }
        // The file is read first: if something else changed it since it was loaded, writing
        // would throw that change away, so the user is asked instead. The watcher may not have
        // reported the change yet, so the file itself is checked.
        let abs = self.vault.abs(&open.rel);
        match std::fs::read(&abs) {
            Ok(bytes) if bytes != open.base.as_bytes() => {
                if bytes == open.buffer.as_bytes() {
                    // Already holds these edits (another copy of the app saved the same text).
                    open.base = open.buffer.clone();
                    open.dirty = false;
                    open.saved();
                    return true;
                }
                open.conflict = Some(Conflict::Changed);
                return false;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                open.conflict = Some(Conflict::Deleted);
                return false;
            }
            _ => {}
        }
        // Undoing back to the saved text needs no write.
        if open.buffer == open.base {
            open.dirty = false;
            open.saved();
            return true;
        }
        match self.vault.write(&open.rel, &open.buffer) {
            Ok(()) => {
                open.dirty = false;
                open.base = open.buffer.clone();
                open.saved();
                true
            }
            Err(e) => {
                open.save_failed();
                self.toast_error(format!("Save failed: {e}"));
                false
            }
        }
    }

    /// Settles a conflict between the open note's edits and its file.
    pub(super) fn resolve_conflict(&mut self, keep_mine: bool) {
        let Some(open) = &mut self.open else { return };
        let Some(conflict) = open.conflict else { return };
        if keep_mine {
            match self.vault.write(&open.rel, &open.buffer) {
                Ok(()) => {
                    open.base = open.buffer.clone();
                    open.dirty = false;
                    open.conflict = None;
                    open.saved();
                }
                Err(e) => self.toast_error(format!("Save failed: {e}")),
            }
            return;
        }
        match conflict {
            Conflict::Changed => match std::fs::read(self.vault.abs(&open.rel)).map(String::from_utf8) {
                Ok(Ok(text)) => open.reload(&text),
                // Loading it anyway would swap the bytes that aren't text for U+FFFD, and the
                // next save would write that over the file.
                Ok(Err(_)) => self.toast_error("The file isn't plain text any more, so it can't be loaded; your edits are kept"),
                Err(e) => self.toast_error(format!("Couldn't read the file: {e}")),
            },
            Conflict::Deleted => {
                self.open = None;
                self.prune_tabs();
                if self.view == View::Note {
                    self.go_home();
                }
            }
        }
    }

    /// When leaving a note (or quitting) with a conflict still open: the edits go to a copy
    /// next to the note, so neither text is lost.
    pub(super) fn save_conflict_copy(&mut self) {
        let Some(open) = &mut self.open else { return };
        if open.conflict.is_none() || !open.dirty {
            return;
        }
        let base = format!("{} (unsaved edits)", stem_of(&open.rel));
        // `create_note` never replaces a file: one that took the free name since it was picked
        // only sends the copy to the next name.
        let mut tries = 0;
        let (rel, res) = loop {
            let rel = self.vault.unique_path(parent_of(&open.rel), &base);
            match self.vault.create_note(&rel, &open.buffer) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => tries += 1,
                res => break (rel, res),
            }
        };
        match res {
            Ok(()) => {
                open.dirty = false;
                open.saved();
                open.conflict = None;
                self.toast(format!("Your unsaved edits were kept in “{}”", stem_of(&rel)));
            }
            Err(e) => self.toast_error(format!("Couldn't keep your unsaved edits: {e}")),
        }
    }

    /// Opens a note, or another file of the vault: see `open_file`.
    /// Returns whether it is on screen now: false when it doesn't exist, or the note being left
    /// had edits that couldn't be kept (see `leave_note`).
    pub(super) fn open_note(&mut self, rel: &str, push_history: bool) -> bool {
        if !self.vault.notes.contains_key(rel) && self.vault.files.contains(rel) {
            return self.open_file(rel, push_history);
        }
        if self.open.as_ref().is_some_and(|o| o.rel == rel) {
            self.show_note_view();
            return true;
        }
        if !self.vault.notes.contains_key(rel) || !self.leave_note() {
            return false;
        }
        let Some(note) = self.vault.notes.get(rel) else { return false };
        self.open = Some(OpenNote::new(rel.to_string(), note.content.clone()));
        self.viewing = None;
        self.vim.reset();
        self.vim_set = None;
        self.complete = None;
        self.note_switched = Instant::now();
        self.view = View::Note;
        self.settings.last_note = Some(rel.to_string());
        self.place_in_tab(rel, push_history);
        true
    }

    /// Opens a file that isn't a note: an image in the front tab, as Obsidian does; anything
    /// else in its own app. Returns whether it is on screen now (see `open_note`).
    pub(super) fn open_file(&mut self, rel: &str, push_history: bool) -> bool {
        if !crate::media::is_image(rel) {
            self.open_vault_file(rel);
            return false;
        }
        if self.viewing.as_deref() == Some(rel) {
            self.view = View::File;
            return true;
        }
        if !self.leave_note() {
            return false;
        }
        self.open = None;
        self.viewing = Some(rel.to_string());
        self.complete = None;
        self.view = View::File;
        self.place_in_tab(rel, push_history);
        true
    }

    /// Puts what was just opened in the front tab and its history, and shows it in the tree.
    fn place_in_tab(&mut self, rel: &str, push_history: bool) {
        self.reveal = Some(rel.to_string());
        if self.tabs.is_empty() {
            self.tabs.push(Tab::default());
            self.active_tab = 0;
        }
        self.tabs[self.active_tab].rel = Some(rel.to_string());
        if push_history {
            self.history.truncate(self.hist_pos + if self.history.is_empty() { 0 } else { 1 });
            if self.history.last().map(|s| s.as_str()) != Some(rel) {
                self.history.push(rel.to_string());
            }
            self.hist_pos = self.history.len() - 1;
        }
    }

    /// Commits a half-edited title and saves, before the note leaves the screen. Edits that
    /// couldn't be saved (the write failed) go to a copy in Musubi's config folder, as the note's
    /// own folder may be what fails. Returns false when even that failed: the edits exist only
    /// in memory, so the note must stay open.
    #[must_use]
    pub(super) fn leave_note(&mut self) -> bool {
        self.commit_title();
        self.save_current();
        self.save_conflict_copy();
        let Some(o) = &mut self.open else { return true };
        if !o.dirty {
            return true;
        }
        let name = stem_of(&o.rel).to_string();
        match rescue_copy(o) {
            Ok(path) => {
                o.dirty = false;
                o.saved();
                o.conflict = None;
                self.toast_error(format!("“{name}” couldn't be saved, so your edits were kept in {}", path.display()));
                true
            }
            Err(e) => {
                self.toast_error(format!("Staying on “{name}”: its edits couldn't be saved anywhere ({e})"));
                false
            }
        }
    }

    /// Renames the open note to the title typed above it, if that differs. The title field
    /// commits when it loses focus, which never happens when the window just closes.
    pub(super) fn commit_title(&mut self) {
        if let Some(o) = &self.open
            && o.title.trim() != stem_of(&o.rel)
            && !o.title.trim().is_empty()
        {
            let (from, title) = (o.rel.clone(), o.title.clone());
            self.rename(&from, false, &title);
        }
    }

    // ---------- tabs ----------

    pub(super) fn go_back(&mut self) {
        if !matches!(self.view, View::Note | View::File) && self.show_front_view() {
            return;
        }
        if self.hist_pos > 0 {
            self.hist_pos -= 1;
            let rel = self.history[self.hist_pos].clone();
            if !self.open_note(&rel, false) {
                self.hist_pos += 1;
            }
        }
    }

    pub(super) fn go_forward(&mut self) {
        if self.hist_pos + 1 < self.history.len() {
            self.hist_pos += 1;
            let rel = self.history[self.hist_pos].clone();
            if !self.open_note(&rel, false) {
                self.hist_pos -= 1;
            }
        }
    }

    pub(super) fn current_folder(&self) -> String {
        self.open.as_ref().map(|o| parent_of(&o.rel).to_string()).unwrap_or_default()
    }

    pub(super) fn new_note_in(&mut self, folder: &str, name: &str) {
        let rel = self.vault.unique_path(folder, name);
        match self.vault.create_note(&rel, "") {
            // Not opened (the note being left couldn't be kept): the title focused would be
            // that note's, and typing would rename it.
            Ok(()) if !self.open_note(&rel, true) => {}
            Ok(()) => {
                if self.settings.mode == Mode::Read {
                    self.settings.mode = Mode::Edit;
                }
                // Select the inline title so the user can type a name right away.
                self.focus_title = true;
            }
            Err(e) => self.toast_error(format!("Could not create note: {e}")),
        }
    }

    pub(super) fn open_or_create(&mut self, target: &str) {
        // A path with `.` or `..` in it is read as the plain path it names, and one that climbs
        // out of the vault is refused: following a link must never touch files outside it.
        let name = target.split(['#', '|']).next().unwrap_or(target).trim();
        // On Windows `\` separates folders too (see `normalize`).
        if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
            let Some(clean) = crate::vault::normalize(name) else {
                self.toast_error("Not following a link to a note outside the vault");
                return;
            };
            if clean.is_empty() {
                return;
            }
            if clean != name.trim_start_matches('/') {
                let rest = target.find(['#', '|']).map(|i| &target[i..]).unwrap_or("");
                return self.open_or_create(&format!("{clean}{rest}"));
            }
        }
        if let Some(rel) = self.vault.resolve(target) {
            if !self.open_note(&rel, true) {
                return;
            }
            if let Some(h) = target.split_once('#').map(|(_, h)| h.trim().to_lowercase())
                && let Some(line) =
                    markdown::headings(&self.vault.notes[&rel].content).into_iter().find(|x| x.text.to_lowercase() == h).map(|x| x.line)
            {
                self.jump_to_line(line);
            }
            return;
        }
        let name = target.split(['#', '|']).next().unwrap_or(target).trim();
        if name.is_empty() {
            return;
        }
        // A link to an attachment (`![[pic.png]]`, `[[report.pdf]]`) opens the file, rather than
        // making a note named after it.
        let from = self.open.as_ref().map(|o| o.rel.clone()).unwrap_or_default();
        if let Some(file) = self.vault.resolve_file(name, &from) {
            self.open_vault_file(&file);
            return;
        }
        let file_name = name.rsplit('/').next().unwrap_or(name);
        if crate::media::is_image(file_name) || file_name.to_lowercase().ends_with(".pdf") {
            self.toast_error(format!("“{file_name}” isn't in the vault"));
            return;
        }
        let rel = if name.contains('/') { format!("{}.md", name.trim_start_matches('/')) } else { format!("{name}.md") };
        match self.vault.create_note(&rel, "") {
            Ok(()) => {
                self.toast(format!("Created “{}”", stem_of(&rel)));
                if self.open_note(&rel, true) && self.settings.mode == Mode::Read {
                    self.settings.mode = Mode::Edit;
                }
            }
            Err(e) => self.toast_error(format!("Could not create note: {e}")),
        }
    }

    pub(super) fn open_daily(&mut self) {
        let today = chrono::Local::now();
        let name = today.format("%Y-%m-%d").to_string();
        let rel = format!("Daily/{name}.md");
        if !self.vault.notes.contains_key(&rel) {
            let mut content = format!("# {}\n\n## Tasks\n- [ ] \n\n## Notes\n\n", today.format("%A, %B %-d"));
            let tpl = self.settings.daily_template.trim().to_string();
            if !tpl.is_empty() {
                match self.vault.resolve(&tpl).and_then(|r| self.vault.notes.get(&r)) {
                    Some(n) => content = crate::templates::expand(&n.content, &name, &today),
                    None => self.toast_error(format!("Daily note template “{tpl}” not found; used the default")),
                }
            }
            if let Err(e) = self.vault.create_note(&rel, &content) {
                self.toast_error(format!("Could not create daily note: {e}"));
                return;
            }
            self.toast("Started today's note");
        }
        self.open_note(&rel, true);
    }

    pub(super) fn jump_to_line(&mut self, line: usize) {
        let Some(open) = &self.open else { return };
        if self.settings.mode == Mode::Read {
            let hs = markdown::headings(&open.buffer);
            self.scroll_to_line = hs.iter().rev().find(|h| h.line <= line).map(|h| h.line);
        } else {
            let byte: usize = open.buffer.split_inclusive('\n').take(line).map(|l| l.len()).sum();
            self.pending_cursor = Some(open.buffer[..byte.min(open.buffer.len())].chars().count());
            self.scroll_to_line = markdown::headings(&open.buffer).iter().find(|h| h.line == line).map(|h| h.line);
        }
    }

    pub(super) fn rename(&mut self, from: &str, folder: bool, new_name: &str) {
        if !folder && self.vault.files.contains(from) {
            self.rename_file(from, new_name);
            return;
        }
        let new_name = new_name.trim();
        // `.md` is a note's extension; a folder may be called `x.md`.
        let new_name = if folder { new_name } else { new_name.strip_suffix(".md").unwrap_or(new_name) };
        if let Some(why) = bad_name(new_name) {
            self.toast_error(why);
            if let Some(o) = &mut self.open {
                o.title = stem_of(&o.rel).to_string();
            }
            return;
        }
        let parent = parent_of(from);
        let to = match (parent.is_empty(), folder) {
            (true, true) => new_name.to_string(),
            (true, false) => format!("{new_name}.md"),
            (false, true) => format!("{parent}/{new_name}"),
            (false, false) => format!("{parent}/{new_name}.md"),
        };
        if to == from {
            return;
        }
        if !self.save_before_move("renamed", self.open_is_in(from, folder)) {
            if let Some(o) = &mut self.open {
                o.title = stem_of(&o.rel).to_string();
            }
            return;
        }
        if folder {
            match self.vault.rename_folder(from, &to) {
                Ok(relinked) => {
                    self.follow_move(from, &to, true);
                    self.links_rewritten(&relinked);
                }
                Err(e) => self.toast_error(format!("Rename failed: {e}")),
            }
            return;
        }
        match self.vault.rename_note(from, &to) {
            Ok(relinked) => {
                self.follow_move(from, &to, false);
                self.links_rewritten(&relinked);
            }
            Err(e) => {
                self.toast_error(format!("Rename failed: {e}"));
                if let Some(o) = &mut self.open {
                    o.title = stem_of(&o.rel).to_string();
                }
            }
        }
    }

    /// Saves the open note before a move, which may rewrite links in it. When the move takes
    /// the open note along (`moves_open`) and its edits aren't on disk (a conflict is open, or
    /// the write failed), it is refused: false, with a toast. Any other move goes ahead: if it
    /// rewrites links in the open note while edits are unsaved, the note gets the conflict
    /// banner and keeps both texts (see `reload_rewritten`).
    pub(super) fn save_before_move(&mut self, verb: &str, moves_open: bool) -> bool {
        if self.save_current() || !moves_open {
            return true;
        }
        if let Some(o) = &self.open {
            let name = stem_of(&o.rel).to_string();
            let why = if o.conflict.is_some() { "settle the conflict first" } else { "it couldn't be saved" };
            self.toast_error(format!("Not {verb}: “{name}” has unsaved edits ({why})"));
        }
        false
    }

    /// Whether the open note is `rel`, or inside it when it is a folder.
    pub(super) fn open_is_in(&self, rel: &str, folder: bool) -> bool {
        self.open.as_ref().is_some_and(|o| o.rel == rel || folder && o.rel.starts_with(&format!("{rel}/")))
    }

    /// Renames a file that isn't a note. `new_name` may leave out the extension, which is kept.
    fn rename_file(&mut self, from: &str, new_name: &str) {
        let new_name = new_name.trim();
        if let Some(why) = bad_name(new_name) {
            self.toast_error(why);
            return;
        }
        let file = from.rsplit('/').next().unwrap_or(from);
        let ext = file.rsplit_once('.').map(|(_, e)| format!(".{e}")).unwrap_or_default();
        let name =
            if ext.is_empty() || new_name.to_lowercase().ends_with(&ext.to_lowercase()) { new_name.to_string() } else { format!("{new_name}{ext}") };
        let parent = parent_of(from);
        let to = if parent.is_empty() { name } else { format!("{parent}/{name}") };
        // Not a note: the open note never moves with it.
        if to == from || !self.save_before_move("renamed", false) {
            return;
        }
        match self.vault.rename_file(from, &to) {
            Ok(relinked) => {
                self.follow_move(from, &to, false);
                self.links_rewritten(&relinked);
            }
            Err(e) => self.toast_error(format!("Rename failed: {e}")),
        }
    }

    /// After `from` was renamed or moved to `to` (a folder, with `folder`): the open note, the
    /// file on screen, history, tabs and bookmarks follow it.
    pub(super) fn follow_move(&mut self, from: &str, to: &str, folder: bool) {
        let prefix = format!("{from}/");
        let moved = |r: &str| -> Option<String> {
            if folder { r.strip_prefix(&prefix).map(|rest| format!("{to}/{rest}")) } else { (r == from).then(|| to.to_string()) }
        };
        if let Some(o) = &mut self.open
            && let Some(new) = moved(&o.rel)
        {
            o.rel = new;
            o.title = stem_of(&o.rel).to_string();
            self.settings.last_note = Some(o.rel.clone());
        }
        if let Some(v) = &mut self.viewing
            && let Some(new) = moved(v)
        {
            *v = new;
        }
        self.rewrite_history(moved);
    }

    /// After a rename rewrote links: the open note shows its new text, and a toast says how
    /// many notes changed, or which ones still link to the old name.
    pub(super) fn links_rewritten(&mut self, relinked: &Relinked) {
        let touched = &relinked.touched;
        self.reload_rewritten(touched);
        if !relinked.failed.is_empty() {
            self.toast_error(format!("Renamed, but {}", links_not_updated(&relinked.failed)));
        } else if !touched.is_empty() {
            let s = if touched.len() == 1 { "" } else { "s" };
            self.toast(format!("Renamed, and updated links in {} note{s}", touched.len()));
        }
    }

    /// Shows the new text of the open note when a rename rewrote it.
    pub(super) fn reload_rewritten(&mut self, touched: &[String]) {
        if let Some(o) = &mut self.open
            && touched.contains(&o.rel)
            && let Some(n) = self.vault.notes.get(&o.rel)
        {
            if o.dirty {
                // Edits made since the last save would be written over the rewritten links.
                o.conflict = Some(Conflict::Changed);
            } else {
                o.reload(&n.content);
            }
        }
    }

    pub(super) fn rewrite_history(&mut self, f: impl Fn(&str) -> Option<String>) {
        if let Some(marks) = self.settings.bookmarks.get_mut(&self.vault.root.to_string_lossy().into_owned()) {
            for m in marks.iter_mut() {
                if let Some(n) = f(m) {
                    *m = n;
                }
            }
        }
        let tabs = self.tabs.iter_mut().chain(self.closed_tabs.iter_mut());
        let paths = tabs.flat_map(|t| t.history.iter_mut().chain(t.rel.iter_mut()));
        for h in self.history.iter_mut().chain(paths) {
            if let Some(n) = f(h) {
                *h = n;
            }
        }
    }

    /// Moves a note, file or folder to the trash. Returns whether it went.
    pub(super) fn delete(&mut self, rel: &str, folder: bool, announce: bool) -> bool {
        let hit = |r: &str| r == rel || (folder && r.starts_with(&format!("{rel}/")));
        let affects_open = self.open.as_ref().is_some_and(|o| hit(&o.rel));
        let affects_viewing = self.viewing.as_deref().is_some_and(hit);
        if affects_open {
            // The trashed copy gets the latest edits; and if the delete fails, the note stays
            // open with them.
            self.save_current();
            // Not saved (a conflict is open, or the write failed): the trashed copy wouldn't
            // have them, and closing the note would lose them.
            if let Some(o) = &self.open
                && o.dirty
            {
                let name = stem_of(&o.rel).to_string();
                let why = if o.conflict.is_some() { "settle the conflict first" } else { "it couldn't be saved" };
                self.toast_error(format!("Not deleted: “{name}” has unsaved edits ({why})"));
                return false;
            }
        }
        let result = self.vault.delete(rel);
        let went = result.is_ok();
        if (affects_open || affects_viewing) && result.is_ok() {
            self.open = None;
            self.viewing = None;
            if matches!(self.view, View::Note | View::File) {
                self.go_home();
            }
        }
        match result {
            Ok(went) if announce => {
                let place = match went {
                    crate::trash::Trashed::System => "the trash",
                    crate::trash::Trashed::Vault => "the vault's .trash folder",
                };
                self.toast(format!("Moved “{}” to {place}", if folder { rel } else { stem_of(rel) }));
            }
            Ok(_) => {}
            Err(e) => self.toast_error(format!("Delete failed: {e}")),
        }
        // Back and forward carry on from the same place: the entry shown stays current, or the
        // one before it when it is the one deleted.
        let pos = self.hist_pos.min(self.history.len());
        let kept_before = self.history[..pos].iter().filter(|h| self.vault.has(h)).count();
        let current_kept = self.history.get(pos).is_some_and(|h| self.vault.has(h));
        self.history.retain(|h| self.vault.has(h));
        let pos = if current_kept { kept_before } else { kept_before.saturating_sub(1) };
        self.hist_pos = pos.min(self.history.len().saturating_sub(1));
        if let Some(marks) = self.settings.bookmarks.get_mut(&self.vault.root.to_string_lossy().into_owned()) {
            marks.retain(|m| self.vault.notes.contains_key(m));
        }
        self.prune_tabs();
        went
    }

    pub(super) fn process_fs_events(&mut self, ctx: &egui::Context) {
        self.media.poll(ctx);
        let Some(rx) = &self.fs_rx else { return };
        let mut paths = Vec::new();
        let mut lost = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                // The system dropped events (its queue overflowed, say): only a full read of
                // the vault catches up.
                Ok(ev) if ev.need_rescan() => lost = true,
                Ok(ev) => paths.extend(ev.paths),
                Err(_) => lost = true,
            }
        }
        if lost {
            self.media.clear();
            if self.rescan.is_some() {
                self.rescan_again = true;
            } else {
                self.start_rescan(ctx);
            }
        }
        // A full read finished: the paths it found changed are read again below, with the rest.
        let mut caught_up = false;
        if let Some(rx) = &self.rescan {
            match rx.try_recv() {
                Ok(Ok(fresh)) => {
                    self.rescan = None;
                    caught_up = self.vault.catch_up(fresh);
                }
                Ok(Err(e)) => {
                    self.rescan = None;
                    self.toast_error(format!("Couldn't read the vault again: {e}"));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rescan = None,
            }
            if self.rescan.is_none() && std::mem::take(&mut self.rescan_again) {
                self.start_rescan(ctx);
            }
        }
        if paths.is_empty() && !caught_up {
            return;
        }
        paths.sort();
        paths.dedup();
        for p in &paths {
            self.media.forget(p);
        }
        let changed = !paths.is_empty() && self.vault.reload_paths(&paths);
        if !changed && !caught_up {
            return;
        }
        self.sync_open_note();
        self.prune_tabs();
        if !self.search_query.is_empty() {
            self.run_search();
        }
    }

    /// Reads the whole vault on another thread (a big one takes a while), for when change events
    /// were lost; `process_fs_events` applies the result.
    fn start_rescan(&mut self, ctx: &egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, ctx) = (self.vault.root.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Vault::open(root));
            ctx.request_repaint();
        });
        self.rescan = Some(rx);
    }

    /// At exit, edits that still couldn't be saved (the write failed) go to Musubi's config
    /// folder, as nobody is left to see an error. The next start says where they are.
    pub(super) fn rescue_unsaved(&mut self) {
        let Some(o) = &self.open else { return };
        if !o.dirty {
            return;
        }
        match rescue_copy(o) {
            Ok(path) => eprintln!("musubi: unsaved edits to {} kept in {}", o.rel, path.display()),
            Err(e) => eprintln!("musubi: couldn't keep unsaved edits to {}: {e}", o.rel),
        }
    }

    /// At start: says if edits were kept by `rescue_unsaved` at an earlier exit.
    /// Each file is announced once: the names already pointed out are kept in the settings.
    pub(super) fn announce_rescued(&mut self) {
        let Some(dir) = rescue_dir() else { return };
        let names: Vec<String> = std::fs::read_dir(&dir).map_or(vec![], |d| {
            d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "md")).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
        });
        let n = names.iter().filter(|f| !self.settings.rescued_seen.contains(f)).count();
        // Files deleted since are forgotten, so the list doesn't grow.
        self.settings.rescued_seen = names;
        if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            self.toast_error(format!("Edits that couldn't be saved at an earlier exit are in {} ({n} new file{s})", dir.display()));
        }
    }

    /// After files changed on disk: the open note takes its file's new text, or, with unsaved
    /// edits, shows the conflict banner (or closes, when its file is gone and nothing is lost).
    pub(super) fn sync_open_note(&mut self) {
        // The file on screen is gone.
        if self.viewing.as_ref().is_some_and(|v| !self.vault.files.contains(v)) {
            self.viewing = None;
            if self.view == View::File {
                self.go_home();
            }
        }
        if let Some(o) = &mut self.open {
            match self.vault.notes.get(&o.rel) {
                Some(n) if n.content != o.base => {
                    if !o.dirty {
                        o.reload(&n.content);
                    } else if n.content == o.buffer {
                        o.base = n.content.clone();
                        o.dirty = false;
                        o.saved();
                    } else {
                        o.conflict = Some(Conflict::Changed);
                    }
                }
                // The file is back.
                Some(_) if o.conflict == Some(Conflict::Deleted) => o.conflict = None,
                Some(_) => {}
                None if !o.dirty => {
                    self.open = None;
                    if self.view == View::Note {
                        self.go_home();
                    }
                }
                None => o.conflict = Some(Conflict::Deleted),
            }
        }
    }

    /// Asks where to save with the system's save dialog, suggesting the Downloads folder. The
    /// dialog runs on its own thread, so the window keeps drawing; `poll_pdf_pick` exports once
    /// a file is chosen. (The dialog itself asks before replacing a file.)
    pub(super) fn export_pdf(&mut self, ctx: &egui::Context) {
        let Some(open) = self.open.as_ref().filter(|_| self.view == View::Note) else {
            self.toast("Open a note to export it");
            return;
        };
        if self.pdf_pick.is_some() {
            return;
        }
        let rel = open.rel.clone();
        let dir = dirs::download_dir().or_else(dirs::document_dir).or_else(dirs::home_dir).unwrap_or_default();
        // Made here: on macOS the dialog has to be created on the main thread.
        let pick = rfd::AsyncFileDialog::new()
            .set_title("Export to PDF")
            .set_directory(dir)
            .set_file_name(format!("{}.pdf", stem_of(&rel)))
            .add_filter("PDF", &["pdf"])
            .save_file();
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let path = pollster::block_on(pick).map(|f| f.path().to_path_buf());
            let _ = tx.send(path);
            ctx.request_repaint();
        });
        self.pdf_pick = Some((rel, rx));
    }

    /// Exports once the save dialog from `export_pdf` returns a file.
    pub(super) fn poll_pdf_pick(&mut self) {
        let Some((rel, rx)) = &self.pdf_pick else { return };
        match rx.try_recv() {
            Ok(Some(path)) => {
                let rel = rel.clone();
                self.pdf_pick = None;
                // The dialog doesn't block the window: another note may be open by now.
                if self.open.as_ref().is_some_and(|o| o.rel == rel) {
                    self.write_pdf(path);
                } else {
                    self.toast_error(format!("Not exported: “{}” isn't open any more", stem_of(&rel)));
                }
            }
            Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => self.pdf_pick = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Writes the open note as a PDF to `path`, replacing any file there.
    pub(super) fn write_pdf(&mut self, mut path: PathBuf) {
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("pdf")) {
            path.set_extension("pdf");
        }
        let Some(open) = &mut self.open else { return };
        let title = stem_of(&open.rel).to_string();
        let rel = open.rel.clone();
        let doc = open.doc();
        match crate::pdf::export(doc, &title, &rel, &self.vault, &mut self.media, self.theme.accent) {
            Ok(bytes) => match crate::vault::write_atomic(&path, &bytes) {
                Ok(_) => self.toast(format!("Exported to {}", path.display())),
                Err(e) => self.toast_error(format!("Could not write {}: {e}", path.display())),
            },
            Err(e) => self.toast_error(format!("Export failed: {e}")),
        }
    }

    // ---------- link previews ----------
}

/// What a link reads as its own in a name: `#` starts a heading, `|` an alias, and `[` and `]`
/// open and close the link. A note named with one couldn't be linked, and renaming one to such
/// a name would break the links rewritten to it.
const LINK_CHARS: [char; 4] = ['#', '|', '[', ']'];

/// Why `name`, typed for a note, folder or file, can't be used; None when it can.
pub(super) fn bad_name(name: &str) -> Option<&'static str> {
    if name.is_empty() || name.contains(['/', '\\']) {
        Some("Names can't be empty or contain slashes")
    } else if name.contains(LINK_CHARS) {
        Some("Names can't contain # | [ or ], as links read them as their own")
    } else {
        None
    }
}

/// Says which notes still link to an old name because rewriting them failed, for a toast.
pub(super) fn links_not_updated(failed: &[(String, String)]) -> String {
    let names: Vec<String> = failed.iter().take(3).map(|(rel, _)| format!("“{}”", stem_of(rel))).collect();
    let more = failed.len().saturating_sub(names.len());
    let list = if more > 0 { format!("{} and {more} more", names.join(", ")) } else { names.join(", ") };
    let why = &failed[0].1;
    format!("links in {list} couldn't be updated ({why})")
}

/// Where `rescue_unsaved` keeps edits.
fn rescue_dir() -> Option<std::path::PathBuf> {
    crate::config_dir().map(|d| d.join("musubi").join("unsaved"))
}

/// Writes the open note's text to a new file in `rescue_dir`, and returns where.
fn rescue_copy(o: &OpenNote) -> std::io::Result<PathBuf> {
    let dir = rescue_dir().ok_or_else(|| std::io::Error::other("no config folder"))?;
    std::fs::create_dir_all(&dir)?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H-%M-%S");
    let stem = stem_of(&o.rel);
    // Two in the same second get their own files. Each name is claimed by creating the file, so
    // an earlier rescue that appeared since is never written over.
    for n in 0..1000 {
        let path = dir.join(if n == 0 { format!("{stem} {stamp}.md") } else { format!("{stem} {stamp} {n}.md") });
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
        return crate::vault::write_atomic(&path, o.buffer.as_bytes()).map(|_| path.clone()).inspect_err(|_| {
            let _ = std::fs::remove_file(&path);
        });
    }
    Err(std::io::Error::other("no free name for the rescued edits"))
}

#[cfg(test)]
mod conflict_tests {
    use super::*;

    /// Edits not yet saved meet a file changed (or deleted) by something else: nothing is
    /// written over, the banner shows, and each choice keeps the text it says.
    #[test]
    fn outside_changes_are_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("rn-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("N.md");
        std::fs::write(&file, "one\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        app.open_note("N.md", true);
        let edit = |app: &mut App, text: &str| {
            let o = app.open.as_mut().unwrap();
            o.buffer = text.to_string();
            o.edited();
        };
        let disk = || std::fs::read_to_string(dir.join("N.md")).ok();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
        let shows = |app: &mut App, needle: &str| {
            let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| app.frame(ui));
            out.textures_delta.clear();
            out.shapes.iter().any(|cs| matches!(&cs.shape, egui::Shape::Text(ts) if ts.galley.text().contains(needle)))
        };

        // Changed before the watcher said so: the save itself notices.
        edit(&mut app, "mine\n");
        std::fs::write(&file, "theirs\n").unwrap();
        app.save_current();
        assert_eq!(app.open.as_ref().unwrap().conflict, Some(Conflict::Changed));
        assert_eq!(disk().as_deref(), Some("theirs\n"));
        assert!(shows(&mut app, "changed outside Musubi"));
        // The frame's autosave doesn't write either.
        assert_eq!(disk().as_deref(), Some("theirs\n"));
        app.resolve_conflict(true);
        assert_eq!(disk().as_deref(), Some("mine\n"));
        assert!(!shows(&mut app, "changed outside Musubi"));

        // Reported by the watcher: the banner shows before any save.
        edit(&mut app, "mine 2\n");
        std::fs::write(&file, "theirs 2\n").unwrap();
        app.vault.reload_path(&file);
        app.sync_open_note();
        assert_eq!(app.open.as_ref().unwrap().conflict, Some(Conflict::Changed));
        app.resolve_conflict(false);
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.buffer.as_str(), o.dirty, o.conflict), ("theirs 2\n", false, None));

        // A change with no edits pending just loads.
        std::fs::write(&file, "theirs 3\n").unwrap();
        app.vault.reload_path(&file);
        app.sync_open_note();
        assert_eq!(app.open.as_ref().unwrap().buffer, "theirs 3\n");

        // Deleted while edited: not written back, and leaving keeps the edits in a copy.
        edit(&mut app, "mine 3\n");
        std::fs::remove_file(&file).unwrap();
        app.save_current();
        assert_eq!(app.open.as_ref().unwrap().conflict, Some(Conflict::Deleted));
        assert_eq!(disk(), None);
        assert!(shows(&mut app, "was deleted outside Musubi"));
        assert!(app.leave_note());
        assert_eq!(disk(), None);
        assert_eq!(std::fs::read_to_string(dir.join("N (unsaved edits).md")).unwrap(), "mine 3\n");

        // Undo back to the file's text needs no write; the same text saved elsewhere isn't a conflict.
        std::fs::write(&file, "base\n").unwrap();
        app.vault.reload_path(&file);
        app.open_note("N.md", true);
        edit(&mut app, "same\n");
        std::fs::write(&file, "same\n").unwrap();
        app.save_current();
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.dirty, o.conflict), (false, None));

        // "Keep theirs" when theirs is no longer text: nothing is loaded, the edits stay.
        edit(&mut app, "mine 4\n");
        std::fs::write(&file, b"\xff\xfe bytes").unwrap();
        app.save_current();
        assert_eq!(app.open.as_ref().unwrap().conflict, Some(Conflict::Changed));
        app.resolve_conflict(false);
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.buffer.as_str(), o.conflict), ("mine 4\n", Some(Conflict::Changed)));
        assert_eq!(std::fs::read(&file).unwrap(), b"\xff\xfe bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Deleting a note whose edits can't be saved (a conflict is open) refuses, rather than
    /// trash the file's text and drop the edits with the closed note.
    #[test]
    fn delete_keeps_edits_that_could_not_be_saved() {
        let dir = std::env::temp_dir().join(format!("rn-del-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("f")).unwrap();
        let file = dir.join("f/N.md");
        std::fs::write(&file, "one\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        app.open_note("f/N.md", true);
        let o = app.open.as_mut().unwrap();
        o.buffer = "mine\n".into();
        o.edited();
        std::fs::write(&file, "theirs\n").unwrap();
        for (rel, folder) in [("f/N.md", false), ("f", true)] {
            app.delete(rel, folder, true);
            let o = app.open.as_ref().expect("still open");
            assert_eq!((o.buffer.as_str(), o.dirty), ("mine\n", true));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "theirs\n");
            assert!(app.toasts.last().is_some_and(|t| t.error && t.text.contains("Not deleted")));
        }
        // Settled, it deletes.
        app.resolve_conflict(true);
        app.delete("f/N.md", false, false);
        assert!(app.open.is_none() && !file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With a conflict open, a move that takes the open note along is refused; one that only
    /// rewrites a link in it goes ahead, and both texts are kept.
    /// A name links can't hold (`#`, `|`, `[`, `]`) is refused, so no link is rewritten to it.
    #[test]
    fn names_links_cannot_hold_are_refused() {
        let dir = std::env::temp_dir().join(format!("rn-bad-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("f")).unwrap();
        std::fs::write(dir.join("A.md"), "see [[B]]\n").unwrap();
        std::fs::write(dir.join("B.md"), "b\n").unwrap();
        std::fs::write(dir.join("pic.png"), "x").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        for name in ["C# tips", "a|b", "x]]y", "[z"] {
            app.rename("B.md", false, name);
            app.rename("f", true, name);
            app.rename("pic.png", false, name);
        }
        assert!(dir.join("B.md").exists() && dir.join("f").is_dir() && dir.join("pic.png").exists());
        assert_eq!(std::fs::read_to_string(dir.join("A.md")).unwrap(), "see [[B]]\n");
        assert!(app.toasts.last().is_some_and(|t| t.error && t.text.contains("# | [ or ]")));
        assert_eq!(bad_name("C sharp"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn moves_around_a_conflict() {
        let dir = std::env::temp_dir().join(format!("rn-conflict-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("f")).unwrap();
        std::fs::write(dir.join("f/A.md"), "see [[B]]\n").unwrap();
        std::fs::write(dir.join("B.md"), "b\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        assert!(app.open_note("f/A.md", true));
        let o = app.open.as_mut().unwrap();
        o.buffer = "my edits [[B]]\n".into();
        o.edited();
        std::fs::write(dir.join("f/A.md"), "outside [[B]]\n").unwrap();
        assert!(!app.save_current());

        // Renaming B rewrites A's file, starting from what is on disk.
        app.rename("B.md", false, "C");
        assert!(dir.join("C.md").exists());
        assert_eq!(std::fs::read_to_string(dir.join("f/A.md")).unwrap(), "outside [[C]]\n");
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.buffer.as_str(), o.conflict), ("my edits [[B]]\n", Some(Conflict::Changed)));

        // Moving A, or the folder it is in, is refused.
        app.move_items(vec![("f/A.md".into(), false)], "");
        app.rename("f", true, "g");
        assert!(dir.join("f/A.md").exists() && !dir.join("A.md").exists() && !dir.join("g").exists());
        assert_eq!(app.open.as_ref().unwrap().rel, "f/A.md");
        assert!(app.toasts.last().is_some_and(|t| t.error && t.text.starts_with("Not renamed")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, unix))]
mod failed_save_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A save that fails (the note's folder became read-only) and then a switch to another
    /// note: the edits go to the rescue folder, or, when even that can't be written, the note
    /// stays open with them.
    #[test]
    fn switching_away_keeps_edits_that_could_not_be_saved() {
        let dir = std::env::temp_dir().join(format!("rn-failed-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ro")).unwrap();
        std::fs::write(dir.join("ro/N.md"), "one\n").unwrap();
        std::fs::write(dir.join("M.md"), "m\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        let mode = |p: &std::path::Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        let edit = |app: &mut App, text: &str| {
            let o = app.open.as_mut().unwrap();
            o.buffer = text.to_string();
            o.edited();
        };
        // Root ignores the mode bits: nothing would fail.
        mode(&dir.join("ro"), 0o555);
        let writable = std::fs::write(dir.join("ro/probe"), "").is_ok();
        mode(&dir.join("ro"), 0o755);
        if writable {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }

        // The rescue folder can't be written either: the note stays open, edits and all.
        let rescue = rescue_dir().unwrap();
        std::fs::create_dir_all(&rescue).unwrap();
        assert!(app.open_note("ro/N.md", true));
        edit(&mut app, "first edits\n");
        mode(&dir.join("ro"), 0o555);
        mode(&rescue, 0o555);
        assert!(!app.open_note("M.md", true));
        mode(&rescue, 0o755);
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.rel.as_str(), o.buffer.as_str(), o.dirty), ("ro/N.md", "first edits\n", true));
        assert!(app.toasts.last().is_some_and(|t| t.error && t.text.contains("Staying on")));

        // The rescue folder works: the switch happens and the edits are in a file there.
        edit(&mut app, "second edits\n");
        assert!(app.open_note("M.md", true));
        mode(&dir.join("ro"), 0o755);
        assert_eq!(app.open.as_ref().unwrap().rel, "M.md");
        let kept = std::fs::read_dir(&rescue).unwrap().flatten().any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t == "second edits\n"));
        assert!(kept, "the edits are in {}", rescue.display());
        assert_eq!(std::fs::read_to_string(dir.join("ro/N.md")).unwrap(), "one\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A failing autosave isn't tried again on every frame: it waits, longer after each failure,
    /// and its error shows once. A save that works again ends the waiting.
    #[test]
    fn failed_autosaves_back_off() {
        let dir = std::env::temp_dir().join(format!("rn-save-backoff-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ro")).unwrap();
        std::fs::write(dir.join("ro/N.md"), "one\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        let mode = |p: &std::path::Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        // Root ignores the mode bits: nothing would fail.
        mode(&dir.join("ro"), 0o555);
        let writable = std::fs::write(dir.join("ro/probe"), "").is_ok();
        if writable {
            mode(&dir.join("ro"), 0o755);
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        mode(&dir.join("ro"), 0o755);
        assert!(app.open_note("ro/N.md", true));
        let long_ago = Instant::now().checked_sub(Duration::from_secs(120)).unwrap();
        let o = app.open.as_mut().unwrap();
        o.buffer = "edits\n".into();
        o.edited();
        // The pause after typing is long over: autosave is due at once.
        (o.last_edit, o.dirty_since) = (long_ago, long_ago);
        mode(&dir.join("ro"), 0o555);
        for _ in 0..20 {
            ctx.run_ui(egui::RawInput::default(), |ui| app.frame(ui)).drop_without_applying_deltas();
        }
        let o = app.open.as_ref().unwrap();
        assert_eq!(o.save_failures, 1, "one attempt, not one per frame");
        assert!(o.retry_at.is_some_and(|t| t > Instant::now()));
        assert_eq!(app.toasts.iter().filter(|t| t.error).count(), 1);

        // The wait is over and the folder is writable again: the next frame saves.
        mode(&dir.join("ro"), 0o755);
        app.open.as_mut().unwrap().retry_at = Some(long_ago);
        ctx.run_ui(egui::RawInput::default(), |ui| app.frame(ui)).drop_without_applying_deltas();
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.dirty, o.save_failures, o.retry_at), (false, 0, None));
        assert_eq!(std::fs::read_to_string(dir.join("ro/N.md")).unwrap(), "edits\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod link_safety_tests {
    use super::*;

    /// Following a link with `..` in it never writes over a note, nor outside the vault; and
    /// deleting the open note keeps its edits.
    #[test]
    fn links_and_deletes_lose_nothing() {
        let root = std::env::temp_dir().join(format!("rn-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("v");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("Existing.md"), "keep me\n").unwrap();
        std::fs::write(root.join("Outside.md"), "outside\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        // The vault had a note, so no starter notes were added.
        assert!(!dir.join("Welcome.md").exists());

        app.open_or_create("sub/../Existing");
        assert_eq!(app.open.as_ref().unwrap().rel, "Existing.md");
        assert_eq!(std::fs::read_to_string(dir.join("Existing.md")).unwrap(), "keep me\n");
        app.open_or_create("../Outside");
        assert_eq!(std::fs::read_to_string(root.join("Outside.md")).unwrap(), "outside\n");
        assert_eq!(app.open.as_ref().unwrap().rel, "Existing.md");

        // A link to an attachment opens the file, and makes no note. (A script, so the test
        // opens nothing: it's refused instead.)
        std::fs::write(dir.join("sub/tool.sh"), "echo hi\n").unwrap();
        app.vault.add_file("sub/tool.sh");
        app.open_or_create("tool.sh");
        assert!(!dir.join("tool.sh.md").exists());
        assert!(app.toasts.last().is_some_and(|t| t.error && t.text.contains("program")));
        assert_eq!(app.open.as_ref().unwrap().rel, "Existing.md");
        // A missing image makes no note either.
        app.open_or_create("missing.png");
        assert!(!dir.join("missing.png.md").exists());

        // Unsaved edits go into the trashed copy.
        let o = app.open.as_mut().unwrap();
        o.buffer = "edited\n".into();
        o.edited();
        app.delete("Existing.md", false, false);
        assert!(app.open.is_none());
        assert!(!dir.join("Existing.md").exists());

        // Deleting keeps the place in history: back still goes back from where you were.
        for n in ["H1", "H2", "H3", "H4"] {
            std::fs::write(dir.join(format!("{n}.md")), "x\n").unwrap();
            app.vault.reload_path(&dir.join(format!("{n}.md")));
        }
        app.history.clear();
        for n in ["H1.md", "H2.md", "H3.md", "H4.md"] {
            app.open_note(n, true);
        }
        app.go_back();
        app.go_back();
        assert_eq!(app.open.as_ref().unwrap().rel, "H2.md");
        app.delete("H4.md", false, false);
        assert_eq!(app.history[app.hist_pos], "H2.md");
        app.delete("H2.md", false, false);
        assert_eq!(app.history[app.hist_pos], "H1.md");

        // Exporting writes the file the save dialog chose (which asked before replacing it),
        // adding the extension when it was left out.
        app.open_note("H1.md", true);
        let pdf = root.join("out.pdf");
        std::fs::write(&pdf, "keep").unwrap();
        app.write_pdf(root.join("out"));
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
