//! Vault: an in-memory index of every markdown note in a folder.
//! Keeps contents, outgoing links, tags and a reverse (backlink) map.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub struct Note {
    /// Path relative to the vault root, always with forward slashes, e.g. "folder/Note.md".
    pub rel: String,
    /// File stem, e.g. "Note".
    pub name: String,
    pub content: String,
    /// Raw wikilink targets (without alias / heading).
    pub links: Vec<String>,
    pub tags: Vec<String>,
    pub mtime: SystemTime,
}

impl Note {
    fn new(rel: String, content: String, mtime: SystemTime) -> Self {
        let name = stem_of(&rel).to_string();
        let (links, tags) = extract_links_and_tags(&content);
        Note { rel, name, content, links, tags, mtime }
    }
}

pub struct SearchHit {
    pub rel: String,
    pub line_no: usize,
    pub line: String,
}

#[derive(Default)]
pub struct Vault {
    pub root: PathBuf,
    pub notes: BTreeMap<String, Note>,
    /// Every folder (relative, forward slashes), including empty ones.
    pub folders: BTreeSet<String>,
    by_name: FastMap<String, Vec<String>>,
    by_path: FastMap<String, String>,
    backlinks: FastMap<String, Vec<String>>,
    /// For each link key (see `link_key`), the notes with a link that uses it: the notes whose
    /// links may resolve differently when a note with that name comes or goes.
    linked_by: FastMap<String, Vec<String>>,
    pub tags: BTreeMap<String, usize>,
    /// Every file that isn't a note (images, PDFs...), relative with forward slashes.
    pub files: BTreeSet<String>,
    files_by_name: HashMap<String, Vec<String>>,
    /// Every file by its lowercased path, for path links written in another case.
    files_by_path: HashMap<String, String>,
    /// Bumped on every change so views can invalidate caches.
    pub revision: u64,
    /// Notes found when the vault was opened that couldn't be read (no permission, say). They
    /// are listed as plain files, so they stay visible and nothing writes over them.
    pub unreadable: Vec<String>,
    /// While a batch of changes is applied, index rebuilds wait for the end of it.
    batching: bool,
    rebuild_pending: bool,
    /// The file index waits for the end of a batch too (many attachments copied in at once).
    file_index_pending: bool,
}

/// FNV-1a: much faster than the default hasher for the short path keys used here, which come
/// from the user's own files, so there's nothing to defend against.
#[derive(Default, Clone, Copy)]
pub struct Fnv(u64);

impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for b in bytes {
            h = (h ^ *b as u64).wrapping_mul(0x100_0000_01b3);
        }
        self.0 = h;
    }
}

type FastMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Fnv>>;

/// Frees a big structure on another thread, so the UI doesn't wait for it.
fn drop_later<T: Send + 'static>(t: T) {
    std::thread::spawn(move || drop(t));
}

/// Inserts into a sorted list, once.
fn sorted_insert(v: &mut Vec<String>, item: &str) {
    if let Err(i) = v.binary_search_by(|x| x.as_str().cmp(item)) {
        v.insert(i, item.to_string());
    }
}

/// The key a link target is looked up by, as `Vault::resolve` reads it: lowercase, without
/// heading, alias or `.md`; a path keeps its folders.
fn link_key(target: &str) -> Option<String> {
    let t = target.split(['#', '|']).next().unwrap_or("").trim();
    let t = t.strip_suffix(".md").unwrap_or(t);
    let t = if t.contains('/') { t.trim_start_matches('/') } else { t };
    (!t.is_empty()).then(|| t.to_lowercase())
}

/// A note's link keys, each once.
fn link_keys(n: &Note) -> Vec<String> {
    let mut keys: Vec<String> = n.links.iter().filter_map(|l| link_key(l)).collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}

pub fn stem_of(rel: &str) -> &str {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    file.strip_suffix(".md").unwrap_or(file)
}

