//! The file tree: building it, drawing it, picking rows, and moving them.

use super::*;

/// The "Move to folder" picker.
pub(super) struct Mover {
    pub(super) items: Vec<Item>,
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) results: Vec<String>,
}

pub(super) type Tree = HashMap<String, (Vec<String>, Vec<String>)>;

pub(super) enum TreeAction {
    /// A Ctrl- or Shift-click: add to the marked rows.
    Mark(Item, Modifiers),
    ClearMarks,
    Move(Vec<Item>, String),
    PickFolder(Vec<Item>),
    Open(String),
    OpenInTab(String),
    /// A file that isn't a note, in the system's app for it.
    OpenExternal(String),
    NewNote(String),
    NewFolder(String),
    Rename(String, bool),
    Delete(Vec<Item>),
    Bookmark(String),
}

impl App {
    pub(super) fn rebuild_tree(&mut self) {
        if self.tree_rev == self.vault.revision {
            return;
        }
        let mut tree: Tree = HashMap::new();
        tree.entry(String::new()).or_default();
        for f in &self.vault.folders {
            tree.entry(f.clone()).or_default();
            tree.entry(parent_of(f).to_string()).or_default().0.push(f.clone());
        }
        for rel in self.vault.notes.keys() {
            tree.entry(parent_of(rel).to_string()).or_default().1.push(rel.clone());
        }
        // Other files too, as Obsidian lists them: the kinds the app knows, or all of them.
        for rel in self.vault.files.iter().filter(|f| self.settings.show_all_files || crate::media::shows_in_tree(f)) {
            tree.entry(parent_of(rel).to_string()).or_default().1.push(rel.clone());
        }
        // A note by its name, a file by its name with the extension.
        fn label<'a>(notes: &std::collections::BTreeMap<String, crate::vault::Note>, rel: &'a str) -> &'a str {
            if notes.contains_key(rel) { stem_of(rel) } else { rel.rsplit('/').next().unwrap_or(rel) }
        }
        let notes = &self.vault.notes;
        for (folders, entries) in tree.values_mut() {
            folders.sort_by(|a, b| natural_cmp(a, b));
            entries.sort_by(|a, b| natural_cmp(label(notes, a), label(notes, b)));
        }
        self.tree = tree;
        self.tree_rev = self.vault.revision;
    }

    // ---------- commands & shortcuts ----------

    pub(super) fn files_ui(&mut self, ui: &mut Ui) {
        self.rebuild_tree();
        let t = self.theme.clone();
        let vault_name = self.vault.root.file_name().map(|n| n.to_string_lossy().to_uppercase()).unwrap_or_default();
        let mut actions: Vec<TreeAction> = Vec::new();
        let current_folder = self.current_folder();
        self.panel_header(ui, &vault_name, |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if icon_button(ui, Icon::FolderPlus, "New folder", false, &t).clicked() {
                actions.push(TreeAction::NewFolder(String::new()));
            }
            if icon_button(ui, Icon::Plus, "New note  (Ctrl+N)", false, &t).clicked() {
                actions.push(TreeAction::NewNote(current_folder.clone()));
            }
        });
        let mut order = Vec::new();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            self.folder_ui(ui, "", 0, &mut actions, &mut order);
            let rest = ui.allocate_response(ui.available_size().max(vec2(1.0, 40.0)), Sense::click());
            // The empty space below the tree is the vault root, as a drop target.
            if let Some(items) = rest.dnd_release_payload::<Vec<Item>>() {
                actions.push(TreeAction::Move((*items).clone(), String::new()));
            }
            if rest.dnd_hover_payload::<Vec<Item>>().is_some() {
                let r = ui.min_rect();
                ui.painter().rect_stroke(r, R_SM, egui::Stroke::new(1.5_f32, with_alpha(t.accent, 0.6)), egui::StrokeKind::Inside);
            }
            if rest.clicked() {
                actions.push(TreeAction::ClearMarks);
            }
            rest.context_menu(|ui| {
                widgets::menu_setup(ui);
                if widgets::menu_item(ui, Icon::Plus, "New note", "Ctrl+N", true, false, &t).clicked() {
                    actions.push(TreeAction::NewNote(String::new()));
                }
                if widgets::menu_item(ui, Icon::FolderPlus, "New folder", "", true, false, &t).clicked() {
                    actions.push(TreeAction::NewFolder(String::new()));
                }
            });
        });
        self.tree_order = order;
        self.reveal = None;
        drag_ghost(ui.ctx(), &t);
        for a in actions {
            match a {
                TreeAction::Mark(item, m) => self.mark(item, m),
                TreeAction::ClearMarks => {
                    self.marked.clear();
                    self.mark_anchor = None;
                }
                TreeAction::Move(items, dest) => self.move_items(items, &dest),
                TreeAction::PickFolder(items) => self.open_mover(items),
                TreeAction::Open(rel) => {
                    self.marked.clear();
                    self.mark_anchor = Some((rel.clone(), false));
                    self.open_note(&rel, true);
                }
                TreeAction::OpenInTab(rel) => {
                    self.new_tab(Some(&rel));
                }
                TreeAction::OpenExternal(rel) => self.open_vault_file(&rel),
                TreeAction::NewNote(folder) => self.new_note_in(&folder, "Untitled"),
                TreeAction::NewFolder(parent) => self.dialog = Some(Dialog::NewFolder { parent, input: String::new() }),
                TreeAction::Rename(rel, folder) => {
                    let name = rel.rsplit('/').next().unwrap_or(&rel);
                    let input = if folder {
                        name.to_string()
                    } else if self.vault.files.contains(&rel) {
                        // The extension is kept, as in Obsidian.
                        name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_string()
                    } else {
                        stem_of(&rel).to_string()
                    };
                    self.dialog = Some(Dialog::Rename { from: rel, folder, input });
                }
                TreeAction::Delete(items) => self.dialog = Some(Dialog::Delete { items }),
                TreeAction::Bookmark(rel) => self.toggle_bookmark(&rel),
            }
        }
    }

    /// Ctrl-click toggles a row; Shift-click marks the range from the last clicked row.
    pub(super) fn mark(&mut self, item: Item, m: Modifiers) {
        let open = self.open.as_ref().filter(|_| self.view == View::Note).map(|o| (o.rel.clone(), false));
        if m.shift {
            let anchor = self.mark_anchor.clone().or(open).unwrap_or_else(|| item.clone());
            let pos = |x: &Item| self.tree_order.iter().position(|r| r == x);
            if let (Some(a), Some(b)) = (pos(&anchor), pos(&item)) {
                let (a, b) = (a.min(b), a.max(b));
                self.marked = self.tree_order[a..=b].to_vec();
            } else {
                self.marked = vec![item];
            }
            return;
        }
        // The first Ctrl-click also picks the open note, as the starting point.
        if self.marked.is_empty()
            && let Some(o) = open
            && o != item
            && self.tree_order.contains(&o)
        {
            self.marked.push(o);
        }
        if let Some(i) = self.marked.iter().position(|x| *x == item) {
            self.marked.remove(i);
        } else {
            self.marked.push(item.clone());
        }
        self.mark_anchor = Some(item);
    }

    /// What a row's bulk actions apply to: every marked row if this one is marked, else just this one.
    pub(super) fn targets(&self, item: &Item) -> Vec<Item> {
        if self.marked.contains(item) && self.marked.len() > 1 { self.marked.clone() } else { vec![item.clone()] }
    }

    pub(super) fn open_mover(&mut self, items: Vec<Item>) {
        let mut m = Mover { items, query: String::new(), selected: 0, results: Vec::new() };
        m.results = self.folder_results(&m.query, &m.items);
        self.mover = Some(m);
    }

    /// Folders a set of items can move to: not into themselves, and not where they already are.
    pub(super) fn folder_results(&self, query: &str, items: &[Item]) -> Vec<String> {
        let ok = |f: &str| {
            !items.iter().any(|(rel, folder)| *folder && (f == rel || f.starts_with(&format!("{rel}/"))))
                && !items.iter().all(|(rel, _)| parent_of(rel) == f)
        };
        let mut all: Vec<String> = std::iter::once(String::new()).chain(self.vault.folders.iter().cloned()).filter(|f| ok(f)).collect();
        if query.trim().is_empty() {
            all.sort_by(|a, b| natural_cmp(a, b));
            return all;
        }
        let mut scored: Vec<(i32, String)> = all.into_iter().filter_map(|f| fuzzy::score(query, &f).map(|s| (s, f))).collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, f)| f).collect()
    }

    /// Moves notes and folders into `dest` ("" is the vault root), keeping their names.
    pub(super) fn move_items(&mut self, items: Vec<Item>, dest: &str) {
        let moves_open = items.iter().any(|(rel, folder)| self.open_is_in(rel, *folder));
        if !self.save_before_move("moved", moves_open) {
            return;
        }
        let mut moved = 0;
        let mut failed: Vec<String> = Vec::new();
        let mut relinked: Vec<String> = Vec::new();
        let mut unlinked: Vec<(String, String)> = Vec::new();
        for (rel, folder) in &items {
            // Something inside a folder that is moving goes along with it.
            if items.iter().any(|(o, f)| *f && o != rel && rel.starts_with(&format!("{o}/"))) {
                continue;
            }
            let name = rel.rsplit('/').next().unwrap_or(rel);
            let to = if dest.is_empty() { name.to_string() } else { format!("{dest}/{name}") };
            // Dropped back where it started, or onto itself (a drag given up on): nothing to do.
            if to == *rel || (*folder && dest == rel) {
                continue;
            }
            if *folder && dest.starts_with(&format!("{rel}/")) {
                failed.push(format!("“{name}” can't go inside itself"));
                continue;
            }
            let result = if *folder {
                self.vault.rename_folder(rel, &to)
            } else if self.vault.files.contains(rel) {
                self.vault.rename_file(rel, &to)
            } else {
                self.vault.rename_note(rel, &to)
            };
            match result {
                Ok(r) => {
                    moved += 1;
                    // Notes an earlier move rewrote may have moved with this one: they keep
                    // their place in the count under their new path.
                    let prefix = format!("{rel}/");
                    let after = |p: &str| {
                        if *folder { p.strip_prefix(&prefix).map(|rest| format!("{to}/{rest}")) } else { (p == rel).then(|| to.clone()) }
                    };
                    for p in relinked.iter_mut().chain(unlinked.iter_mut().map(|(p, _)| p)) {
                        if let Some(new) = after(p) {
                            *p = new;
                        }
                    }
                    relinked.extend(r.touched);
                    unlinked.extend(r.failed);
                    self.follow_move(rel, &to, *folder);
                }
                Err(e) => failed.push(format!("“{name}”: {e}")),
            }
        }
        relinked.sort();
        relinked.dedup();
        // Not `reload_rewritten(&relinked)`: the open note may be one that a move rewrote and a
        // later move took to a new path, which that list no longer names. Its text in the vault
        // is current either way.
        self.sync_open_note();
        self.marked.clear();
        if !dest.is_empty() {
            self.reveal = Some(format!("{dest}/"));
        }
        if !failed.is_empty() {
            self.toast_error(format!("Couldn't move {}", failed.join(", ")));
        } else if !unlinked.is_empty() {
            self.toast_error(format!("Moved, but {}", super::notes::links_not_updated(&unlinked)));
        } else if moved > 0 {
            let place = if dest.is_empty() { "the vault root".to_string() } else { format!("“{dest}”") };
            let mut msg = if moved == 1 { format!("Moved to {place}") } else { format!("Moved {moved} items to {place}") };
            if !relinked.is_empty() {
                let s = if relinked.len() == 1 { "" } else { "s" };
                msg.push_str(&format!(", and updated links in {} note{s}", relinked.len()));
            }
            self.toast(msg);
        }
    }

    pub(super) fn folder_ui(&self, ui: &mut Ui, folder: &str, depth: usize, actions: &mut Vec<TreeAction>, order: &mut Vec<Item>) {
        let Some((folders, notes)) = self.tree.get(folder) else { return };
        let t = &self.theme;
        let mods = ui.input(|i| i.modifiers);
        let multi = mods.command || mods.shift;
        // Bulk-action entries shared by note and folder menus. Returns true if it showed them.
        let bulk_menu = |ui: &mut Ui, item: &Item, actions: &mut Vec<TreeAction>| {
            let items = self.targets(item);
            if items.len() < 2 {
                return false;
            }
            let n = items.len();
            if widgets::menu_item(ui, Icon::Folder, &format!("Move {n} items to…"), "", true, false, t).clicked() {
                actions.push(TreeAction::PickFolder(items.clone()));
            }
            widgets::menu_separator(ui, t);
            if widgets::menu_item(ui, Icon::Trash, &format!("Delete {n} items…"), "", true, true, t).clicked() {
                actions.push(TreeAction::Delete(items));
            }
            true
        };
        // Dragging a marked row drags every marked row.
        let drag = |resp: &egui::Response, item: &Item| {
            if resp.drag_started() {
                resp.dnd_set_drag_payload(self.targets(item));
            }
        };
        for f in folders {
            let item: Item = (f.clone(), true);
            order.push(item.clone());
            let name = f.rsplit('/').next().unwrap_or(f);
            let id = Id::unique(("folder", f));
            let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, false);
            if self.reveal.as_ref().is_some_and(|r| r.starts_with(&format!("{f}/"))) {
                state.set_open(true);
            }
            let openness = state.openness(ui.ctx());
            let marked = self.marked.contains(&item);
            let resp = tree_row(ui, id.with("row"), depth, RowKind::Folder { openness }, name, false, marked, true, t);
            drag(&resp, &item);
            if let Some(items) = resp.dnd_release_payload::<Vec<Item>>() {
                actions.push(TreeAction::Move((*items).clone(), f.clone()));
            }
            if resp.dnd_hover_payload::<Vec<Item>>().is_some() {
                ui.painter().rect_stroke(resp.rect, R_SM, egui::Stroke::new(1.5_f32, t.accent), egui::StrokeKind::Inside);
                // Hovering a closed folder while dragging opens it, as file managers do.
                if !state.is_open() && ui.input(|i| i.pointer.time_since_last_movement() > 0.6) {
                    state.set_open(true);
                }
            }
            if resp.clicked() {
                if multi {
                    actions.push(TreeAction::Mark(item.clone(), mods));
                } else {
                    state.toggle(ui);
                    actions.push(TreeAction::ClearMarks);
                }
            }
            resp.context_menu(|ui| {
                widgets::menu_setup(ui);
                if bulk_menu(ui, &item, actions) {
                    return;
                }
                if widgets::menu_item(ui, Icon::Plus, "New note here", "", true, false, t).clicked() {
                    actions.push(TreeAction::NewNote(f.clone()));
                }
                if widgets::menu_item(ui, Icon::FolderPlus, "New folder here", "", true, false, t).clicked() {
                    actions.push(TreeAction::NewFolder(f.clone()));
                }
                widgets::menu_separator(ui, t);
                if widgets::menu_item(ui, Icon::Edit, "Rename…", "", true, false, t).clicked() {
                    actions.push(TreeAction::Rename(f.clone(), true));
                }
                if widgets::menu_item(ui, Icon::Folder, "Move to…", "", true, false, t).clicked() {
                    actions.push(TreeAction::PickFolder(vec![item.clone()]));
                }
                if widgets::menu_item(ui, Icon::Trash, "Delete…", "", true, true, t).clicked() {
                    actions.push(TreeAction::Delete(vec![item.clone()]));
                }
            });
            state.show_body_unindented(ui, |ui| self.folder_ui(ui, f, depth + 1, actions, order));
        }
        let current = self.front_rel();
        for rel in notes {
            let item: Item = (rel.clone(), false);
            order.push(item.clone());
            let selected = current.as_deref() == Some(rel.as_str()) && matches!(self.view, View::Note | View::File);
            let marked = self.marked.contains(&item);
            if !self.vault.notes.contains_key(rel) {
                self.file_row(ui, rel, depth, selected, marked, actions, &bulk_menu, &drag, multi, mods);
                continue;
            }
            let resp = tree_row(ui, Id::unique(("note", rel)), depth, RowKind::File, stem_of(rel), selected, marked, true, t);
            drag(&resp, &item);
            if selected && self.reveal.as_deref() == Some(rel.as_str()) {
                resp.scroll_to_me(Some(Align::Center));
            }
            if resp.clicked() {
                actions.push(if multi { TreeAction::Mark(item.clone(), mods) } else { TreeAction::Open(rel.clone()) });
            }
            if resp.middle_clicked() {
                actions.push(TreeAction::OpenInTab(rel.clone()));
            }
            resp.context_menu(|ui| {
                widgets::menu_setup(ui);
                if bulk_menu(ui, &item, actions) {
                    return;
                }
                if widgets::menu_item(ui, Icon::OpenNote, "Open", "", true, false, t).clicked() {
                    actions.push(TreeAction::Open(rel.clone()));
                }
                if widgets::menu_item(ui, Icon::Plus, "Open in new tab", "Middle-click", true, false, t).clicked() {
                    actions.push(TreeAction::OpenInTab(rel.clone()));
                }
                if widgets::menu_item(ui, Icon::Edit, "Rename…", "", true, false, t).clicked() {
                    actions.push(TreeAction::Rename(rel.clone(), false));
                }
                if widgets::menu_item(ui, Icon::Folder, "Move to…", "", true, false, t).clicked() {
                    actions.push(TreeAction::PickFolder(vec![item.clone()]));
                }
                let (icon, label) = if self.is_bookmarked(rel) { (Icon::StarFill, "Remove bookmark") } else { (Icon::Star, "Bookmark") };
                if widgets::menu_item(ui, icon, label, "", true, false, t).clicked() {
                    actions.push(TreeAction::Bookmark(rel.clone()));
                }
                widgets::menu_separator(ui, t);
                if widgets::menu_item(ui, Icon::Trash, "Delete…", "", true, true, t).clicked() {
                    actions.push(TreeAction::Delete(vec![item.clone()]));
                }
            });
        }
    }

    /// A file that isn't a note, in the tree: an image opens in a tab, anything else in its own
    /// app.
    #[allow(clippy::too_many_arguments)]
    fn file_row(
        &self,
        ui: &mut Ui,
        rel: &str,
        depth: usize,
        selected: bool,
        marked: bool,
        actions: &mut Vec<TreeAction>,
        bulk_menu: &dyn Fn(&mut Ui, &Item, &mut Vec<TreeAction>) -> bool,
        drag: &dyn Fn(&egui::Response, &Item),
        multi: bool,
        mods: Modifiers,
    ) {
        let t = &self.theme;
        let item: Item = (rel.to_string(), false);
        let name = rel.rsplit('/').next().unwrap_or(rel);
        let image = crate::media::is_image(name);
        let icon = if image {
            Icon::Image
        } else if name.to_lowercase().ends_with(".pdf") {
            Icon::Pdf
        } else {
            Icon::File
        };
        let resp = tree_row(ui, Id::unique(("file", rel)), depth, RowKind::Attachment(icon), name, selected, marked, true, t);
        drag(&resp, &item);
        if selected && self.reveal.as_deref() == Some(rel) {
            resp.scroll_to_me(Some(Align::Center));
        }
        if resp.clicked() {
            actions.push(if multi { TreeAction::Mark(item.clone(), mods) } else { TreeAction::Open(rel.to_string()) });
        }
        if resp.middle_clicked() {
            actions.push(TreeAction::OpenInTab(rel.to_string()));
        }
        resp.context_menu(|ui| {
            widgets::menu_setup(ui);
            if bulk_menu(ui, &item, actions) {
                return;
            }
            if image {
                if widgets::menu_item(ui, Icon::OpenNote, "Open", "", true, false, t).clicked() {
                    actions.push(TreeAction::Open(rel.to_string()));
                }
                if widgets::menu_item(ui, Icon::Plus, "Open in new tab", "Middle-click", true, false, t).clicked() {
                    actions.push(TreeAction::OpenInTab(rel.to_string()));
                }
            }
            if widgets::menu_item(ui, Icon::OpenNote, "Open in default app", "", true, false, t).clicked() {
                actions.push(TreeAction::OpenExternal(rel.to_string()));
            }
            if widgets::menu_item(ui, Icon::Edit, "Rename…", "", true, false, t).clicked() {
                actions.push(TreeAction::Rename(rel.to_string(), false));
            }
            if widgets::menu_item(ui, Icon::Folder, "Move to…", "", true, false, t).clicked() {
                actions.push(TreeAction::PickFolder(vec![item.clone()]));
            }
            widgets::menu_separator(ui, t);
            if widgets::menu_item(ui, Icon::Trash, "Delete…", "", true, true, t).clicked() {
                actions.push(TreeAction::Delete(vec![item.clone()]));
            }
        });
    }

    // ---------- find & replace ----------

    pub(super) fn mover_ui(&mut self, ctx: &egui::Context) {
        if self.mover.is_none() {
            ctx.animate_bool_with_time(Id::unique(("mover", "open")), false, 0.0);
            return;
        }
        let (up, down, enter, _, esc) = Self::picker_keys(ctx);
        let t = self.theme.clone();
        let mut mv = self.mover.take().unwrap();
        let n = mv.results.len();
        if down && n > 0 {
            mv.selected = (mv.selected + 1) % n;
        }
        if up && n > 0 {
            mv.selected = (mv.selected + n - 1) % n;
        }
        let mut pick: Option<String> = None;
        let max_h = ctx.content_rect().height() * 0.5;
        let what = match mv.items.as_slice() {
            [(rel, _)] => format!("“{}”", rel.rsplit('/').next().unwrap_or(rel).trim_end_matches(".md")),
            items => format!("{} items", items.len()),
        };
        let vault_name = self.vault.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let (_, outside) = self.picker_frame(ctx, "mover", |ui| {
            if Self::picker_input(ui, &t, Icon::Folder, &mut mv.query, &format!("Move {what} to…")).changed() {
                mv.results = self.folder_results(&mv.query, &mv.items);
                mv.selected = 0;
                ui.ctx().request_repaint();
            }
            if mv.results.is_empty() {
                ui.label(RichText::new("No folders match.").color(t.muted));
            }
            egui::ScrollArea::vertical().max_height(max_h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (i, f) in mv.results.iter().enumerate() {
                    let selected = i == mv.selected;
                    let (title, detail) = if f.is_empty() { (vault_name.as_str(), "vault root") } else { (f.as_str(), "") };
                    let resp = Self::picker_row(ui, &t, Id::unique(("mv", i)), Icon::Folder, title, detail, selected);
                    if selected && (up || down) {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        pick = Some(f.clone());
                    }
                }
            });
        });
        if enter && pick.is_none() {
            pick = mv.results.get(mv.selected).cloned();
        }
        if let Some(dest) = pick {
            self.move_items(mv.items, &dest);
        } else if !(esc || outside) {
            self.mover = Some(mv);
        }
    }
}