pub fn parent_of(rel: &str) -> &str {
    match rel.rfind('/') {
        Some(i) => &rel[..i],
        None => "",
    }
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

impl Vault {
    pub fn open(root: PathBuf) -> std::io::Result<Self> {
        fs::create_dir_all(&root)?;
        let root = canonical(&root)?;
        let mut files = Vec::new();
        let mut others = BTreeSet::new();
        let mut folders = BTreeSet::new();
        // Links are followed, as the file watcher follows them: a linked folder's notes are part
        // of the vault. (A link back up the tree is a loop, which walkdir reports and skips.)
        let walker = walkdir::WalkDir::new(&root)
            .follow_links(true)
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !is_hidden(&e.file_name().to_string_lossy()));
        for entry in walker.flatten() {
            if entry.depth() == 0 {
                continue;
            }
            let Ok(rel) = entry.path().strip_prefix(&root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if entry.file_type().is_dir() {
                folders.insert(rel);
            } else if rel.ends_with(".md") {
                files.push((entry.path().to_path_buf(), rel));
            } else {
                others.insert(rel);
            }
        }

        // Read files in parallel: big vaults load in a fraction of the time.
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
        let chunk = files.len().div_ceil(threads).max(1);
        // A `.md` file that isn't UTF-8 can't be edited as text without losing bytes, and one
        // that can't be read can't be edited at all: either is listed as a plain file instead,
        // so it stays visible and nothing writes over it. (The flag says it couldn't be read.)
        let read: Vec<Result<Note, (String, bool)>> = std::thread::scope(|s| {
            let handles: Vec<_> = files
                .chunks(chunk)
                .map(|part| {
                    s.spawn(move || {
                        part.iter()
                            .filter_map(|(abs, rel)| match fs::read_to_string(abs) {
                                Ok(content) => {
                                    let mtime = fs::metadata(abs).and_then(|m| m.modified()).unwrap_or(SystemTime::now());
                                    Some(Ok(Note::new(rel.clone(), content, mtime)))
                                }
                                // Gone since the folder was listed.
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                                Err(e) => Some(Err((rel.clone(), e.kind() != std::io::ErrorKind::InvalidData))),
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        let mut notes = Vec::with_capacity(read.len());
        let mut unreadable = Vec::new();
        for r in read {
            match r {
                Ok(n) => notes.push(n),
                Err((rel, failed)) => {
                    if failed {
                        unreadable.push(rel.clone());
                    }
                    others.insert(rel);
                }
            }
        }
        unreadable.sort();

        let mut v = Vault { root, folders, files: others, unreadable, ..Default::default() };
        for n in notes {
            v.notes.insert(n.rel.clone(), n);
        }
        v.rebuild_indexes();
        Ok(v)
    }

    pub fn abs(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    pub fn rel_of(&self, abs: &Path) -> Option<String> {
        let rel = match abs.strip_prefix(&self.root) {
            Ok(rel) => rel.to_path_buf(),
            // Another way of writing a path in the vault (through a link, or on Windows with a
            // short `RUNNER~1` name): compare real paths. A path that is gone (a deletion the
            // watcher reports) goes by its nearest folder that still exists. The last part is
            // kept as written: when it is itself a link (to a folder outside, say), it still
            // names an entry in the vault, not the place it points to.
            Err(_) => {
                let (mut existing, mut rest) = (abs.parent()?, vec![abs.file_name()?]);
                let real = loop {
                    if let Ok(real) = canonical(existing) {
                        break real;
                    }
                    rest.push(existing.file_name()?);
                    existing = existing.parent()?;
                };
                let real = rest.iter().rev().fold(real, |p, name| p.join(name));
                real.strip_prefix(&self.root).ok()?.to_path_buf()
            }
        };
        Some(rel.to_string_lossy().replace('\\', "/"))
    }

    fn rebuild_indexes(&mut self) {
        if self.batching {
            self.rebuild_pending = true;
            return;
        }
        self.rebuild_file_index();
        let cap = self.notes.len();
        drop_later(std::mem::replace(&mut self.by_name, FastMap::with_capacity_and_hasher(cap, Default::default())));
        drop_later(std::mem::replace(&mut self.by_path, FastMap::with_capacity_and_hasher(cap, Default::default())));
        for n in self.notes.values() {
            // The first in sorted order wins, when two paths differ only in case.
            self.by_path.entry(n.rel.to_lowercase()).or_insert_with(|| n.rel.clone());
            self.by_name.entry(n.name.to_lowercase()).or_default().push(n.rel.clone());
        }
        // Resolving every link is the slow part in a big vault, so it runs on all cores.
        let notes: Vec<&Note> = self.notes.values().collect();
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
        let chunk = notes.len().div_ceil(threads).max(1);
        let this = &*self;
        let resolved: Vec<Vec<String>> = std::thread::scope(|sc| {
            let handles: Vec<_> =
                notes.chunks(chunk).map(|part| sc.spawn(move || part.iter().map(|n| this.targets_of(n)).collect::<Vec<_>>())).collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        let mut backlinks: FastMap<String, Vec<String>> = FastMap::with_capacity_and_hasher(notes.len(), Default::default());
        let mut linked_by: FastMap<String, Vec<String>> = FastMap::with_capacity_and_hasher(notes.len(), Default::default());
        let mut tags = BTreeMap::new();
        for (n, targets) in notes.iter().zip(resolved) {
            for t in targets {
                backlinks.entry(t).or_default().push(n.rel.clone());
            }
            for t in &n.tags {
                *tags.entry(t.clone()).or_default() += 1;
            }
            for k in link_keys(n) {
                let v: &mut Vec<String> = linked_by.entry(k).or_default();
                // Notes come in path order, so a repeat of this note's key is the last entry.
                if v.last() != Some(&n.rel) {
                    v.push(n.rel.clone());
                }
            }
        }
        drop_later(std::mem::replace(&mut self.backlinks, backlinks));
        drop_later(std::mem::replace(&mut self.linked_by, linked_by));
        self.tags = tags;
        self.revision += 1;
    }

    fn rebuild_file_index(&mut self) {
        if self.batching {
            self.file_index_pending = true;
            return;
        }
        self.file_index_pending = false;
        self.files_by_name.clear();
        self.files_by_path.clear();
        for f in &self.files {
            let name = f.rsplit('/').next().unwrap_or(f).to_lowercase();
            self.files_by_name.entry(name).or_default().push(f.clone());
            // The first in sorted order wins, when two paths differ only in case.
            self.files_by_path.entry(f.to_lowercase()).or_insert_with(|| f.clone());
        }
    }

    /// At the end of a batch: the index rebuilds that waited for it.
    fn finish_batch(&mut self) {
        if std::mem::take(&mut self.rebuild_pending) {
            self.rebuild_indexes();
        } else if self.file_index_pending {
            self.rebuild_file_index();
        }
    }

    /// Notes other than `rel` whose links might point at a note at `rel`.
    fn linking_to(&self, rel: &str) -> Vec<String> {
        let name = stem_of(rel).to_lowercase();
        let path = rel.strip_suffix(".md").unwrap_or(rel).to_lowercase();
        let mut out: Vec<String> = [name, path].iter().filter_map(|k| self.linked_by.get(k)).flatten().filter(|r| *r != rel).cloned().collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Indexes a note just put in `notes`. Only the notes with a link that could resolve to it
    /// are looked at again, instead of every link in the vault (80 ms with 5000 notes).
    fn index_added(&mut self, rel: &str) {
        if self.batching {
            self.rebuild_pending = true;
            return;
        }
        let affected = self.linking_to(rel);
        let before: Vec<Vec<String>> = affected.iter().map(|a| self.targets_of(&self.notes[a])).collect();
        let name = self.notes[rel].name.to_lowercase();
        // As `rebuild_indexes` does: of paths that differ only in case, the first in order.
        let at = self.by_path.entry(rel.to_lowercase()).or_insert_with(|| rel.to_string());
        if rel < at.as_str() {
            *at = rel.to_string();
        }
        sorted_insert(self.by_name.entry(name).or_default(), rel);
        self.relink(&affected, before);
        self.add_contributions(rel);
        self.revision += 1;
    }

    /// Unindexes a note that is about to leave `notes`.
    fn index_removing(&mut self, rel: &str) {
        if self.batching {
            self.rebuild_pending = true;
            return;
        }
        let affected = self.linking_to(rel);
        let before: Vec<Vec<String>> = affected.iter().map(|a| self.targets_of(&self.notes[a])).collect();
        self.remove_contributions(rel);
        let name = self.notes[rel].name.to_lowercase();
        let path = rel.to_lowercase();
        if let Some(v) = self.by_name.get_mut(&name) {
            v.retain(|r| r != rel);
            // A note whose path differs only in case takes the path over (they share a name).
            match v.iter().find(|r| r.to_lowercase() == path) {
                Some(other) => self.by_path.insert(path, other.clone()),
                None => self.by_path.remove(&path),
            };
            if v.is_empty() {
                self.by_name.remove(&name);
            }
        } else {
            self.by_path.remove(&path);
        }
        self.relink(&affected, before);
        if self.backlinks.get(rel).is_some_and(|v| v.is_empty()) {
            self.backlinks.remove(rel);
        }
        self.revision += 1;
    }

    /// Moves backlinks for notes whose links now resolve differently than `before`.
    fn relink(&mut self, notes: &[String], before: Vec<Vec<String>>) {
        for (a, old) in notes.iter().zip(before) {
            let new = self.targets_of(&self.notes[a]);
            for t in old.iter().filter(|t| !new.contains(t)) {
                self.unlink(t, a);
            }
            for t in new.into_iter().filter(|t| !old.contains(t)) {
                sorted_insert(self.backlinks.entry(t).or_default(), a);
            }
        }
    }

    fn unlink(&mut self, target: &str, from: &str) {
        if let Some(v) = self.backlinks.get_mut(target) {
            v.retain(|r| r != from);
            if v.is_empty() {
                self.backlinks.remove(target);
            }
        }
    }

    /// Adds a note's own links, tags and link keys to the indexes.
    fn add_contributions(&mut self, rel: &str) {
        let note = &self.notes[rel];
        let (targets, tags, keys) = (self.targets_of(note), note.tags.clone(), link_keys(note));
        for t in targets {
            sorted_insert(self.backlinks.entry(t).or_default(), rel);
        }
        for t in tags {
            *self.tags.entry(t).or_default() += 1;
        }
        for k in keys {
            sorted_insert(self.linked_by.entry(k).or_default(), rel);
        }
    }

    /// Takes a note's own links, tags and link keys out of the indexes.
    fn remove_contributions(&mut self, rel: &str) {
        let note = &self.notes[rel];
        let (targets, tags, keys) = (self.targets_of(note), note.tags.clone(), link_keys(note));
        self.drop_contributions(rel, targets, &tags, keys);
    }

    fn drop_contributions(&mut self, rel: &str, targets: Vec<String>, tags: &[String], keys: Vec<String>) {
        for t in targets {
            self.unlink(&t, rel);
        }
        for t in tags {
            if let Some(c) = self.tags.get_mut(t) {
                *c -= 1;
                if *c == 0 {
                    self.tags.remove(t);
                }
            }
        }
        for k in keys {
            if let Some(v) = self.linked_by.get_mut(&k) {
                v.retain(|r| r != rel);
                if v.is_empty() {
                    self.linked_by.remove(&k);
                }
            }
        }
    }

    /// The notes a note links to, resolved, each once, without itself.
    fn targets_of(&self, n: &Note) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for l in &n.links {
            if let Some(t) = self.resolve(l)
                && t != n.rel
                && !out.contains(&t)
            {
                out.push(t);
            }
        }
        out
    }

    /// Updates backlinks and tag counts for one note whose links or tags changed, when the set
    /// of note names didn't change (so no other link resolves differently).
    fn reindex_note(&mut self, old: &Note, new_rel: &str) {
        let (targets, keys) = (self.targets_of(old), link_keys(old));
        self.drop_contributions(new_rel, targets, &old.tags, keys);
        self.add_contributions(new_rel);
        self.revision += 1;
    }

    /// Resolve a wikilink target like "Note", "folder/Note", "Note#Heading" to a note path.
    pub fn resolve(&self, target: &str) -> Option<String> {
        let target = target.split(['#', '|']).next().unwrap_or("").trim();
        if target.is_empty() {
            return None;
        }
        let target = target.strip_suffix(".md").unwrap_or(target);
        if target.contains('/') {
            // The path as written first: two notes whose paths differ only in case (`F/a.md` and
            // `f/A.md`, on a case-sensitive drive) can each be linked, as attachments can. Else
            // any case, the first in sorted order.
            // Only the indexes are read, not `notes`: while a note is added or removed they say
            // whether it counts yet (see `index_added`).
            let want = format!("{}.md", target.trim_start_matches('/'));
            let first = self.by_path.get(&want.to_lowercase())?;
            if *first != want && self.by_name.get(&stem_of(&want).to_lowercase()).is_some_and(|c| c.contains(&want)) {
                return Some(want);
            }
            return Some(first.clone());
        }
        let candidates = self.by_name.get(&target.to_lowercase())?;
        // Prefer the shortest path (closest to the vault root).
        candidates.iter().min_by_key(|r| (r.matches('/').count(), r.len())).cloned()
    }

    /// Finds an attachment: a path relative to the note, a path from the
    /// vault root, or a bare file name anywhere (the one in the note's folder, else the shallowest).
    pub fn resolve_file(&self, target: &str, from_note: &str) -> Option<String> {
        self.resolve_file_path(target.split('#').next().unwrap_or(""), from_note)
    }

    /// The attachment a markdown link target (`[text](dest)`, as written: percent-encoded,
    /// perhaps with a `#fragment`) in `from_note` opens. See `md_link_path`.
    pub fn resolve_md_file(&self, dest: &str, from_note: &str) -> Option<String> {
        self.resolve_file_path(&md_link_path(dest), from_note)
    }

    /// Like `resolve_file`, for a path with nothing after it: a `#` in it is part of a name.
    fn resolve_file_path(&self, target: &str, from_note: &str) -> Option<String> {
        let target = target.trim();
        if target.is_empty() {
            return None;
        }
        let folder = parent_of(from_note);
        let exists = |rel: &str| self.files.contains(rel).then(|| rel.to_string());
        if target.contains('/') {
            let joined = if folder.is_empty() { target.to_string() } else { format!("{folder}/{target}") };
            return normalize(&joined)
                .and_then(|r| exists(&r))
                .or_else(|| normalize(target.trim_start_matches('/')).and_then(|r| exists(&r)))
                .or_else(|| self.files_by_path.get(&target.trim_start_matches('/').to_lowercase()).cloned());
        }
        let candidates = self.files_by_name.get(&target.to_lowercase())?;
        candidates.iter().find(|r| parent_of(r) == folder).or_else(|| candidates.iter().min_by_key(|r| (r.matches('/').count(), r.len()))).cloned()
    }

    /// The note a markdown link (`[text](dest)`, as written: percent-encoded) in `from_note`
    /// opens: the path read from the note's folder (or from the vault root, with a leading `/`),
    /// else the target read as a wikilink would be. A `#heading` after it is left out.
    pub fn resolve_md_note(&self, dest: &str, from_note: &str) -> Option<String> {
        let path = md_link_path(dest);
        let path = path.trim();
        if path.is_empty() {
            return None;
        }
        let base = parent_of(from_note);
        let joined = if base.is_empty() || path.starts_with('/') { path.to_string() } else { format!("{base}/{path}") };
        if let Some(rel) = normalize(&joined)
            && self.notes.contains_key(&rel)
        {
            return Some(rel);
        }
        // A wikilink would read a `#` or `|` (escaped in the link) as the end of the name.
        if path.contains(['#', '|']) {
            return None;
        }
        self.resolve(path)
    }

    /// Whether `rel` is a note or another file of the vault.
    pub fn has(&self, rel: &str) -> bool {
        self.notes.contains_key(rel) || self.files.contains(rel)
    }

    pub fn backlinks(&self, rel: &str) -> &[String] {
        self.backlinks.get(rel).map(|v| v.as_slice()).unwrap_or(&[])
    }

    /// Outgoing links as (display target, resolved path if it exists).
    pub fn outgoing(&self, rel: &str) -> Vec<(String, Option<String>)> {
        let Some(n) = self.notes.get(rel) else { return vec![] };
        let mut seen = BTreeSet::new();
        n.links.iter().filter(|l| seen.insert(l.to_lowercase())).map(|l| (l.clone(), self.resolve(l))).collect()
    }

    /// Store new content for a note (in memory + on disk).
    pub fn write(&mut self, rel: &str, content: &str) -> std::io::Result<()> {
        let mtime = write_atomic(&self.abs(rel), content.as_bytes())?;
        self.upsert(Note::new(rel.to_string(), content.to_string(), mtime));
        Ok(())
    }

    fn upsert(&mut self, note: Note) {
        let parent = parent_of(&note.rel).to_string();
        self.add_folder_chain(&parent);
        let rel = note.rel.clone();
        match self.notes.insert(rel.clone(), note) {
            // A new note can make links elsewhere resolve to it.
            None => self.index_added(&rel),
            Some(old) if old.links != self.notes[&rel].links || old.tags != self.notes[&rel].tags => {
                if self.batching {
                    self.rebuild_pending = true;
                } else {
                    self.reindex_note(&old, &rel);
                }
            }
            Some(_) => self.revision += 1,
        }
    }

    fn add_folder_chain(&mut self, folder: &str) {
        let mut cur = folder;
        while !cur.is_empty() {
            self.folders.insert(cur.to_string());
            cur = parent_of(cur);
        }
    }

    /// Re-reads many changed files, rebuilding the link index once at the end instead of once
    /// per file. Returns true if anything changed.
    pub fn reload_paths(&mut self, paths: &[PathBuf]) -> bool {
        self.batching = true;
        let mut changed = false;
        for p in paths {
            changed |= self.reload_path(p);
        }
        self.batching = false;
        self.finish_batch();
        changed
    }

    /// Re-read a file changed outside the app. Returns true if anything changed.
    pub fn reload_path(&mut self, abs: &Path) -> bool {
        let Some(rel) = self.rel_of(abs) else { return false };
        if rel.split('/').any(is_hidden) {
            return false;
        }
        // On a case-insensitive drive `note.md` still opens after a rename to `Note.md`: only
        // the name as it is on disk counts, or the old name would come back as a second note.
        #[cfg(any(target_os = "macos", windows))]
        if !name_on_disk(abs) {
            return self.forget(&rel);
        }
        if abs.is_dir() {
            let before = self.folders.len();
            self.add_folder_chain(&rel);
            let mut changed = self.folders.len() != before;
            // A folder renamed or moved in is reported alone, without its contents, so they're
            // read here. (Also catches files copied in before the watcher saw the new folder.)
            let walker =
                walkdir::WalkDir::new(abs).follow_links(true).min_depth(1).into_iter().filter_entry(|e| !is_hidden(&e.file_name().to_string_lossy()));
            let inner: Vec<(PathBuf, bool)> = walker.flatten().map(|e| (e.path().to_path_buf(), e.file_type().is_dir())).collect();
            if !inner.is_empty() {
                let batching = std::mem::replace(&mut self.batching, true);
                for (p, dir) in &inner {
                    if !dir {
                        changed |= self.reload_path(p);
                    } else if let Some(r) = self.rel_of(p) {
                        changed |= self.folders.insert(r);
                    }
                }
                self.batching = batching;
                if !batching {
                    self.finish_batch();
                }
            }
            return changed;
        }
        if !rel.ends_with(".md") {
            if abs.is_file() {
                // Its folders too, as for a note (`upsert`), whether or not they were reported.
                self.add_folder_chain(parent_of(&rel));
                let new = self.files.insert(rel);
                if new {
                    self.rebuild_file_index();
                    self.revision += 1;
                }
                // A changed image must be read again even if the set of files is the same.
                return true;
            }
            // A file or folder was deleted (a folder's notes go with it).
            return !abs.exists() && self.forget(&rel);
        }
        match fs::read_to_string(abs) {
            Ok(content) => {
                if self.notes.get(&rel).is_some_and(|n| n.content == content) {
                    return false;
                }
                if self.files.remove(&rel) {
                    self.rebuild_file_index();
                }
                let mtime = fs::metadata(abs).and_then(|m| m.modified()).unwrap_or(SystemTime::now());
                self.upsert(Note::new(rel, content, mtime));
                true
            }
            // A deleted folder whose name ends in `.md`: it and everything in it are gone.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.notes.contains_key(&rel) && self.folders.contains(&rel) => self.forget(&rel),
            Err(e) => {
                let mut changed = false;
                if self.notes.contains_key(&rel) {
                    self.index_removing(&rel);
                    self.notes.remove(&rel);
                    changed = true;
                }
                // Not UTF-8, or not readable: listed as a plain file (see `open`).
                let as_file = e.kind() != std::io::ErrorKind::NotFound;
                if as_file != self.files.contains(&rel) {
                    if as_file {
                        self.files.insert(rel);
                    } else {
                        self.files.remove(&rel);
                    }
                    self.rebuild_file_index();
                    self.revision += 1;
                    changed = true;
                }
                changed
            }
        }
    }

    /// Reads the whole vault again, for when change events were lost. Returns true if anything
    /// changed. The app reads it on another thread and calls `catch_up` with the result.
    #[cfg(test)]
    pub fn rescan(&mut self) -> std::io::Result<bool> {
        let fresh = Vault::open(self.root.clone())?;
        Ok(self.catch_up(fresh))
    }

    /// Brings the vault up to date with `fresh`, a full read of the same folder made a moment
    /// ago (on another thread). `fresh` isn't used as it is: the app may have written files
    /// since it was read. It only says which paths differ, and those are read again now, so
    /// whatever is on disk at this moment wins. Returns true if anything changed.
    pub fn catch_up(&mut self, fresh: Vault) -> bool {
        let mut rels: BTreeSet<&str> = BTreeSet::new();
        for (rel, n) in &self.notes {
            if fresh.notes.get(rel).is_none_or(|f| f.content != n.content) {
                rels.insert(rel);
            }
        }
        rels.extend(fresh.notes.keys().filter(|r| !self.notes.contains_key(*r)).map(String::as_str));
        rels.extend(self.files.symmetric_difference(&fresh.files).map(String::as_str));
        rels.extend(self.folders.symmetric_difference(&fresh.folders).map(String::as_str));
        let paths: Vec<PathBuf> = rels.into_iter().map(|r| self.abs(r)).collect();
        drop_later(fresh);
        !paths.is_empty() && self.reload_paths(&paths)
    }

    /// Drops a note, file or folder that is no longer on disk. Returns true if it was listed.
    fn forget(&mut self, rel: &str) -> bool {
        if self.notes.contains_key(rel) {
            self.index_removing(rel);
            self.notes.remove(rel);
            return true;
        }
        if self.files.remove(rel) {
            self.rebuild_file_index();
            self.revision += 1;
            return true;
        }
        if self.folders.remove(rel) {
            let prefix = format!("{rel}/");
            self.notes.retain(|k, _| !k.starts_with(&prefix));
            self.folders.retain(|f| !f.starts_with(&prefix));
            self.files.retain(|f| !f.starts_with(&prefix));
            self.rebuild_indexes();
            return true;
        }
        false
    }

    /// Pick a free "Untitled N.md" style path inside `folder`.
    pub fn unique_path(&self, folder: &str, base: &str) -> String {
        let join = |name: &str| {
            if folder.is_empty() { format!("{name}.md") } else { format!("{folder}/{name}.md") }
        };
        let first = join(base);
        if !self.notes.contains_key(&first) && !self.abs(&first).exists() {
            return first;
        }
        (1..).map(|i| join(&format!("{base} {i}"))).find(|p| !self.notes.contains_key(p) && !self.abs(p).exists()).unwrap()
    }

    /// Writes a new note. Fails, writing nothing, if something is already at `rel` (even a file
    /// the vault doesn't list as a note) or if `rel` isn't a plain path inside the vault.
    pub fn create_note(&mut self, rel: &str, content: &str) -> std::io::Result<()> {
        check_rel(rel)?;
        let abs = self.abs(rel);
        if self.notes.contains_key(rel) || fs::symlink_metadata(&abs).is_ok() {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file with that name already exists"));
        }
        if let Some(dir) = abs.parent() {
            fs::create_dir_all(dir)?;
        }
        // Claims the name, so a file that appeared since the check above isn't written over.
        fs::OpenOptions::new().write(true).create_new(true).open(&abs)?;
        self.write(rel, content).inspect_err(|_| {
            let _ = fs::remove_file(&abs);
        })
    }

    /// Lists a file just added to the vault (an attachment), so links to it resolve at once.
    pub fn add_file(&mut self, rel: &str) {
        self.add_folder_chain(parent_of(rel));
        if self.files.insert(rel.to_string()) {
            self.rebuild_file_index();
            self.revision += 1;
        }
    }

    pub fn create_folder(&mut self, rel: &str) -> std::io::Result<()> {
        if rel.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a path inside the vault"));
        }
        check_rel(rel)?;
        fs::create_dir_all(self.abs(rel))?;
        self.add_folder_chain(rel);
        self.revision += 1;
        Ok(())
    }

    /// Move a note, file or folder to the trash. Refuses the vault itself, and any path that
    /// isn't a plain one inside it.
    pub fn delete(&mut self, rel: &str) -> std::io::Result<crate::trash::Trashed> {
        if rel.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a path inside the vault"));
        }
        check_rel(rel)?;
        let abs = self.abs(rel);
        let is_dir = abs.is_dir();
        let went = crate::trash::trash(&abs, &self.root)?;
        if is_dir {
            let prefix = format!("{rel}/");
            self.notes.retain(|k, _| !k.starts_with(&prefix));
            self.folders.retain(|f| f != rel && !f.starts_with(&prefix));
            self.files.retain(|f| !f.starts_with(&prefix));
            self.rebuild_indexes();
        } else if self.notes.contains_key(rel) {
            self.index_removing(rel);
            self.notes.remove(rel);
        } else {
            self.files.remove(rel);
            self.rebuild_file_index();
            self.revision += 1;
        }
        Ok(went)
    }

    /// Rename/move a note, and rewrite the links that pointed at it so they still do.
    /// Once the move is done it succeeds, saying which notes' links were rewritten and which couldn't be.
    pub fn rename_note(&mut self, from: &str, to: &str) -> std::io::Result<Relinked> {
        if from == to {
            return Ok(Relinked::default());
        }
        // Checked before anything moves: the index is updated after the move, and needs the note.
        if !self.notes.contains_key(from) {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such note in the vault"));
        }
        check_rel(to)?;
        let to_abs = self.abs(to);
        if self.notes.contains_key(to) || taken(&self.abs(from), &to_abs) {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a note with that name already exists"));
        }
        if let Some(p) = to_abs.parent() {
            fs::create_dir_all(p)?;
        }
        let moves = [(from.to_string(), to.to_string())];
        let before = self.links_before_move(&moves);
        let file_links = self.file_links_before_move(&moves);
        rename_new(&self.abs(from), &to_abs)?;
        self.index_removing(from);
        let mut note = self.notes.remove(from).expect("renamed note exists");
        note.rel = to.to_string();
        note.name = stem_of(to).to_string();
        self.notes.insert(to.to_string(), note);
        self.index_added(to);
        self.add_folder_chain(parent_of(to));
        let mut out = Relinked::default();
        self.fix_links_after_move(before, &mut out);
        self.fix_file_links(file_links, &mut out);
        Ok(out)
    }

    /// Renames or moves an attachment (any file that isn't a note), and rewrites the links to
    /// it so they still open it. Once the move is done it succeeds: see `Relinked`.
    pub fn rename_file(&mut self, from: &str, to: &str) -> std::io::Result<Relinked> {
        if from == to {
            return Ok(Relinked::default());
        }
        if !self.files.contains(from) {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such file in the vault"));
        }
        check_rel(to)?;
        let to_abs = self.abs(to);
        if self.notes.contains_key(to) || taken(&self.abs(from), &to_abs) {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "a file with that name already exists"));
        }
        if let Some(p) = to_abs.parent() {
            fs::create_dir_all(p)?;
        }
        let moves = [(from.to_string(), to.to_string())];
        let file_links = self.file_links_before_move(&moves);
        rename_new(&self.abs(from), &to_abs)?;
        self.files.remove(from);
        self.files.insert(to.to_string());
        self.add_folder_chain(parent_of(to));
        self.rebuild_file_index();
        self.revision += 1;
        let mut out = Relinked::default();
        self.fix_file_links(file_links, &mut out);
        Ok(out)
    }

    /// Rename/move a folder, and rewrite the links into it so they still point where they did.
    /// Once the move is done it succeeds, saying which notes' links were rewritten and which couldn't be.
    pub fn rename_folder(&mut self, from: &str, to: &str) -> std::io::Result<Relinked> {
        if to.is_empty() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a path inside the vault"));
        }
        if !self.folders.contains(from) {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such folder in the vault"));
        }
        check_rel(to)?;
        if to.starts_with(&format!("{from}/")) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "a folder can't go inside itself"));
        }
        if taken(&self.abs(from), &self.abs(to)) {
            return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "target exists"));
        }
        // As for a note: the folder it goes into is made if it isn't there.
        if let Some(p) = self.abs(to).parent() {
            fs::create_dir_all(p)?;
        }
        let prefix = format!("{from}/");
        let moved_to = |r: &str| r.strip_prefix(&prefix).map(|rest| format!("{to}/{rest}"));
        let moves: Vec<(String, String)> = self.notes.keys().filter_map(|k| moved_to(k).map(|t| (k.clone(), t))).collect();
        let before = self.links_before_move(&moves);
        let file_moves: Vec<(String, String)> = self.files.iter().filter_map(|f| moved_to(f).map(|t| (f.clone(), t))).collect();
        let file_links = self.file_links_before_move(&[moves.clone(), file_moves].concat());
        rename_new(&self.abs(from), &self.abs(to))?;
        for (old, new) in &moves {
            let mut n = self.notes.remove(old).unwrap();
            n.rel = new.clone();
            self.notes.insert(new.clone(), n);
        }
        self.files = std::mem::take(&mut self.files).into_iter().map(|f| moved_to(&f).unwrap_or(f)).collect();
        self.folders =
            std::mem::take(&mut self.folders).into_iter().map(|f| if f == from { to.to_string() } else { moved_to(&f).unwrap_or(f) }).collect();
        self.add_folder_chain(to);
        self.rebuild_indexes();
        let mut out = Relinked::default();
        self.fix_links_after_move(before, &mut out);
        self.fix_file_links(file_links, &mut out);
        Ok(out)
    }

    /// Before notes or attachments move (`moves` lists old and new paths): every link to an
    /// attachment that a move could break. That is the links to a moving file, every file link
    /// in a moving note (a relative path changes meaning when its note moves), and links by a
    /// name that a moving file takes (a file arriving closer would open instead). When notes
    /// move, also every markdown link to a note (`[text](Note.md)`): wikilinks are left to
    /// `links_before_move`, but these are paths, which a move breaks the same way.
    fn file_links_before_move(&self, moves: &[(String, String)]) -> Vec<FileLink> {
        let moved: HashMap<&str, &str> = moves.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let after = |r: &str| moved.get(r).map(|s| s.to_string()).unwrap_or_else(|| r.to_string());
        let name_of = |p: &str| p.rsplit('/').next().unwrap_or(p).to_lowercase();
        let arriving: BTreeSet<String> = moves.iter().filter(|(a, _)| self.files.contains(a)).map(|(_, b)| name_of(b)).collect();
        let notes_move = moves.iter().any(|(a, _)| self.notes.contains_key(a));
        // Only the moving notes can have file links that break, unless a file moves. When a
        // note moves, any note with a markdown link or reference definition might point at it.
        let files_move = !arriving.is_empty();
        let sources: Vec<&Note> = if files_move {
            self.notes.values().collect()
        } else {
            self.notes
                .values()
                .filter(|n| moved.contains_key(n.rel.as_str()) || (notes_move && (n.content.contains("](") || n.content.contains("]:"))))
                .collect()
        };
        let mut out = Vec::new();
        for n in sources {
            let moving = moved.contains_key(n.rel.as_str());
            let mut keep = |text: &str, markdown: bool| {
                let file = if markdown { self.resolve_md_file(text, &n.rel) } else { self.resolve_file(text, &n.rel) };
                let target = if markdown { md_link_path(text) } else { text.to_string() };
                if let Some(file) = file
                    && (moving || moved.contains_key(file.as_str()) || arriving.contains(&name_of(&target)))
                {
                    out.push(FileLink { src: after(&n.rel), text: text.to_string(), file: after(&file), markdown, note: false });
                }
            };
            for l in &n.links {
                keep(l, false);
            }
            let mut to_notes = Vec::new();
            scan_md_links(&n.content, |_, dest| {
                // As following the link does: a note it names comes before a file.
                match self.resolve_md_note(dest, &n.rel) {
                    Some(note) if notes_move => {
                        to_notes.push(FileLink { src: after(&n.rel), text: dest.to_string(), file: after(&note), markdown: true, note: true })
                    }
                    Some(_) => {}
                    None => keep(dest, true),
                }
            });
            out.extend(to_notes);
        }
        out
    }

    /// After a move: rewrites the links from `file_links_before_move` that no longer open their
    /// file, adding to `out`. A note that can't be written is noted there, and the rest go on.
    fn fix_file_links(&mut self, links: Vec<FileLink>, out: &mut Relinked) {
        // Per note: new text for wikilink targets, and for markdown link targets.
        type Rewrites = (HashMap<String, String>, HashMap<String, String>);
        let mut by_note: BTreeMap<String, Rewrites> = BTreeMap::new();
        for l in links {
            let opens = match (l.note, l.markdown) {
                (true, _) => self.resolve_md_note(&l.text, &l.src),
                (false, true) => self.resolve_md_file(&l.text, &l.src),
                (false, false) => self.resolve_file(&l.text, &l.src),
            };
            if opens.as_deref() == Some(l.file.as_str()) {
                continue;
            }
            let maps = by_note.entry(l.src.clone()).or_default();
            if l.markdown {
                // A `#heading` (or `#page=3`) after the path stays.
                let fragment = l.text.find('#').map_or("", |i| &l.text[i..]);
                maps.1.insert(l.text.clone(), format!("{}{fragment}", encode_md_dest(&relative_path(parent_of(&l.src), &l.file))));
            } else {
                // The file's name; or when that opens another file from there, its path; or
                // when even that does (a file at the root is named by a bare name, and a path
                // is read from the note's folder first), the way there from the note.
                let name = l.file.rsplit('/').next().unwrap_or(&l.file).to_string();
                let new = [name, l.file.clone(), relative_path(parent_of(&l.src), &l.file)]
                    .into_iter()
                    .find(|t| self.resolve_file(t, &l.src).as_deref() == Some(l.file.as_str()))
                    .unwrap_or_else(|| l.file.clone());
                maps.0.insert(l.text, new);
            }
        }
        for (src, (wiki, md)) in by_note {
            let Some(content) = self.text_on_disk(&src) else { continue };
            let updated = rewrite_md_links(&rewrite_links(&content, &wiki), &md);
            if updated != content {
                out.write(self, src, &updated);
            }
        }
    }

    /// Before notes move (`moves` lists old and new paths): every link that a move could make
    /// point somewhere else, with the note it should point at afterwards. That is the links to a
    /// moving note, and links by name or path that a note arriving somewhere could take over.
    fn links_before_move(&self, moves: &[(String, String)]) -> PendingLinks {
        let moved: HashMap<&str, &str> = moves.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let mut sources: BTreeSet<&str> = BTreeSet::new();
        for (from, to) in moves {
            // (A note's links to itself aren't backlinks.)
            sources.insert(from);
            sources.extend(self.backlinks(from).iter().map(String::as_str));
            let keys = [stem_of(to).to_lowercase(), to.strip_suffix(".md").unwrap_or(to).to_lowercase()];
            sources.extend(keys.iter().filter_map(|k| self.linked_by.get(k)).flatten().map(String::as_str));
        }
        let after = |r: &str| moved.get(r).map(|s| s.to_string()).unwrap_or_else(|| r.to_string());
        sources
            .into_iter()
            .filter_map(|src| {
                let n = self.notes.get(src)?;
                let links: Vec<(String, String)> = n.links.iter().filter_map(|l| self.resolve(l).map(|r| (l.clone(), after(&r)))).collect();
                (!links.is_empty()).then(|| (after(src), links))
            })
            .collect()
    }

    /// After a move: rewrites the links from `links_before_move` that no longer point where
    /// they should, adding to `out`. A note that can't be written is noted there, and the rest
    /// go on: the move has happened, so stopping would only leave more links behind.
    fn fix_links_after_move(&mut self, pending: PendingLinks, out: &mut Relinked) {
        for (src, links) in pending {
            let map: HashMap<String, String> = links
                .into_iter()
                .filter(|(text, want)| self.resolve(text).as_deref() != Some(want))
                .map(|(text, want)| {
                    let new = self.link_text(&want);
                    (text, new)
                })
                .collect();
            if map.is_empty() {
                continue;
            }
            let Some(content) = self.text_on_disk(&src) else { continue };
            let updated = rewrite_links(&content, &map);
            if updated != content {
                out.write(self, src, &updated);
            }
        }
    }

    /// A note's text as it is on disk now, to rewrite its links: a change made outside the app
    /// that the watcher hasn't reported yet must not be written over with the older text. The
    /// vault takes the new text too. None if the note is gone or can't be read as text.
    fn text_on_disk(&mut self, rel: &str) -> Option<String> {
        let known = self.notes.get(rel)?;
        let abs = self.abs(rel);
        let text = fs::read_to_string(&abs).ok()?;
        if text != known.content {
            self.reload_path(&abs);
        }
        Some(text)
    }

    /// The shortest link text that opens `rel`: its name, or its path when the name is taken.
    /// A note at the root has a path without a `/`, which would be read as a name: it gets a
    /// leading `/` (`[[/a]]`, when `a.md` and `A.md` are both there).
    fn link_text(&self, rel: &str) -> String {
        let name = stem_of(rel);
        let path = rel.strip_suffix(".md").unwrap_or(rel);
        [name.to_string(), path.to_string(), format!("/{path}")]
            .into_iter()
            .find(|t| self.resolve(t).as_deref() == Some(rel))
            .unwrap_or_else(|| path.to_string())
    }

    /// Full-text search, ignoring case. Every whitespace-separated term must appear in the note
    /// or its name. Matching runs on the original text, so no lowercase copy is kept.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        let terms: Vec<regex::Regex> =
            query.split_whitespace().filter_map(|t| regex::RegexBuilder::new(&regex::escape(t)).case_insensitive(true).build().ok()).collect();
        if terms.is_empty() {
            return vec![];
        }
        let mut hits = Vec::new();
        for n in self.notes.values() {
            if !terms.iter().all(|t| t.is_match(&n.content) || t.is_match(&n.name)) {
                continue;
            }
            // Lines with any term, in order.
            let mut starts: Vec<usize> = terms.iter().flat_map(|t| t.find_iter(&n.content).map(|m| m.start())).collect();
            starts.sort_unstable();
            let mut lines: Vec<usize> = Vec::new();
            let (mut line, mut pos) = (0, 0);
            for s in starts {
                line += n.content.as_bytes()[pos..s].iter().filter(|b| **b == b'\n').count();
                pos = s;
                if lines.last() != Some(&line) {
                    lines.push(line);
                }
            }
            if lines.is_empty() {
                hits.push(SearchHit { rel: n.rel.clone(), line_no: 0, line: String::new() });
                if hits.len() >= limit {
                    return hits;
                }
                continue;
            }
            let mut text = n.content.lines().enumerate();
            for want in lines {
                let Some((i, l)) = text.find(|(i, _)| *i == want) else { break };
                hits.push(SearchHit { rel: n.rel.clone(), line_no: i, line: l.trim().chars().take(160).collect() });
                if hits.len() >= limit {
                    return hits;
                }
            }
        }
        hits
    }
}

/// Notes (by their path after a move) with links to keep pointing at the same note: each link's
/// target text and the path it should open.
type PendingLinks = Vec<(String, Vec<(String, String)>)>;

impl Relinked {
    /// Writes a note's rewritten links, recording it as touched or failed.
    fn write(&mut self, vault: &mut Vault, src: String, text: &str) {
        match vault.write(&src, text) {
            Ok(()) if !self.touched.contains(&src) => self.touched.push(src),
            Ok(()) => {}
            Err(e) if !self.failed.iter().any(|(r, _)| *r == src) => self.failed.push((src, e.to_string())),
            Err(_) => {}
        }
    }
}

/// What a rename or move did to links elsewhere. The move itself has happened whenever this is
/// returned: a note whose links couldn't be rewritten doesn't undo it.
#[derive(Debug, Default)]
pub struct Relinked {
    /// Notes whose links were rewritten.
    pub touched: Vec<String>,
    /// Notes whose links still point at the old path, as writing them failed, and why.
    pub failed: Vec<(String, String)>,
}

/// A link to an attachment, to keep opening `file` after a move. Paths are the ones after it.
struct FileLink {
    src: String,
    /// The link's target as written: a wikilink's, or a markdown link's (still percent-encoded).
    text: String,
    file: String,
    markdown: bool,
    /// A markdown link to a note rather than to an attachment (`file` is then the note).
    note: bool,
}

/// Decodes `%XX` escapes; a `%` not followed by two hex digits stays as it is.
pub fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(hi), Some(lo)) = (b.get(i + 1).and_then(|&c| hex(c)), b.get(i + 2).and_then(|&c| hex(c)))
        {
            out.push(hi << 4 | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    out
}

/// Like `percent_decode_bytes`; bytes that aren't UTF-8 become U+FFFD.
pub fn percent_decode(s: &str) -> String {
    String::from_utf8_lossy(&percent_decode_bytes(s)).into_owned()
}

/// The path a markdown link target (`[text](dest)`, as written) names: the part before any
/// `#fragment`, percent-decoded. The fragment is cut off first, so an escaped `%23` stays part
/// of the path.
pub fn md_link_path(dest: &str) -> String {
    percent_decode(dest.split('#').next().unwrap_or(""))
}

/// A markdown link target for a path: the characters that would end or break it are escaped.
fn encode_md_dest(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '%' => out.push_str("%25"),
            // Else read as the start of a `#heading` after the path.
            '#' => out.push_str("%23"),
            c => out.push(c),
        }
    }
    out
}

/// The path from folder `from` to `to` (both relative to the vault root), with `..` as needed.
fn relative_path(from: &str, to: &str) -> String {
    let a: Vec<&str> = from.split('/').filter(|s| !s.is_empty()).collect();
    let b: Vec<&str> = to.split('/').filter(|s| !s.is_empty()).collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<&str> = vec![".."; a.len() - common];
    parts.extend(&b[common..]);
    parts.join("/")
}

/// Whether a markdown link target is a web or mail link, or an `#anchor` in the same note.
fn is_web(dest: &str) -> bool {
    dest.contains("://") || dest.starts_with('#') || dest.to_ascii_lowercase().starts_with("mailto:")
}

/// The target of a reference definition (`[label]: dest`, used by `[text][label]` and
/// `![alt][label]`) on a line, as a byte range of the line, without `<>`. Footnotes
/// (`[^1]: text`) aren't definitions.
fn reference_dest(line: &str) -> Option<std::ops::Range<usize>> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let label_len = line[indent..].strip_prefix('[')?.find(']')?;
    let label = &line[indent + 1..indent + 1 + label_len];
    if label.trim().is_empty() || label.starts_with(['^', '[']) {
        return None;
    }
    let after = line[indent + 1 + label_len + 1..].strip_prefix(':')?;
    let start = line.len() - after.trim_start().len();
    let rest = &line[start..];
    if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        return Some(start + 1..start + 1 + end);
    }
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    (end > 0).then_some(start..start + end)
}