#[cfg(test)]
mod attachment_tests {
    use super::*;

    /// Attachments in the tree, Obsidian's way: listed, opened in a tab (images), renamed and
    /// moved with their links kept, and deleted.
    #[test]
    fn attachments_live_in_the_tree() {
        let dir = std::env::temp_dir().join(format!("rn-attach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("attachments")).unwrap();
        let mut png = Vec::new();
        image::RgbaImage::new(4, 3).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        std::fs::write(dir.join("attachments/pic.png"), &png).unwrap();
        std::fs::write(dir.join("attachments/data.zip"), "z").unwrap();
        std::fs::write(dir.join("N.md"), "![[pic.png]]\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        let frame = |app: &mut App| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0))), ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
        };

        // Known kinds are listed; others only with "show all file types".
        app.rebuild_tree();
        assert_eq!(app.tree["attachments"].1, vec!["attachments/pic.png"]);
        app.settings.show_all_files = true;
        app.tree_rev = u64::MAX;
        app.rebuild_tree();
        assert_eq!(app.tree["attachments"].1, vec!["attachments/data.zip", "attachments/pic.png"]);

        // An image opens in the front tab, and comes back with it.
        app.open_note("N.md", true);
        app.new_tab(Some("attachments/pic.png"));
        assert_eq!((app.view, app.viewing.as_deref()), (View::File, Some("attachments/pic.png")));
        assert!(app.open.is_none());
        // The front tab is named after the image, not "New tab".
        assert_eq!(app.tab_shows(1).0.as_deref(), Some("attachments/pic.png"));
        for _ in 0..3 {
            frame(&mut app);
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        app.activate_tab(0);
        assert_eq!(app.open.as_ref().unwrap().rel, "N.md");
        assert!(app.viewing.is_none());
        assert_eq!(app.tab_shows(1).0.as_deref(), Some("attachments/pic.png"));
        app.activate_tab(1);
        assert_eq!(app.viewing.as_deref(), Some("attachments/pic.png"));
        assert_eq!(app.tab_shows(1).0.as_deref(), Some("attachments/pic.png"));
        frame(&mut app);

        // Renaming keeps the extension and the link.
        app.rename("attachments/pic.png", false, "photo");
        assert_eq!(app.viewing.as_deref(), Some("attachments/photo.png"));
        assert_eq!(app.tabs[1].rel.as_deref(), Some("attachments/photo.png"));
        assert_eq!(std::fs::read_to_string(dir.join("N.md")).unwrap(), "![[photo.png]]\n");
        // So does moving.
        app.move_items(vec![("attachments/photo.png".into(), false)], "");
        assert_eq!(app.viewing.as_deref(), Some("photo.png"));
        assert!(dir.join("photo.png").exists());
        assert_eq!(std::fs::read_to_string(dir.join("N.md")).unwrap(), "![[photo.png]]\n");

        // Deleting it closes the view.
        app.delete("photo.png", false, false);
        assert!(app.viewing.is_none() && app.view == View::Home);
        assert!(!dir.join("photo.png").exists());
        frame(&mut app);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Moving several items at once: when one move rewrites the open note's links and a later
    /// one moves the note, the note on screen still shows the text its file has.
    #[test]
    fn open_note_follows_links_rewritten_before_it_moved() {
        let dir = std::env::temp_dir().join(format!("rn-move-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("F")).unwrap();
        std::fs::create_dir_all(dir.join("D")).unwrap();
        std::fs::write(dir.join("F/Note.md"), "x\n").unwrap();
        std::fs::write(dir.join("Note.md"), "another note with that name\n").unwrap();
        std::fs::write(dir.join("A.md"), "see [[F/Note]]\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        app.open_note("A.md", true);
        // The folder first: its move rewrites A, then A moves.
        app.move_items(vec![("F".into(), true), ("A.md".into(), false)], "D");
        let disk = std::fs::read_to_string(dir.join("D/A.md")).unwrap();
        assert_eq!(disk, "see [[D/F/Note]]\n");
        // A still counts as rewritten, under the path it moved to.
        let toast = &app.toasts.last().unwrap().text;
        assert!(toast.ends_with("and updated links in 1 note"), "{toast}");
        let o = app.open.as_ref().unwrap();
        assert_eq!((o.rel.as_str(), o.buffer.as_str(), o.base.as_str()), ("D/A.md", disk.as_str(), disk.as_str()));
        // So an edit saves without a conflict.
        let o = app.open.as_mut().unwrap();
        o.buffer.push_str("more\n");
        o.edited();
        assert!(app.save_current());
        assert_eq!(std::fs::read_to_string(dir.join("D/A.md")).unwrap(), "see [[D/F/Note]]\nmore\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `.md` is taken off a note's new name, not a folder's.
    #[test]
    fn a_folder_can_be_named_like_a_note() {
        let dir = std::env::temp_dir().join(format!("rn-folder-md-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("F")).unwrap();
        std::fs::write(dir.join("F/N.md"), "n\n").unwrap();
        std::fs::write(dir.join("M.md"), "m\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        app.rename("F", true, "x.md");
        assert!(dir.join("x.md/N.md").exists());
        assert!(app.vault.notes.contains_key("x.md/N.md"));
        app.rename("M.md", false, "Renamed.md");
        assert!(dir.join("Renamed.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A title typed above the note is kept when the window closes, though the title field
    /// never loses focus then.
    #[test]
    fn closing_the_window_commits_the_title() {
        let dir = std::env::temp_dir().join(format!("rn-close-title-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Untitled.md"), "text\n").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        app.open_note("Untitled.md", true);
        app.open.as_mut().unwrap().title = "Groceries".into();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 900.0));
        let mut input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        ctx.run_ui(input, |ui| app.frame(ui)).drop_without_applying_deltas();
        assert!(dir.join("Groceries.md").exists() && !dir.join("Untitled.md").exists());
        assert_eq!(app.settings.last_note.as_deref(), Some("Groceries.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Renaming takes off one `.md`, the note's own extension, and keeps the rest of the name.
    #[test]
    fn renaming_keeps_md_in_the_name() {
        let dir = std::env::temp_dir().join(format!("rn-rename-md-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A.md"), "a").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        app.rename("A.md", false, "notes.md.md");
        assert!(app.vault.notes.contains_key("notes.md.md") && dir.join("notes.md.md").exists());
        app.rename("notes.md.md", false, "readme.md");
        assert!(app.vault.notes.contains_key("readme.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The vault follows links to folders, so their attachments open like any other; a link
    /// that leads out of the vault from a path the vault doesn't list still doesn't.
    #[cfg(unix)]
    #[test]
    fn attachments_in_linked_folders_open() {
        let base = std::env::temp_dir().join(format!("rn-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir, outside) = (base.join("vault"), base.join("elsewhere"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("paper.pdf"), "%PDF").unwrap();
        std::fs::write(outside.join("run.sh"), "#!/bin/sh\n").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("Linked")).unwrap();
        let ctx = egui::Context::default();
        let app = App::with_settings(&ctx, Settings { vault: Some(dir.clone()), ..Default::default() }, None);
        assert!(app.vault.files.contains("Linked/paper.pdf"));
        assert!(app.openable("Linked/paper.pdf").is_ok());
        assert!(app.openable("Linked/run.sh").unwrap_err().contains("program"));
        // `..` out of the vault is refused before this; a path the vault doesn't list must
        // resolve inside it.
        assert!(app.openable("../elsewhere/paper.pdf").unwrap_err().contains("outside"));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Giving up on a drag by dropping a folder back on itself, or a note back in its own
    /// folder, does nothing and says nothing. Moving a folder into its own subfolder still fails.
    #[test]
    fn dropping_back_in_place_is_quiet() {
        let dir = std::env::temp_dir().join(format!("rn-drop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Projects/Old")).unwrap();
        std::fs::write(dir.join("Projects/Plan.md"), "plan\n").unwrap();
        let ctx = egui::Context::default();
        let settings = Settings { vault: Some(dir.clone()), ..Default::default() };
        let mut app = App::with_settings(&ctx, settings, None);
        app.toasts.clear();

        app.move_items(vec![("Projects".into(), true)], "Projects");
        app.move_items(vec![("Projects/Plan.md".into(), false)], "Projects");
        assert!(app.toasts.is_empty(), "{:?}", app.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
        assert!(dir.join("Projects/Plan.md").exists());

        app.move_items(vec![("Projects".into(), true)], "Projects/Old");
        assert!(app.toasts.iter().any(|t| t.error && t.text.contains("inside itself")));
        assert!(dir.join("Projects/Plan.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