/// Walks the markdown links and images with a local target, `[text](dest)` and `![alt](dest)`,
/// and reference definitions (`[label]: dest`), outside code. `f` gets each target's byte
/// offset in `content` and its text as written (without `<>`, and without a title). Web links,
/// mail links and `#anchors` are skipped.
fn scan_md_links<'a>(content: &'a str, mut f: impl FnMut(usize, &'a str)) {
    let code = crate::markdown::hidden(content).code;
    let mut skip = Skip::new(&code);
    let mut offset = 0;
    for raw in content.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        if let Some(dest) = reference_dest(line) {
            // The rest of the line is the definition's title, not links.
            if skip.code_at(line_start).is_none() && skip.clear_until(line_start + dest.end) {
                if !is_web(&line[dest.clone()]) {
                    f(line_start + dest.start, &content[line_start + dest.start..line_start + dest.end]);
                }
                continue;
            }
        }
        let bytes = line.as_bytes();
        let mut j = 0;
        while j < bytes.len() {
            if let Some(end) = skip.code_at(line_start + j) {
                j = end - line_start;
                continue;
            }
            match bytes[j] {
                b']' if bytes.get(j + 1) == Some(&b'(') => {
                    let start = j + 2;
                    let (dest, end) = if bytes.get(start) == Some(&b'<') {
                        match line[start + 1..].find('>') {
                            Some(e) => (start + 1..start + 1 + e, start + 2 + e),
                            None => (start..start, start),
                        }
                    } else {
                        // Up to a space (a title follows) or the `)` that closes the link.
                        let mut depth = 0;
                        let mut e = start;
                        while e < bytes.len() {
                            match bytes[e] {
                                b'(' => depth += 1,
                                b')' if depth == 0 => break,
                                b')' => depth -= 1,
                                b' ' => break,
                                _ => {}
                            }
                            e += 1;
                        }
                        (start..e, e)
                    };
                    let d = &line[dest.clone()];
                    if !d.is_empty() && !is_web(d) && skip.clear_until(line_start + end) {
                        f(line_start + dest.start, &content[line_start + dest.start..line_start + dest.end]);
                    }
                    j = end.max(j + 1);
                    continue;
                }
                _ => {}
            }
            j += 1;
        }
    }
}

/// Walks forward through sorted, disjoint byte ranges of code (see [`crate::markdown::hidden`]).
struct Skip<'a> {
    code: &'a [std::ops::Range<usize>],
    next: usize,
}

impl<'a> Skip<'a> {
    fn new(code: &'a [std::ops::Range<usize>]) -> Self {
        Skip { code, next: 0 }
    }

    /// When byte `at` is in code: where that code ends. Positions must not go backwards.
    fn code_at(&mut self, at: usize) -> Option<usize> {
        while self.code.get(self.next).is_some_and(|r| r.end <= at) {
            self.next += 1;
        }
        self.code.get(self.next).filter(|r| r.start <= at).map(|r| r.end)
    }

    /// Whether no code starts before byte `end`, from the position last asked about: a link
    /// that runs into code isn't one.
    fn clear_until(&self, end: usize) -> bool {
        self.code.get(self.next).is_none_or(|r| r.start >= end)
    }
}

/// Replaces markdown link targets: each one (as `scan_md_links` reads it) that is a key of `map`
/// gets the mapped text instead.
fn rewrite_md_links(content: &str, map: &HashMap<String, String>) -> String {
    if map.is_empty() {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len());
    let mut at = 0;
    scan_md_links(content, |start, dest| {
        if let Some(new) = map.get(dest) {
            out.push_str(&content[at..start]);
            out.push_str(new);
            at = start + dest.len();
        }
    });
    out.push_str(&content[at..]);
    out
}

/// The real path of `p`, as `fs::canonicalize` gives it, but on Windows without the `\\?\` prefix
/// that adds whenever the plain form names the same file. Paths from dialogs, drops and the
/// file watcher are in the plain form, so the vault's root must be too for them to match.
pub fn canonical(p: &Path) -> std::io::Result<PathBuf> {
    dunce::canonicalize(p)
}

/// Replaces a file's contents so that it is never seen half written: the text goes to a hidden
/// file next to it, which is synced and then renamed over it. A symbolic link is followed, so
/// the file it points at gets the new text. A hard link isn't: the file gets a new inode, so
/// other names for the old one keep the old text; and on Unix the new file belongs to whoever
/// runs the app, without the old one's extended attributes. Returns the new modification time.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<SystemTime> {
    use std::io::Write;
    let target = match fs::canonicalize(path) {
        Ok(real) => real,
        Err(_) => path.to_path_buf(),
    };
    let dir = target.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    fs::create_dir_all(dir)?;
    let name = target.file_name().ok_or_else(|| std::io::Error::other("no file name"))?.to_string_lossy();
    // Unique per write too, so two writes to one file at once never share a temp file.
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let result = (|| {
        let old = fs::metadata(&target).ok();
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        // The text must never be readable by more people than the file it replaces: the temp
        // file is created with the old file's permissions, not the default ones.
        #[cfg(unix)]
        if let Some(m) = &old {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            opts.mode(m.permissions().mode() & 0o7777);
        }
        let mut f = opts.open(&tmp)?;
        if let Some(m) = &old {
            // The umask may have taken bits off the mode above.
            let _ = f.set_permissions(m.permissions());
        }
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &target)?;
        // The rename itself survives a power cut once the folder is synced too.
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        fs::metadata(&target)?.modified()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Checks a path the app is about to create: a plain path inside the vault, with no part that
/// starts with a dot. The vault never lists such files (see `is_hidden`), so a note made there
/// would vanish from the app on the next scan.
fn check_rel(rel: &str) -> std::io::Result<()> {
    if normalize(rel).as_deref() != Some(rel) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a path inside the vault"));
    }
    if rel.split('/').any(is_hidden) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "names can't start with a dot (such files are hidden)"));
    }
    Ok(())
}

/// Whether moving `from` to `to` would replace something. `symlink_metadata`, so a broken link
/// there counts too. On a case-insensitive drive `to` can name `from` itself (a rename that only
/// changes case, `note.md` to `Note.md`): that isn't taken.
fn taken(from: &Path, to: &Path) -> bool {
    let Ok(there) = fs::symlink_metadata(to) else { return false };
    // Only a change of case: a different name for the same file is a link, hard or symbolic,
    // which renaming would replace (or, for a hard link, silently not do at all).
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    !(lower(from) == lower(to) && same_entry(from, to, &there))
}

/// Moves `from` to `to`, which `taken` has found free. Where the system can, the move fails
/// instead of replacing something that appeared at `to` since that check; a plain rename would
/// write over it without a word.
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    // Something there that `taken` let through is `from` itself under another case.
    if fs::symlink_metadata(to).is_ok() {
        return fs::rename(from, to);
    }
    rename_no_replace(from, to)
}

/// Moves `from` to `to`, failing with `AlreadyExists` if something is at `to`. On Linux the
/// system checks and moves in one step; elsewhere there is a short gap between the two.
pub fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let cstr = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::other);
        let (f, t) = (cstr(from)?, cstr(to)?);
        // SAFETY: both strings are NUL-terminated and live until the call returns.
        let r = unsafe { libc::renameat2(libc::AT_FDCWD, f.as_ptr(), libc::AT_FDCWD, t.as_ptr(), libc::RENAME_NOREPLACE) };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        // EINVAL: a filesystem without the flag (some network and FUSE ones); ENOSYS: an old
        // kernel. Only those fall back to the plain rename below.
        if !matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS)) {
            return Err(e);
        }
    }
    if fs::symlink_metadata(to).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "target exists"));
    }
    fs::rename(from, to)
}

#[cfg(unix)]
fn same_entry(from: &Path, _to: &Path, there: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(from).is_ok_and(|m| m.dev() == there.dev() && m.ino() == there.ino())
}

#[cfg(not(unix))]
fn same_entry(from: &Path, to: &Path, _there: &fs::Metadata) -> bool {
    matches!((fs::canonicalize(from), fs::canonicalize(to)), (Ok(a), Ok(b)) if a == b)
}

/// Whether the last part of `abs` is on disk spelled exactly so, case included.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn name_on_disk(abs: &Path) -> bool {
    let (Some(dir), Some(name)) = (abs.parent(), abs.file_name()) else { return true };
    fs::read_dir(dir).is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.file_name() == name)))
}

/// What separates folders in a path written in a note. On Windows `\` does too, so it must
/// be split on as well, or `..\..\x` would get past the checks below.
#[cfg(windows)]
const SEPARATORS: &[char] = &['/', '\\'];
#[cfg(not(windows))]
const SEPARATORS: &[char] = &['/'];

/// Resolves `.` and `..` in a relative path, joining it with `/`; None if it climbs out of the
/// vault. On Windows a part with a `:` (a drive, as in `C:\x`, or a stream) is refused too,
/// as joining it to the vault folder would leave it.
pub fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split(SEPARATORS) {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            #[cfg(windows)]
            p if p.contains(':') => return None,
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

/// Rewrites wikilink targets: each `[[target...]]` whose target (as `extract_links_and_tags`
/// reads it) is a key of `map` gets the mapped text instead, keeping any heading or alias.
/// Links in code and in the frontmatter are left alone, as they aren't links.
pub fn rewrite_links(content: &str, map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(content.len());
    let mut at = 0;
    scan(
        content,
        |start, target| {
            if let Some(new) = map.get(target) {
                out.push_str(&content[at..start]);
                out.push_str(new);
                at = start + target.len();
            }
        },
        |_| {},
    );
    out.push_str(&content[at..]);
    out
}

pub fn is_tag_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '/')
}

/// Finds the `[[links]]` and `#tags` the preview shows: none in code or math.
pub fn extract_links_and_tags(content: &str) -> (Vec<String>, Vec<String>) {
    let mut links = Vec::new();
    let mut tags = Vec::new();
    scan(content, |_, l| links.push(l.to_string()), |t| tags.push(t.to_string()));
    tags.sort();
    tags.dedup();
    (links, tags)
}

/// Walks a note's links and tags. `link` gets each wikilink target (without heading or alias,
/// trimmed) and its byte offset in `content`; `tag` gets each tag, from the body or from the
/// frontmatter's `tags` key.
fn scan<'a>(content: &'a str, mut link: impl FnMut(usize, &'a str), mut tag: impl FnMut(&'a str)) {
    let hidden = crate::markdown::hidden(content);
    let front = hidden.front.unwrap_or(0..0);
    let mut skip = Skip::new(&hidden.code);
    // The frontmatter key the lines being read belong to.
    let mut front_key = "";
    let mut offset = 0;
    for raw in content.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let t = line.trim_start();
        if line_start < front.end && offset > front.start {
            // Not the `---` lines that open and close it.
            if line_start == front.start || offset >= front.end {
                continue;
            }
            if let Some(rest) = t.strip_prefix("- ") {
                // A block list item: a tag when the list is the `tags` key's.
                let item = rest.trim().trim_matches(['"', '\'']).trim_start_matches('#');
                if front_key == "tags" && !item.is_empty() && item.chars().all(is_tag_char) {
                    tag(item);
                }
            } else if !line.starts_with([' ', '\t']) && !t.is_empty() && !t.starts_with('#') {
                let (key, rest) = t.split_once(':').unwrap_or((t, ""));
                front_key = key.trim();
                if front_key == "tags" {
                    for item in rest.split([',', '[', ']', ' ']).map(|s| s.trim().trim_matches(['"', '\'']).trim_start_matches('#')) {
                        if !item.is_empty() && item.chars().all(is_tag_char) {
                            tag(item);
                        }
                    }
                }
            }
            continue;
        }
        let bytes = line.as_bytes();
        // Once no `]]` follows some point, none follows any later one: without this, a line of
        // unclosed `[[` would be searched to its end once for each of them.
        let mut unclosed = false;
        let mut j = 0;
        while j < bytes.len() {
            if let Some(end) = skip.code_at(line_start + j) {
                j = end - line_start;
                continue;
            }
            let b = bytes[j];
            if b == b'['
                && bytes.get(j + 1) == Some(&b'[')
                && !unclosed
                && let Some(end) = line[j + 2..].find("]]").or_else(|| {
                    unclosed = true;
                    None
                })
                && skip.clear_until(line_start + j + 2 + end + 2)
            {
                let inner = &line[j + 2..j + 2 + end];
                // An unclosed `[[` before a link (`[[ a [[B]]`): the link is the innermost one,
                // as the preview reads it.
                if let Some(k) = inner.rfind("[[") {
                    j += 2 + k;
                    continue;
                }
                let raw_target = inner.split(['|', '#']).next().unwrap_or("");
                let target = raw_target.trim();
                if !target.is_empty() {
                    let lead = raw_target.len() - raw_target.trim_start().len();
                    link(line_start + j + 2 + lead, &content[line_start + j + 2 + lead..][..target.len()]);
                }
                j += 2 + end + 2;
                continue;
            }
            if b == b'#' && (j == 0 || bytes[j - 1].is_ascii_whitespace()) {
                let rest = &line[j + 1..];
                let len: usize = rest.chars().take_while(|c| is_tag_char(*c)).map(|c| c.len_utf8()).sum();
                let found = &content[line_start + j + 1..][..len];
                // Must contain a non-digit, otherwise it's "#1" or a heading.
                if len > 0 && found.chars().any(|c| !c.is_ascii_digit()) {
                    tag(found);
                    j += 1 + len;
                    continue;
                }
            }
            j += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_tags() {
        let (l, t) = extract_links_and_tags("# Head\nSee [[A]] and [[b|B]] #tag `#no [[x]]`\n```\n[[c]]\n```\n#1 #ok/sub");
        assert_eq!(l, vec!["A", "b"]);
        assert_eq!(t, vec!["ok/sub", "tag"]);
    }

    #[test]
    fn rewrite() {
        let map = HashMap::from([("Old".to_string(), "New".to_string()), ("old".to_string(), "New".to_string())]);
        let src = "x [[Old]] [[old|a]] [[Other]] [[ Old #h]] `[[Old]]`\n```\n[[Old]]\n```\n";
        assert_eq!(rewrite_links(src, &map), "x [[New]] [[New|a]] [[Other]] [[ New #h]] `[[Old]]`\n```\n[[Old]]\n```\n");
        // Frontmatter isn't read for links, so it isn't rewritten either.
        assert_eq!(rewrite_links("---\nup: \"[[Old]]\"\n---\n[[Old]]", &map), "---\nup: \"[[Old]]\"\n---\n[[New]]");
        // A `~~~` or a shorter run inside a ``` block is code, not its end.
        let src = "````\n~~~\n[[Old]]\n```\n[[Old]]\n````\n[[Old]]\n";
        assert_eq!(rewrite_links(src, &map), "````\n~~~\n[[Old]]\n```\n[[Old]]\n````\n[[New]]\n");
        let md = HashMap::from([("a.png".to_string(), "b.png".to_string())]);
        assert_eq!(rewrite_md_links("```\n~~~\n![](a.png)\n```\n![](a.png)\n", &md), "```\n~~~\n![](a.png)\n```\n![](b.png)\n");
    }

    /// Code spans as CommonMark reads them: opened and closed by runs of the same length, and
    /// a backtick with no partner is plain text.
    #[test]
    fn code_spans_hide_links_like_markdown() {
        let (l, t) = extract_links_and_tags("``a [[X]] ` [[Y]] #t1``  [[Z]] #t2");
        assert_eq!((l, t), (vec!["Z".to_string()], vec!["t2".to_string()]));
        // A span goes on over the next lines of its paragraph: "it`s" pairs with the backtick
        // that starts the next line.
        let (l, _) = extract_links_and_tags("it`s [[A]]\n`[[B]]` and ``` [[C]] ``` [[D]]");
        assert_eq!(l, vec!["B", "D"]);
        let map = HashMap::from([("A".to_string(), "Z".to_string())]);
        assert_eq!(rewrite_links("`x\n[[A]]` [[A]]\n\n`y\n\n[[A]]`", &map), "`x\n[[A]]` [[Z]]\n\n`y\n\n[[Z]]`");
        let map = HashMap::from([("Old".to_string(), "New".to_string())]);
        assert_eq!(rewrite_links("`` [[Old]] `` [[Old]]", &map), "`` [[Old]] `` [[New]]");
        let md = HashMap::from([("a.png".to_string(), "b.png".to_string())]);
        assert_eq!(rewrite_md_links("`` ![](a.png) `` it`s ![](a.png)", &md), "`` ![](a.png) `` it`s ![](b.png)");
    }

    /// The links the index finds are the ones the preview shows (pulldown-cmark, with its
    /// options): none inside code spans, however those are laid out over lines and blocks.
    #[test]
    fn code_spans_agree_with_the_preview() {
        use pulldown_cmark::{Event, LinkType, Parser, Tag};
        let preview = |src: &str| -> Vec<String> {
            Parser::new_ext(src, crate::markdown::OPTIONS)
                .filter_map(|e| match e {
                    Event::Start(Tag::Link { link_type: LinkType::WikiLink { .. }, dest_url, .. }) => Some(dest_url.to_string()),
                    _ => None,
                })
                .collect()
        };
        let cases = [
            "a `b\n[[A]]` [[B]]",
            "a `b\n\n[[A]]` [[B]]",
            "a ``b\n` [[A]]\nc`` [[B]]",
            "a `b\n# [[A]]`",
            "a `b\n- [[A]]` [[B]]",
            "- a `b\n  [[A]]` [[B]]",
            "- a `b\n- [[A]]` [[B]]",
            "1. a `b\n2. [[A]]`",
            "> a `b\n> [[A]]` [[B]]",
            "a `b\n---\n[[A]]`",
            "a `b\n===\n[[A]]`",
            "a `b\n```\n[[A]]\n```\n[[B]]`",
            "it`s [[A]] and ``x`` [[B]]\n`[[C]]",
            "`` ` `` [[A]] ` [[B]]",
            "a `b\r\n[[A]]`\r\n[[B]]",
            "x\n`[[A]]\n\n[[B]]`",
            // Code blocks inside list items and quotes, and indented code.
            "- a\n  ```\n  [[A]]\n  ```\n[[B]]",
            "1. a\n\n       [[A]]\n\n[[B]]",
            "    [[A]]\n\n[[B]]",
            "> ```\n> [[A]]\n[[B]]",
            "- ```\n  [[A]]\n- [[B]]",
            // A heading in a list item is one line, so a span can't go on past it.
            "- # a `b\n  [[A]]` [[B]]",
            "> - # `x\n> [[A]]`",
            // Math, and a link that runs into code.
            "$[[A]]$ [[B]] $$\n[[C]]\n$$",
            "[[A `]]` [[B]]",
            "<div>\n[[A]]\n</div>\n\n[[B]]",
            // Frontmatter as the preview reads it.
            "---\nup: [[A]]\n---\n[[B]]",
            "---\n\nup: [[A]]\n---\n[[B]]",
            "\n---\nup: [[A]]\n---\n[[B]]",
            "  ---\nup: [[A]]\n---\n[[B]]",
            "---\nup: [[A]]\n...\n[[B]]",
            "---\nup: [[A]]\n",
            // An unclosed `[[` before a link: the link is the innermost one.
            "[[ foo [[Bar]]",
            "[[a [[b]] c]]",
            "x [[ [[A]] [[B]]",
            "[[A]] [[ y [[B|b]] z",
        ];
        for src in cases {
            assert_eq!(extract_links_and_tags(src).0, preview(src), "{src:?}");
        }
    }

    #[test]
    fn frontmatter_lists_are_tags_only_under_tags() {
        let (_, t) = extract_links_and_tags("---\ntags: [x]\naliases:\n- foo\n  - bar\n---\nbody");
        assert_eq!(t, vec!["x"]);
        let (_, t) = extract_links_and_tags("---\naliases:\n  - foo\ntags:\n  - one\n  - \"two\"\n# comment\n  - three\nstatus: done\n- four\n---\n");
        assert_eq!(t, vec!["one", "three", "two"]);
        let (_, t) = extract_links_and_tags("---\r\ntags: a, #b\r\n---\r\n#c\r\n");
        assert_eq!(t, vec!["a", "b", "c"]);
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    fn vault(name: &str, files: &[(&str, &str)]) -> (Vault, PathBuf) {
        let dir = std::env::temp_dir().join(format!("musubi-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        (Vault::open(dir.clone()).unwrap(), dir)
    }

    fn text(v: &Vault, rel: &str) -> String {
        let disk = fs::read_to_string(v.abs(rel)).unwrap();
        assert_eq!(disk, v.notes[rel].content, "{rel}: memory and disk agree");
        disk
    }

    /// Two notes whose paths differ only in case (a case-sensitive drive allows it): a path link
    /// written in either case opens that note, so a rename that rewrites links to a path keeps
    /// them on the note they pointed at. (A case-insensitive drive can't hold both.)
    #[cfg(target_os = "linux")]
    #[test]
    fn links_keep_their_note_when_paths_differ_only_in_case() {
        let (mut v, dir) = vault("case-paths", &[("F/a.md", "lower"), ("C.md", "upper"), ("Src.md", "[[a]] and [[F/a]]")]);
        assert_eq!(v.resolve("Src").as_deref(), Some("Src.md"));
        // `C.md` becomes `f/A.md`: `[[a]]` is now ambiguous, so it is rewritten to a path, which
        // must open `F/a.md` and not the note whose path differs only in case.
        v.rename_note("C.md", "f/A.md").unwrap();
        assert_eq!(v.resolve("F/a").as_deref(), Some("F/a.md"));
        assert_eq!(v.resolve("f/A").as_deref(), Some("f/A.md"));
        // Neither spelling: the first in sorted order, as before.
        assert_eq!(v.resolve("f/a").as_deref(), Some("F/a.md"));
        let src = text(&v, "Src.md");
        let (links, _) = extract_links_and_tags(&src);
        assert!(links.iter().all(|l| v.resolve(l).as_deref() == Some("F/a.md")), "{src}");
        assert_eq!(v.backlinks("F/a.md"), ["Src.md"]);
        assert!(v.backlinks("f/A.md").is_empty());
        let _ = fs::remove_dir_all(&dir);

        // At the root a path has no `/` and reads as a name: the rewrite gets a leading one.
        let (mut v, dir) = vault("case-root", &[("a.md", "lower"), ("B.md", "b"), ("f/Src.md", "[[a]]")]);
        v.rename_note("B.md", "A.md").unwrap();
        let src = text(&v, "f/Src.md");
        assert_eq!(src, "[[/a]]");
        assert_eq!(v.resolve("/a").as_deref(), Some("a.md"));
        assert_eq!(v.backlinks("a.md"), ["f/Src.md"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A folder moves into a folder that isn't there yet, which is made; never into itself.
    #[test]
    fn folder_moves_make_their_parent_and_refuse_their_inside() {
        let (mut v, dir) = vault("folder-parent", &[("a/N.md", "x"), ("M.md", "[[a/N]]")]);
        v.rename_folder("a", "new/deep/a").unwrap();
        assert!(v.notes.contains_key("new/deep/a/N.md"));
        let (links, _) = extract_links_and_tags(&text(&v, "M.md"));
        assert_eq!(v.resolve(&links[0]).as_deref(), Some("new/deep/a/N.md"));
        let e = v.rename_folder("new/deep/a", "new/deep/a/x/a").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!dir.join("new/deep/a/x").exists(), "nothing made for a refused move");
        assert_eq!(v.rename_folder("nope", "b").unwrap_err().kind(), std::io::ErrorKind::NotFound);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A note whose links can't be rewritten (its folder is read-only) doesn't turn a rename
    /// that happened into an error: the move stands, the other notes are fixed, and the one
    /// left behind is reported.
    #[cfg(unix)]
    #[test]
    fn a_failed_link_rewrite_still_reports_the_move() {
        use std::os::unix::fs::PermissionsExt;
        let (mut v, dir) = vault("rename-ro", &[("Old.md", "x"), ("ro/A.md", "[[Old]]"), ("B.md", "[[Old]]")]);
        let ro = dir.join("ro");
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
        // Root can write anywhere: nothing would fail.
        let writable = fs::write(ro.join("probe"), "").is_ok();
        let result = v.rename_note("Old.md", "New.md");
        fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
        let r = result.expect("the move happened, so it isn't an error");
        assert!(v.has("New.md") && !v.has("Old.md") && dir.join("New.md").exists());
        assert_eq!(r.touched, ["B.md"]);
        assert_eq!(text(&v, "B.md"), "[[New]]");
        if !writable {
            assert_eq!(r.failed.iter().map(|(rel, _)| rel.as_str()).collect::<Vec<_>>(), ["ro/A.md"]);
            assert_eq!(text(&v, "ro/A.md"), "[[Old]]");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// Two notes share a name; `[[Old]]` opens the shallower one. Renaming the other one
    /// leaves `[[Old]]` alone, and fixes the path link that named it.
    #[test]
    fn renaming_leaves_links_to_other_notes_alone() {
        let (mut v, dir) =
            vault("rename-same-name", &[("Old.md", "first"), ("b/Old.md", "second"), ("X.md", "[[Old]] [[b/Old|see]] [[b/Old#h]] `[[b/Old]]`")]);
        assert_eq!(v.resolve("Old").as_deref(), Some("Old.md"));
        let touched = v.rename_note("b/Old.md", "b/New.md").unwrap().touched;
        assert_eq!(touched, vec!["X.md"]);
        assert_eq!(text(&v, "X.md"), "[[Old]] [[New|see]] [[New#h]] `[[b/Old]]`");
        assert_eq!(v.backlinks("b/New.md"), ["X.md"]);
        assert_eq!(v.backlinks("Old.md"), ["X.md"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Renaming the note `[[Old]]` opened would leave the name to the other note: the link is
    /// rewritten so it keeps opening the renamed one.
    #[test]
    fn renaming_keeps_links_on_their_note() {
        let (mut v, dir) = vault("rename-keep", &[("Old.md", "first"), ("b/Old.md", "second"), ("X.md", "[[Old]] and [[old]]")]);
        v.rename_note("Old.md", "Renamed.md").unwrap();
        assert_eq!(text(&v, "X.md"), "[[Renamed]] and [[Renamed]]");
        // Moving a note with a unique name to another folder needs no rewrite.
        let touched = v.rename_note("Renamed.md", "c/Renamed.md").unwrap().touched;
        assert!(touched.is_empty());
        assert_eq!(text(&v, "X.md"), "[[Renamed]] and [[Renamed]]");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A note arriving where it would take over links that opened another note: those links
    /// are rewritten to keep opening that note.
    #[test]
    fn a_note_moving_in_does_not_steal_links() {
        let (mut v, dir) = vault("rename-steal", &[("a/Topic.md", "deep"), ("c/Draft.md", "draft"), ("X.md", "[[Topic]]")]);
        v.rename_note("c/Draft.md", "Topic.md").unwrap();
        assert_eq!(text(&v, "X.md"), "[[a/Topic]]");
        assert_eq!(v.resolve("a/Topic").as_deref(), Some("a/Topic.md"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_matches_names_like_resolve_does() {
        let (mut v, dir) = vault("rename-unicode", &[("Ärger.md", "x"), ("X.md", "[[ärger]] [[ÄRGER|y]]")]);
        v.rename_note("Ärger.md", "Ruhe.md").unwrap();
        assert_eq!(text(&v, "X.md"), "[[Ruhe]] [[Ruhe|y]]");
        let _ = fs::remove_dir_all(&dir);
    }

    /// The renamed note's links to itself are kept too.
    #[test]
    fn renaming_fixes_links_in_the_note_itself() {
        let (mut v, dir) = vault("rename-self", &[("a/Self.md", "[[a/Self#top]]"), ("Self.md", "root")]);
        let touched = v.rename_note("a/Self.md", "a/Me.md").unwrap().touched;
        assert_eq!(touched, vec!["a/Me.md"]);
        assert_eq!(text(&v, "a/Me.md"), "[[Me#top]]");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_a_folder_fixes_path_links_into_it() {
        let (mut v, dir) = vault(
            "rename-folder",
            &[
                ("a/Old.md", "[[a/sub/Deep]]"),
                ("a/sub/Deep.md", "[[Old]]"),
                ("b/Old.md", "other"),
                ("X.md", "[[a/Old]] [[/a/sub/Deep.md|d]] [[b/Old]] [[Old]]"),
            ],
        );
        assert_eq!(v.resolve("Old").as_deref(), Some("a/Old.md"));
        let touched = v.rename_folder("a", "c").unwrap().touched;
        // After the move, b/Old sorts before c/Old, so a bare [[Old]] would open b/Old: the
        // links that meant the moved note now name its path.
        assert_eq!(text(&v, "X.md"), "[[c/Old]] [[Deep|d]] [[b/Old]] [[c/Old]]");
        assert_eq!(text(&v, "c/Old.md"), "[[Deep]]");
        assert_eq!(text(&v, "c/sub/Deep.md"), "[[c/Old]]");
        assert_eq!(touched, vec!["X.md", "c/Old.md", "c/sub/Deep.md"]);
        // Every link still opens the note it opened before.
        assert_eq!(v.backlinks("c/Old.md"), ["X.md", "c/sub/Deep.md"]);
        assert_eq!(v.backlinks("c/sub/Deep.md").len(), 2);
        assert_eq!(v.backlinks("b/Old.md"), ["X.md"]);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Markdown links to notes (`[text](Note.md)`) open the note, so a move rewrites them as it
    /// does wikilinks: links to the moved note, and relative links in it. A heading after the
    /// path stays, and a link in code isn't one.
    #[test]
    fn moves_fix_markdown_links_to_notes() {
        let (mut v, dir) = vault(
            "md-note-links",
            &[
                ("A.md", "[b](B.md) [h](B.md#Part) [s](sub/C.md) `[c](B.md)`"),
                ("B.md", "b"),
                ("sub/C.md", "[up](../A.md) [b](<../B.md>)"),
                ("sub/D.md", "[c](./C.md) [n](C.md)"),
            ],
        );
        assert_eq!(v.resolve_md_note("../A.md", "sub/C.md").as_deref(), Some("A.md"));
        assert_eq!(v.resolve_md_note("C.md#x", "sub/D.md").as_deref(), Some("sub/C.md"));
        let r = v.rename_note("B.md", "New B.md").unwrap();
        assert_eq!(text(&v, "A.md"), "[b](New%20B.md) [h](New%20B.md#Part) [s](sub/C.md) `[c](B.md)`");
        assert_eq!(text(&v, "sub/C.md"), "[up](../A.md) [b](<../New%20B.md>)");
        assert_eq!(r.touched, vec!["A.md", "sub/C.md"]);
        // The note with the links moves, and so does the note they point at (with its folder).
        v.rename_note("sub/C.md", "deep/er/C.md").unwrap();
        assert_eq!(text(&v, "deep/er/C.md"), "[up](../../A.md) [b](<../../New%20B.md>)");
        // A bare name still opens the note wherever it is, so only the path is rewritten.
        assert_eq!(text(&v, "sub/D.md"), "[c](../deep/er/C.md) [n](C.md)");
        v.rename_folder("deep", "far").unwrap();
        assert_eq!(text(&v, "A.md"), "[b](New%20B.md) [h](New%20B.md#Part) [s](far/er/C.md) `[c](B.md)`");
        assert_eq!(text(&v, "sub/D.md"), "[c](../far/er/C.md) [n](C.md)");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn writes_replace_the_file_whole() {
        let dir = std::env::temp_dir().join(format!("musubi-atomic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("real")).unwrap();
        fs::write(dir.join("real/N.md"), "old").unwrap();
        let mut v = Vault::open(dir.clone()).unwrap();
        v.write("real/N.md", "new text").unwrap();
        assert_eq!(fs::read_to_string(dir.join("real/N.md")).unwrap(), "new text");
        assert_eq!(v.notes["real/N.md"].mtime, fs::metadata(dir.join("real/N.md")).unwrap().modified().unwrap());
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(dir.join("real")).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // The file keeps its permissions...
            fs::set_permissions(dir.join("real/N.md"), fs::Permissions::from_mode(0o600)).unwrap();
            v.write("real/N.md", "again").unwrap();
            assert_eq!(fs::metadata(dir.join("real/N.md")).unwrap().permissions().mode() & 0o777, 0o600);
            // ...and a link stays a link, with the text going to the file it points at.
            std::os::unix::fs::symlink(dir.join("real/N.md"), dir.join("L.md")).unwrap();
            let mut v = Vault::open(dir.clone()).unwrap();
            v.write("L.md", "through the link").unwrap();
            assert!(fs::symlink_metadata(dir.join("L.md")).unwrap().file_type().is_symlink());
            assert_eq!(fs::read_to_string(dir.join("real/N.md")).unwrap(), "through the link");
        }
        // A write that fails (here: the folder is a file) leaves no temporary file.
        assert!(write_atomic(&dir.join("real/N.md/x.md"), b"x").is_err());
        assert_eq!(fs::read_dir(dir.join("real")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod stress_tests {
    use super::*;
    use std::time::Instant;

    /// Run with STRESS_VAULT=/path cargo test --release stress -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bulk_changes_are_batched() {
        let Ok(root) = std::env::var("STRESS_VAULT") else { return };
        let t = Instant::now();
        let mut v = Vault::open(PathBuf::from(&root)).unwrap();
        println!("open {} notes: {:?}", v.notes.len(), t.elapsed());
        let t = Instant::now();
        v.rebuild_indexes();
        println!("one index rebuild: {:?}", t.elapsed());
        for q in ["rust", "zzzz", "graph memory", "Note 04242"] {
            let t = Instant::now();
            let n = v.search(q, 500).len();
            println!("search {q:?}: {:?} ({n} hits)", t.elapsed());
        }
        let bulk = v.root.join("BulkTest");
        fs::create_dir_all(&bulk).unwrap();
        let paths: Vec<PathBuf> = (0..1000)
            .map(|i| {
                let p = bulk.join(format!("B {i}.md"));
                fs::write(&p, format!("# B {i}\n[[Note {i:05} rust]] #bulk\n")).unwrap();
                p
            })
            .collect();
        let t = Instant::now();
        assert!(v.reload_paths(&paths));
        println!("1000 new files: {:?}", t.elapsed());
        for p in &paths {
            fs::write(p, "edited [[Other]]\n").unwrap();
        }
        let t = Instant::now();
        v.reload_paths(&paths);
        println!("1000 edits: {:?}", t.elapsed());
        assert_eq!(v.tags.get("bulk"), None);
        fs::remove_dir_all(&bulk).unwrap();
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    /// Editing one note's links in place gives the same index as rebuilding from scratch.
    #[test]
    fn incremental_matches_full() {
        let dir = std::env::temp_dir().join(format!("musubi-index-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("f")).unwrap();
        fs::write(dir.join("A.md"), "[[B]] [[C]] #x").unwrap();
        fs::write(dir.join("B.md"), "[[A]] #x #y").unwrap();
        fs::write(dir.join("f/C.md"), "[[A]] [[B]]").unwrap();
        let mut v = Vault::open(dir.clone()).unwrap();
        for content in ["[[C]] [[Missing]] #y", "", "[[B]] [[B]] [[A]] #z #x", "[[f/C|c]] #x"] {
            v.write("A.md", content).unwrap();
            let (back, tags) = (v.backlinks.clone(), v.tags.clone());
            v.rebuild_indexes();
            assert_eq!(back, v.backlinks, "after {content:?}");
            assert_eq!(tags, v.tags, "after {content:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn snapshot(v: &Vault) -> String {
        let sorted = |m: &FastMap<String, Vec<String>>| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect::<BTreeMap<_, _>>();
        let paths: BTreeMap<_, _> = v.by_path.iter().collect();
        format!(
            "back {:?}\ntags {:?}\nnames {:?}\npaths {paths:?}\nlinked {:?}",
            sorted(&v.backlinks),
            v.tags,
            sorted(&v.by_name),
            sorted(&v.linked_by)
        )
    }

    /// Creating, deleting and renaming notes updates the index the same as a rebuild would,
    /// including links that start or stop resolving and names shared by several notes.
    #[test]
    fn adding_and_removing_notes_matches_full() {
        let dir = std::env::temp_dir().join(format!("musubi-index2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("f")).unwrap();
        fs::write(dir.join("A.md"), "[[New]] [[f/New]] [[new#h|x]] [[Gone]] #x").unwrap();
        fs::write(dir.join("Gone.md"), "[[A]] #x #y").unwrap();
        fs::write(dir.join("f/C.md"), "[[A]] [[New.md]] [[/f/New]]").unwrap();
        let mut v = Vault::open(dir.clone()).unwrap();
        let check = |v: &mut Vault, step: &str| {
            let inc = snapshot(v);
            v.rebuild_indexes();
            assert_eq!(inc, snapshot(v), "after {step}");
        };
        v.create_note("f/New.md", "[[A]] #z").unwrap();
        check(&mut v, "create f/New");
        v.create_note("New.md", "[[Gone]]").unwrap();
        check(&mut v, "create New (shallower, takes over [[New]])");
        // (Through the file system, not `delete`, which would put it in the user's trash.)
        fs::remove_file(dir.join("New.md")).unwrap();
        v.reload_path(&dir.join("New.md"));
        check(&mut v, "delete New");
        v.rename_note("Gone.md", "f/Back.md").unwrap();
        check(&mut v, "rename Gone to f/Back (links rewritten)");
        v.rename_note("f/New.md", "f/Newer.md").unwrap();
        check(&mut v, "rename f/New");
        fs::remove_file(dir.join("A.md")).unwrap();
        v.reload_path(&dir.join("A.md"));
        check(&mut v, "A deleted outside the app");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn search_ignores_case() {
        let dir = std::env::temp_dir().join(format!("musubi-search-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Ärger.md"), "first line\nThe GRAPH view\nnothing\nÜBER graph again (a.b)\n").unwrap();
        fs::write(dir.join("Other.md"), "graph only").unwrap();
        let v = Vault::open(dir.clone()).unwrap();
        let hits = v.search("graph über", 50);
        assert_eq!(hits.iter().map(|h| (h.rel.as_str(), h.line_no)).collect::<Vec<_>>(), vec![("Ärger.md", 1), ("Ärger.md", 3)]);
        assert_eq!(hits[0].line, "The GRAPH view");
        // A term found only in the note's name still matches, with no line to show.
        let hits = v.search("ärger", 50);
        assert_eq!((hits.len(), hits[0].line.as_str()), (1, ""));
        // Regex characters are literal.
        assert_eq!(v.search("(a.b)", 50).len(), 1);
        assert_eq!(v.search("a.c", 50).len(), 0);
        assert_eq!(v.search("graph", 2).len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("musubi-safety-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Creating a note never writes over a file, and never outside the vault.
    #[test]
    fn create_note_keeps_existing_files() {
        let d = dir("create");
        fs::create_dir_all(d.join("v")).unwrap();
        fs::write(d.join("v/Kept.md"), "kept").unwrap();
        fs::write(d.join("v/Latin1.md"), b"caf\xe9").unwrap();
        fs::write(d.join("Outside.md"), "outside").unwrap();
        let mut v = Vault::open(d.join("v")).unwrap();
        assert_eq!(v.create_note("Kept.md", "").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(v.create_note("Latin1.md", "").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert!(v.create_note("../Outside.md", "").is_err());
        assert!(v.create_note("sub/../Kept.md", "").is_err());
        assert_eq!(fs::read_to_string(d.join("v/Kept.md")).unwrap(), "kept");
        assert_eq!(fs::read(d.join("v/Latin1.md")).unwrap(), b"caf\xe9");
        assert_eq!(fs::read_to_string(d.join("Outside.md")).unwrap(), "outside");
        v.create_note("f/New.md", "hi").unwrap();
        assert_eq!(fs::read_to_string(d.join("v/f/New.md")).unwrap(), "hi");
        let _ = fs::remove_dir_all(&d);
    }

    /// A path written another way than the vault's root (here through a link; on Windows also
    /// with `\\?\` or a short name) still names a note in it, also once it's deleted.
    #[cfg(unix)]
    #[test]
    fn other_spellings_of_vault_paths_are_in_it() {
        let d = dir("spellings");
        fs::create_dir_all(d.join("real/sub")).unwrap();
        fs::write(d.join("real/sub/N.md"), "x").unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("alias")).unwrap();
        let mut v = Vault::open(d.join("alias")).unwrap();
        assert_eq!(v.root, canonical(&d.join("real")).unwrap());
        assert_eq!(v.rel_of(&d.join("alias/sub/N.md")).as_deref(), Some("sub/N.md"));
        assert_eq!(v.rel_of(&d.join("alias/gone/deeper/X.md")).as_deref(), Some("gone/deeper/X.md"));
        assert_eq!(v.rel_of(&d.join("elsewhere.md")), None);
        fs::remove_dir_all(d.join("real/sub")).unwrap();
        assert!(v.reload_path(&d.join("alias/sub")));
        assert!(!v.has("sub/N.md"));
        let _ = fs::remove_dir_all(&d);
    }

    /// A `.md` file that isn't UTF-8 is listed as a file, not dropped.
    #[test]
    fn non_utf8_notes_are_listed_as_files() {
        let d = dir("latin1");
        fs::write(d.join("Latin1.md"), b"caf\xe9").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        assert!(v.files.contains("Latin1.md") && !v.notes.contains_key("Latin1.md"));
        fs::write(d.join("Latin1.md"), "café").unwrap();
        assert!(v.reload_path(&d.join("Latin1.md")));
        assert!(!v.files.contains("Latin1.md") && v.notes.contains_key("Latin1.md"));
        fs::write(d.join("Latin1.md"), b"caf\xe9").unwrap();
        assert!(v.reload_path(&d.join("Latin1.md")));
        assert!(v.files.contains("Latin1.md") && !v.notes.contains_key("Latin1.md"));
        let _ = fs::remove_dir_all(&d);
    }

    /// An attachment resolves by bare name as soon as it's added, and still after the watcher
    /// reports it.
    #[test]
    fn added_files_resolve_at_once() {
        let d = dir("attach");
        let mut v = Vault::open(d.clone()).unwrap();
        fs::create_dir_all(d.join("img")).unwrap();
        fs::write(d.join("img/pic.png"), "x").unwrap();
        v.add_file("img/pic.png");
        assert_eq!(v.resolve_file("pic.png", "Note.md").as_deref(), Some("img/pic.png"));
        v.reload_path(&d.join("img/pic.png"));
        assert_eq!(v.resolve_file("pic.png", "Note.md").as_deref(), Some("img/pic.png"));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unclosed_frontmatter_is_not_frontmatter() {
        let (l, t) = extract_links_and_tags("---\nSee [[A]] #tag\n");
        assert_eq!((l, t), (vec!["A".to_string()], vec!["tag".to_string()]));
        let (l, _) = extract_links_and_tags("---\nup: [[A]]\n---\n[[B]]");
        assert_eq!(l, vec!["B"]);
    }

    #[test]
    fn rescan_catches_up() {
        let d = dir("rescan");
        fs::write(d.join("A.md"), "[[B]]").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        assert!(!v.rescan().unwrap());
        fs::write(d.join("B.md"), "b").unwrap();
        let rev = v.revision;
        assert!(v.rescan().unwrap());
        assert!(v.revision > rev);
        assert_eq!(v.backlinks("B.md"), ["A.md"]);
        let _ = fs::remove_dir_all(&d);
    }

    /// A folder deleted outside the app is reported alone; its notes go with it, even when its
    /// name ends in `.md` like a note's.
    #[test]
    fn deleted_folders_take_their_notes() {
        let d = dir("deleted-folders");
        for f in ["plain", "looks.md"] {
            fs::create_dir_all(d.join(f)).unwrap();
            fs::write(d.join(f).join("N.md"), "[[Other]]").unwrap();
        }
        let mut v = Vault::open(d.clone()).unwrap();
        for f in ["plain", "looks.md"] {
            assert!(v.has(&format!("{f}/N.md")));
            fs::remove_dir_all(d.join(f)).unwrap();
            assert!(v.reload_path(&d.join(f)), "{f}");
            assert!(!v.has(&format!("{f}/N.md")) && !v.folders.contains(f), "{f}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// A folder renamed or moved in outside the app is reported alone, without its contents
    /// (that is what the watcher sends): its notes are read anyway, subfolders included.
    #[test]
    fn folders_moved_outside_keep_their_notes() {
        let d = dir("folder-move");
        let outside = d.with_extension("outside");
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(d.join("a/sub")).unwrap();
        fs::write(d.join("a/N.md"), "x").unwrap();
        fs::write(d.join("a/sub/S.md"), "[[N]]").unwrap();
        fs::create_dir_all(outside.join(".hidden")).unwrap();
        fs::write(outside.join("M.md"), "[[S]]").unwrap();
        fs::write(outside.join(".hidden/H.md"), "h").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        let root = v.root.clone();

        fs::rename(root.join("a"), root.join("b")).unwrap();
        assert!(v.reload_paths(&[root.join("a"), root.join("b")]));
        assert_eq!(v.notes.keys().collect::<Vec<_>>(), ["b/N.md", "b/sub/S.md"]);
        assert!(v.folders.contains("b/sub") && !v.folders.contains("a"));
        assert_eq!(v.backlinks("b/N.md"), ["b/sub/S.md"]);

        fs::rename(&outside, root.join("c")).unwrap();
        assert!(v.reload_paths(&[root.join("c")]));
        assert!(v.notes.contains_key("c/M.md") && !v.notes.contains_key("c/.hidden/H.md"));
        assert_eq!(v.backlinks("b/sub/S.md"), ["c/M.md"]);
        let _ = fs::remove_dir_all(&d);
    }

    /// Saving a private note never leaves its text in a file others can read.
    #[cfg(unix)]
    #[test]
    fn temp_file_starts_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("perm");
        let f = d.join("P.md");
        fs::write(&f, "secret").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&f, b"new secret").unwrap();
        assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod file_move_tests {
    use super::*;

    fn vault(name: &str, files: &[(&str, &str)]) -> (Vault, PathBuf) {
        let dir = std::env::temp_dir().join(format!("musubi-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for (rel, text) in files {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        (Vault::open(dir.clone()).unwrap(), dir)
    }

    fn text(v: &Vault, rel: &str) -> String {
        let disk = fs::read_to_string(v.abs(rel)).unwrap();
        assert_eq!(disk, v.notes[rel].content, "{rel}: memory and disk agree");
        disk
    }

    /// Reference definitions (`[p]: path`) follow a move like inline links, and a `#` in a new
    /// name is escaped, as it would otherwise start a heading.
    #[test]
    fn moves_fix_reference_definitions_and_escape_hashes() {
        let (mut v, dir) = vault(
            "refdefs",
            &[("att/pic.png", "x"), ("N.md", "y"), ("A.md", "![a][p] [n][m]\n\n[p]: att/pic.png \"t\"\n[m]: <N.md#Top>\n[^1]: att/pic.png\n")],
        );
        v.rename_file("att/pic.png", "att/pic#2.png").unwrap();
        v.rename_note("N.md", "sub/N 2.md").unwrap();
        let text = text(&v, "A.md");
        assert_eq!(text, "![a][p] [n][m]\n\n[p]: att/pic%232.png \"t\"\n[m]: <sub/N%202.md#Top>\n[^1]: att/pic.png\n");
        assert_eq!(v.resolve_md_file("att/pic%232.png#x", "A.md").as_deref(), Some("att/pic#2.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn renaming_a_file_rewrites_its_links() {
        let (mut v, dir) = vault(
            "rename",
            &[
                ("att/pic.png", "x"),
                ("att/other.png", "y"),
                ("n/A.md", "![[pic.png|300]] [[att/pic.png]] ![a](../att/pic.png \"t\") ![b](<../att/pic.png>) `![[pic.png]]` ![[att/other.png]]"),
            ],
        );
        let touched = v.rename_file("att/pic.png", "att/My pic.png").unwrap().touched;
        assert_eq!(touched, vec!["n/A.md"]);
        assert_eq!(
            text(&v, "n/A.md"),
            "![[My pic.png|300]] [[My pic.png]] ![a](../att/My%20pic.png \"t\") ![b](<../att/My%20pic.png>) `![[pic.png]]` ![[att/other.png]]"
        );
        assert!(v.files.contains("att/My pic.png") && !v.files.contains("att/pic.png"));
        assert_eq!(v.resolve_file("My pic.png", "n/A.md").as_deref(), Some("att/My pic.png"));
        // Into another folder, where a file with the same name already is elsewhere: the link
        // names the path.
        fs::create_dir_all(dir.join("b")).unwrap();
        fs::write(dir.join("other.png"), "z").unwrap();
        v.reload_path(&dir.join("other.png"));
        v.rename_file("att/other.png", "b/other.png").unwrap();
        assert!(text(&v, "n/A.md").ends_with("![[b/other.png]]"));
        assert!(v.rename_file("b/other.png", "other.png").is_err(), "taken");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn moving_notes_and_folders_keeps_file_links() {
        let (mut v, dir) = vault("move", &[("img/p.png", "x"), ("a/N.md", "![](../img/p.png) ![[img/p.png]]"), ("M.md", "![](img/p.png)")]);
        // A note moving changes what its relative links mean.
        v.rename_note("a/N.md", "a/b/N.md").unwrap();
        assert_eq!(text(&v, "a/b/N.md"), "![](../../img/p.png) ![[img/p.png]]");
        // A folder moving takes its files along.
        let touched = v.rename_folder("img", "media").unwrap().touched;
        assert_eq!(touched.len(), 2);
        assert_eq!(text(&v, "a/b/N.md"), "![](../../media/p.png) ![[p.png]]");
        assert_eq!(text(&v, "M.md"), "![](media/p.png)");
        assert_eq!(v.resolve_file("p.png", "M.md").as_deref(), Some("media/p.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Renames and new folders stay inside the vault, and don't replace a broken link.
    #[test]
    fn renames_stay_inside_the_vault() {
        let (mut v, dir) = vault("escape", &[("A.md", "a"), ("f/B.md", "b")]);
        for to in ["../A.md", "f/../../A.md", "/tmp/A.md"] {
            assert_eq!(v.rename_note("A.md", to).unwrap_err().kind(), std::io::ErrorKind::InvalidInput, "{to}");
        }
        assert_eq!(v.rename_folder("f", "../f").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(v.rename_folder("f", "").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(v.create_folder("../out").unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
        assert!(!dir.parent().unwrap().join("out").exists());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("nowhere"), dir.join("C.md")).unwrap();
            assert_eq!(v.rename_note("A.md", "C.md").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
            assert!(dir.join("A.md").exists());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// A linked folder's notes are read on opening, and a change event about the folder sees
    /// it the same way, as a folder.
    #[cfg(unix)]
    #[test]
    fn linked_folders_are_folders() {
        let (mut v, dir) = vault("linked", &[("A.md", "[[Shared]]")]);
        let other = dir.with_extension("other");
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("Shared.md"), "#t").unwrap();
        std::os::unix::fs::symlink(&other, dir.join("ext")).unwrap();
        let mut v2 = Vault::open(dir.clone()).unwrap();
        assert!(v2.folders.contains("ext") && !v2.files.contains("ext"));
        assert_eq!(v2.backlinks("ext/Shared.md"), ["A.md"]);
        assert!(!v2.reload_path(&dir.join("ext")), "already known as a folder");
        assert!(v.reload_path(&dir.join("ext")));
        assert!(v.folders.contains("ext"));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn inline_frontmatter_tags_are_checked_like_listed_ones() {
        let (_, t) = extract_links_and_tags("---\ntags: [ok, no!, \"also-ok\"]\n---\n");
        assert_eq!(t, vec!["also-ok", "ok"]);
    }

    #[test]
    fn markdown_link_scanning() {
        let mut found = Vec::new();
        scan_md_links("[a](x.png) [w](https://e.com) [h](#top) `[c](no.png)` [p](f(1).png) [m](mailto:a@b)\n```\n[f](no.png)\n```\n", |at, d| {
            found.push((at, d.to_string()))
        });
        assert_eq!(found, vec![(4, "x.png".to_string()), (58, "f(1).png".to_string())]);
        // Reference definitions, but not footnotes, web links, or definitions in code.
        let mut found = Vec::new();
        let src = "[p]: a.png \"t\"\n   [q]:<b c.png>\n[^1]: no.png\n[w]: https://e.com\n    [i]: no.png\n```\n[f]: no.png\n```\n[r]:\n";
        scan_md_links(src, |at, d| found.push((at, d.to_string())));
        assert_eq!(found, vec![(5, "a.png".to_string()), (23, "b c.png".to_string())]);
        assert_eq!(relative_path("a/b", "a/c/x.png"), "../c/x.png");
        assert_eq!(relative_path("", "x.png"), "x.png");
    }

    /// Attachments copied in at once are indexed once, at the end of the batch, and all resolve
    /// afterwards, by name and by a path written in another case.
    #[test]
    fn attachments_added_in_a_batch_resolve() {
        let (mut v, dir) = vault("batch-files", &[("N.md", "x")]);
        fs::create_dir_all(dir.join("img")).unwrap();
        let paths: Vec<PathBuf> = (0..50)
            .map(|i| {
                let p = dir.join(format!("img/Pic {i}.png"));
                fs::write(&p, b"png").unwrap();
                p
            })
            .collect();
        assert!(v.reload_paths(&paths));
        assert!(!v.file_index_pending);
        assert_eq!(v.resolve_file("Pic 49.png", "N.md").as_deref(), Some("img/Pic 49.png"));
        assert_eq!(v.resolve_file("IMG/pic 7.PNG", "N.md").as_deref(), Some("img/Pic 7.png"));
        assert_eq!(v.resolve_file("img/none.png", "N.md"), None);
        let _ = fs::remove_dir_all(&dir);
    }

    /// A rename never replaces a file that is already at the new name, and the move itself
    /// (`rename_new`) works where nothing is there.
    #[test]
    fn renames_never_replace() {
        let (mut v, dir) = vault("no-replace", &[("A.md", "a"), ("B.md", "b")]);
        assert!(v.rename_note("A.md", "B.md").is_err());
        assert_eq!(fs::read_to_string(dir.join("B.md")).unwrap(), "b");
        rename_new(&dir.join("A.md"), &dir.join("C.md")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("C.md")).unwrap(), "a");
        assert!(!dir.join("A.md").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file moving in under a name other links use, closer to them than the file they
    /// open, doesn't take those links over: they are rewritten to keep opening theirs.
    #[test]
    fn a_file_moving_in_does_not_steal_links() {
        let (mut v, dir) = vault("steal", &[("E.md", "![[p.png]]\n"), ("f/g/p.png", "x"), ("g/q.pdf", "x")]);
        assert_eq!(v.resolve_file("p.png", "E.md").as_deref(), Some("f/g/p.png"));
        v.rename_file("g/q.pdf", "f/p.png").unwrap();
        assert_eq!(text(&v, "E.md"), "![[f/g/p.png]]\n");
        assert_eq!(v.resolve_file("f/g/p.png", "E.md").as_deref(), Some("f/g/p.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// A note moving next to a file named like the one at the root it links to keeps linking
    /// to that one: a bare name, or `/p.png` (read from the note's folder first), would open
    /// the file beside it, so the link takes the way up there.
    #[test]
    fn a_link_to_the_root_keeps_its_file() {
        let (mut v, dir) = vault("root-file", &[("f/A.md", "![[p.png]]\n"), ("p.png", "x"), ("f/g/p.png", "x")]);
        v.rename_note("f/A.md", "f/g/D.md").unwrap();
        assert_eq!(text(&v, "f/g/D.md"), "![[../../p.png]]\n");
        assert_eq!(v.resolve_file("../../p.png", "f/g/D.md").as_deref(), Some("p.png"));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Of two notes whose paths differ only in case (on a drive that tells them apart), a path
    /// link opens the same one however they were found, and the other once that one goes.
    #[test]
    #[cfg(target_os = "linux")]
    fn paths_that_differ_in_case_resolve_the_same_way() {
        let (mut v, dir) = vault("case", &[("f/a.md", "")]);
        v.create_note("f/A.md", "").unwrap();
        // A path written as one of them opens that one; in another case, the first in order.
        for (link, want) in [("f/a", "f/a.md"), ("f/A", "f/A.md"), ("F/a", "f/A.md")] {
            assert_eq!(v.resolve(link).as_deref(), Some(want), "{link}");
            assert_eq!(Vault::open(dir.clone()).unwrap().resolve(link).as_deref(), Some(want), "{link}, read fresh");
        }
        fs::remove_file(dir.join("f/A.md")).unwrap();
        v.reload_path(&dir.join("f/A.md"));
        assert_eq!(v.resolve("f/A").as_deref(), Some("f/a.md"));
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod review_fix_tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("musubi-fix-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Names the vault would hide are refused, so nothing made in the app vanishes from it.
    #[test]
    fn hidden_names_are_refused() {
        let d = dir("hidden");
        fs::write(d.join("A.md"), "a").unwrap();
        fs::create_dir_all(d.join("F")).unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        assert!(v.create_note(".x.md", "").is_err());
        assert!(v.create_note("F/.x.md", "").is_err());
        assert!(v.create_folder(".git2").is_err());
        assert!(v.rename_note("A.md", ".A.md").is_err());
        assert!(v.rename_folder("F", ".F").is_err());
        assert!(d.join("A.md").exists() && d.join("F").is_dir());
        assert!(!d.join(".x.md").exists() && !d.join(".A.md").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// Only a change of case to the same entry is let through: another file, or a hard link to
    /// the same one under another name, is taken.
    #[test]
    fn taken_allows_only_a_change_of_case() {
        let d = dir("taken");
        fs::write(d.join("a.md"), "a").unwrap();
        fs::write(d.join("b.md"), "b").unwrap();
        assert!(!taken(&d.join("a.md"), &d.join("a.md")));
        assert!(!taken(&d.join("a.md"), &d.join("c.md")));
        assert!(taken(&d.join("a.md"), &d.join("b.md")));
        #[cfg(unix)]
        {
            fs::hard_link(d.join("a.md"), d.join("h.md")).unwrap();
            assert!(taken(&d.join("a.md"), &d.join("h.md")));
        }
        assert!(name_on_disk(&d.join("a.md")));
        assert!(!name_on_disk(&d.join("zz.md")));
        let _ = fs::remove_dir_all(&d);
    }

    /// A rename rewrites links from the text on disk, so a change made outside the app that
    /// the watcher hasn't reported yet is kept.
    #[test]
    fn rename_keeps_unreported_outside_edits() {
        let d = dir("unreported");
        fs::write(d.join("A.md"), "a").unwrap();
        fs::write(d.join("B.md"), "see [[A]]\n").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        fs::write(d.join("B.md"), "see [[A]]\nadded outside\n").unwrap();
        let touched = v.rename_note("A.md", "C.md").unwrap().touched;
        assert_eq!(touched, ["B.md"]);
        assert_eq!(fs::read_to_string(d.join("B.md")).unwrap(), "see [[C]]\nadded outside\n");
        assert_eq!(v.notes["B.md"].content, "see [[C]]\nadded outside\n");
        let _ = fs::remove_dir_all(&d);
    }

    /// A full read finished after the app wrote a file: the write isn't undone by the older
    /// read, and real changes still come through.
    #[test]
    fn catch_up_never_goes_back_in_time() {
        let d = dir("catchup");
        fs::write(d.join("A.md"), "old").unwrap();
        fs::write(d.join("Gone.md"), "g").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        let fresh = Vault::open(d.clone()).unwrap();
        v.write("A.md", "new").unwrap();
        assert!(!v.catch_up(fresh));
        assert_eq!(v.notes["A.md"].content, "new");

        fs::remove_file(d.join("Gone.md")).unwrap();
        fs::create_dir_all(d.join("F")).unwrap();
        fs::write(d.join("F/B.md"), "[[A]]").unwrap();
        let fresh = Vault::open(d.clone()).unwrap();
        assert!(v.catch_up(fresh));
        assert!(!v.notes.contains_key("Gone.md"));
        assert!(v.folders.contains("F"));
        assert_eq!(v.backlinks("A.md"), ["F/B.md"]);
        let _ = fs::remove_dir_all(&d);
    }

    /// A note that can't be read is listed as a plain file and reported, not dropped.
    #[cfg(unix)]
    #[test]
    fn unreadable_notes_stay_listed() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("unreadable");
        fs::write(d.join("Locked.md"), "x").unwrap();
        fs::set_permissions(d.join("Locked.md"), fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads anything: nothing to test.
        if fs::read(d.join("Locked.md")).is_ok() {
            let _ = fs::remove_dir_all(&d);
            return;
        }
        let v = Vault::open(d.clone()).unwrap();
        assert!(v.files.contains("Locked.md") && !v.notes.contains_key("Locked.md"));
        assert_eq!(v.unreadable, ["Locked.md"]);
        fs::set_permissions(d.join("Locked.md"), fs::Permissions::from_mode(0o644)).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// Deleting the vault itself, or a path that leaves it, is refused and trashes nothing.
    #[test]
    fn delete_refuses_the_vault_and_paths_outside_it() {
        let d = dir("delete-root");
        fs::create_dir_all(d.join("v")).unwrap();
        fs::write(d.join("v/A.md"), "a").unwrap();
        fs::write(d.join("outside.md"), "o").unwrap();
        let mut v = Vault::open(d.join("v")).unwrap();
        for rel in ["", ".", "..", "../outside.md", "/", "x/.."] {
            assert!(v.delete(rel).is_err(), "deleting {rel:?} was allowed");
        }
        assert!(d.join("v/A.md").exists() && d.join("outside.md").exists());
        assert!(v.has("A.md"));
        let _ = fs::remove_dir_all(&d);
    }

    /// Renaming something that isn't a note fails before anything moves, instead of moving it
    /// and then finding no note to update.
    #[test]
    fn renaming_a_missing_note_moves_nothing() {
        let d = dir("rename-missing");
        fs::write(d.join("A.md"), "a").unwrap();
        let mut v = Vault::open(d.clone()).unwrap();
        // On disk, but not (yet) known to the vault as a note.
        fs::write(d.join("B.md"), "b").unwrap();
        let e = v.rename_note("B.md", "C.md").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        assert!(d.join("B.md").exists() && !d.join("C.md").exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A long line of unclosed `[[` is scanned in linear time, and still finds the links that
    /// do close before it.
    #[test]
    fn unclosed_wikilinks_scan_quickly() {
        let text = format!("[[A]] {}\n[[B]]", "[[".repeat(200_000));
        let t = std::time::Instant::now();
        let (links, _) = extract_links_and_tags(&text);
        assert_eq!(links, vec!["A".to_string(), "B".to_string()]);
        assert!(t.elapsed() < std::time::Duration::from_secs(1), "took {:?}", t.elapsed());
    }
}
