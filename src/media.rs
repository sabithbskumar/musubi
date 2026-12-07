//! Images and embedded notes for the preview. Images decode on a background thread and become
//! textures when ready; embedded notes are parsed once per vault revision.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};

use egui::{ColorImage, TextureFilter, TextureHandle, TextureOptions};

use crate::markdown::{self, Doc};
use crate::vault::Vault;

/// Bigger images are scaled down to this many pixels on their long side to save memory.
const MAX_SIDE: u32 = 2048;

pub const IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico"];

/// File types the file tree shows besides notes and images, unless it is set to show every file
/// (as Obsidian does). `md` is a note file that couldn't be read as text.
const TREE_EXTS: [&str; 15] = ["pdf", "svg", "md", "mp3", "wav", "m4a", "ogg", "flac", "opus", "mp4", "mov", "mkv", "webm", "ogv", "avi"];

/// Whether the file tree lists this file without "show all file types".
pub fn shows_in_tree(name: &str) -> bool {
    is_image(name) || name.rsplit_once('.').is_some_and(|(_, ext)| TREE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
}

pub fn is_image(target: &str) -> bool {
    let name = target.split(['#', '?']).next().unwrap_or(target);
    name.rsplit_once('.').is_some_and(|(_, ext)| IMAGE_EXTS.contains(&ext.to_ascii_lowercase().as_str()))
}

pub enum Img {
    /// Being read. With the image's size when it was shown before (its texture was let go to
    /// save memory), so the space it takes doesn't change while it is read again.
    Loading(Option<[usize; 2]>),
    /// The texture and the image's real size in pixels (the texture may be smaller).
    Ready(TextureHandle, [usize; 2]),
    Failed(String),
}

/// How many images decode at once. Each can take hundreds of MB before it is scaled down, so a
/// note with many big photos must not decode them all at the same time.
const WORKERS: usize = 3;

/// Textures kept for images not drawn lately are let go past this many bytes (the GPU's copy).
const TEXTURE_BUDGET: usize = 384 << 20;

/// An image to decode, with the request's number and the context to wake when it is done.
type Job = (PathBuf, u64, egui::Context);
type Decoded = (PathBuf, u64, Result<(ColorImage, [usize; 2]), String>);

struct Entry {
    img: Img,
    /// The request this entry waits for or came from: a decode of an older request (the file
    /// changed and was asked for again) is dropped when it arrives.
    request: u64,
    /// The egui pass it was last asked for in, to let go of the ones not on screen first.
    used: u64,
    /// Its texture's size in bytes; 0 until it is ready.
    bytes: usize,
}

pub struct Media {
    images: HashMap<PathBuf, Entry>,
    /// To the decoding threads, started with the first image.
    jobs: Option<Sender<Job>>,
    tx: Sender<Decoded>,
    rx: Receiver<Decoded>,
    requests: u64,
    texture_bytes: usize,
    /// The real size of images whose textures were let go to fit the budget: drawn at that
    /// size while they are read again, and when it comes back the same, nothing moved.
    sizes: HashMap<PathBuf, [usize; 2]>,
    /// Embedded notes, keyed by path and section, parsed at a vault revision.
    docs: HashMap<String, (u64, Rc<Doc>)>,
    /// Goes up whenever an image finishes loading at a size not known before, which can change
    /// how tall things are.
    pub generation: u64,
}

impl Default for Media {
    fn default() -> Self {
        let (tx, rx) = channel();
        Media {
            images: HashMap::new(),
            jobs: None,
            tx,
            rx,
            requests: 0,
            texture_bytes: 0,
            sizes: HashMap::new(),
            docs: HashMap::new(),
            generation: 0,
        }
    }
}

impl Media {
    /// Turns finished decodes into textures, and lets go of textures over the budget. Call
    /// once per frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((path, request, res)) = self.rx.try_recv() {
            let Some(entry) = self.images.get_mut(&path).filter(|e| e.request == request) else { continue };
            let known = matches!(entry.img, Img::Loading(Some(s)) if matches!(&res, Ok((_, size)) if *size == s));
            entry.img = match res {
                Ok((pixels, size)) => {
                    entry.bytes = pixels.pixels().len() * 4;
                    self.texture_bytes += entry.bytes;
                    let opts = TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));
                    Img::Ready(ctx.load_texture(path.to_string_lossy(), pixels, opts), size)
                }
                Err(e) => Img::Failed(e),
            };
            // Read again at the size it had: everything laid out around it still fits, and the
            // preview's remembered block heights stay good (they are dropped when this changes,
            // which would draw every block, and ask for every image, at once).
            if !known {
                self.generation += 1;
            }
        }
        self.trim(ctx.cumulative_pass_nr(), TEXTURE_BUDGET);
    }

    /// Lets go of the least recently drawn textures until they fit the budget. Ones drawn in
    /// this pass or the one before stay, so what is on screen never flickers out.
    fn trim(&mut self, pass: u64, budget: usize) {
        if self.texture_bytes <= budget {
            return;
        }
        let mut old: Vec<(u64, PathBuf)> =
            self.images.iter().filter(|(_, e)| e.bytes > 0 && e.used + 1 < pass).map(|(p, e)| (e.used, p.clone())).collect();
        old.sort_unstable();
        for (_, p) in old {
            if self.texture_bytes <= budget {
                break;
            }
            if let Some(Entry { img: Img::Ready(_, size), bytes, .. }) = self.images.remove(&p) {
                self.texture_bytes -= bytes;
                self.sizes.insert(p, size);
            }
        }
    }

    pub fn image(&mut self, ctx: &egui::Context, path: &Path) -> &Img {
        let pass = ctx.cumulative_pass_nr();
        if !self.images.contains_key(path) {
            self.requests += 1;
            let request = self.requests;
            let size = self.sizes.remove(path);
            self.images.insert(path.to_path_buf(), Entry { img: Img::Loading(size), request, used: pass, bytes: 0 });
            let _ = self.jobs().send((path.to_path_buf(), request, ctx.clone()));
        }
        let entry = self.images.get_mut(path).expect("just inserted");
        entry.used = pass;
        &entry.img
    }

    /// The queue to the decoding threads, starting them the first time. They stop when this
    /// `Media` is dropped (the queue closes).
    fn jobs(&mut self) -> &Sender<Job> {
        self.jobs.get_or_insert_with(|| {
            let (jobs, queue) = channel::<Job>();
            let queue = std::sync::Arc::new(std::sync::Mutex::new(queue));
            for _ in 0..WORKERS {
                let (queue, tx) = (queue.clone(), self.tx.clone());
                std::thread::spawn(move || {
                    loop {
                        // The lock is held only while waiting for a job, not while decoding.
                        let job = match queue.lock() {
                            Ok(q) => q.recv(),
                            Err(_) => return,
                        };
                        let Ok((path, request, ctx)) = job else { return };
                        let res = decode(&path);
                        if tx.send((path, request, res)).is_err() {
                            return;
                        }
                        ctx.request_repaint();
                    }
                });
            }
            jobs
        })
    }

    /// Drops a cached image so the next frame reads the file again (it may have changed, so its
    /// old size isn't kept either).
    pub fn forget(&mut self, path: &Path) {
        if let Some(e) = self.images.remove(path) {
            self.texture_bytes -= e.bytes;
        }
        self.sizes.remove(path);
    }

    pub fn clear(&mut self) {
        self.images.clear();
        self.sizes.clear();
        self.texture_bytes = 0;
        self.docs.clear();
    }

    /// The parsed note, or only its `#heading` section or `#^block`, if one is named.
    pub fn doc(&mut self, vault: &Vault, rel: &str, section: Option<&str>) -> Rc<Doc> {
        let key = format!("{rel}#{}", section.unwrap_or(""));
        if let Some((rev, doc)) = self.docs.get(&key)
            && *rev == vault.revision
        {
            return doc.clone();
        }
        let src = vault.notes.get(rel).map(|n| n.content.as_str()).unwrap_or("");
        let part = match section {
            Some(s) => section_of(src, s).unwrap_or(""),
            None => src,
        };
        let doc = Rc::new(markdown::parse(part));
        self.docs.insert(key, (vault.revision, doc.clone()));
        doc
    }
}

fn decode(path: &Path) -> Result<(ColorImage, [usize; 2]), String> {
    let img = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?;
    let size = [img.width() as usize, img.height() as usize];
    let img = if img.width().max(img.height()) > MAX_SIDE { img.thumbnail(MAX_SIDE, MAX_SIDE) } else { img };
    let rgba = img.to_rgba8();
    let pixels = ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
    Ok((pixels, size))
}

/// The text under heading `name` up to the next heading of the same or a higher level, or for
/// `^id`, the paragraph or list item marked with that block id.
pub fn section_of<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let name = name.trim();
    let mut offsets = Vec::new();
    let mut pos = 0;
    for line in src.split_inclusive('\n') {
        offsets.push((pos, line));
        pos += line.len();
    }
    if let Some(id) = name.strip_prefix('^') {
        let marker = format!("^{id}");
        let i = offsets.iter().position(|(_, l)| l.trim_end().ends_with(&marker))?;
        // Back up to the start of the paragraph, or stay on the line for a list item.
        let mut first = i;
        let is_item = |l: &str| {
            let t = l.trim_start();
            t.starts_with("- ")
                || t.starts_with("* ")
                || t.starts_with("+ ")
                || t.split_once(". ").is_some_and(|(n, _)| n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty())
        };
        if !is_item(offsets[i].1) {
            while first > 0 && !offsets[first - 1].1.trim().is_empty() && !is_item(offsets[first - 1].1) {
                first -= 1;
            }
        }
        let (start, _) = offsets[first];
        let (last, line) = offsets[i];
        let text = &src[start..last + line.trim_end().len()];
        return Some(text.strip_suffix(&marker).unwrap_or(text).trim_end());
    }
    let heading_level = |l: &str| {
        let t = l.trim_start();
        let n = t.bytes().take_while(|b| *b == b'#').count();
        (n > 0 && n <= 6 && t[n..].starts_with([' ', '\n', '\r'])).then_some(n)
    };
    let mut fence = crate::markdown::Fence::default();
    let mut found: Option<(usize, usize)> = None;
    for (off, line) in &offsets {
        let t = line.trim_start();
        if fence.line(t) || fence.inside() {
            continue;
        }
        let Some(level) = heading_level(line) else { continue };
        match found {
            None => {
                let text = t[level..].trim().trim_end_matches('#').trim();
                if text.eq_ignore_ascii_case(name) {
                    found = Some((*off, level));
                }
            }
            Some((start, lvl)) if level <= lvl => return Some(&src[start..*off]),
            _ => {}
        }
    }
    found.map(|(start, _)| &src[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections() {
        let src = "# A\nintro\n## B\nb text\n### C\nc\n## D\nd\n";
        assert_eq!(section_of(src, "b"), Some("## B\nb text\n### C\nc\n"));
        assert_eq!(section_of(src, "D"), Some("## D\nd\n"));
        assert_eq!(section_of(src, "nope"), None);
        let src = "para one\ncontinues ^p1\n\n- item ^i2\n- other\n";
        assert_eq!(section_of(src, "^p1"), Some("para one\ncontinues"));
        assert_eq!(section_of(src, "^i2"), Some("- item"));
    }

    #[test]
    fn image_names() {
        assert!(is_image("a/b/Cat.PNG"));
        assert!(is_image("x.webp"));
        assert!(!is_image("Note"));
        assert!(!is_image("doc.pdf"));
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    /// Many images decode through the few worker threads; a decode for an older request is
    /// dropped; textures not drawn lately go first when over the budget; and one let go comes
    /// back at the size it had.
    #[test]
    fn decodes_queue_and_old_textures_go() {
        let dir = std::env::temp_dir().join(format!("rn-media-pool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let paths: Vec<PathBuf> = (0..12).map(|i| dir.join(format!("{i}.png"))).collect();
        for p in &paths {
            image::RgbaImage::from_pixel(10, 10, image::Rgba([1, 2, 3, 255])).save(p).unwrap();
        }
        let ctx = egui::Context::default();
        let mut media = Media::default();
        let pass = |ctx: &egui::Context, media: &mut Media, paths: &[PathBuf]| {
            ctx.run_pass(egui::RawInput::default(), |ctx| {
                media.poll(ctx);
                for p in paths {
                    media.image(ctx, p);
                }
            })
            .drop_without_applying_deltas();
        };
        for _ in 0..200 {
            pass(&ctx, &mut media, &paths);
            if paths.iter().all(|p| matches!(media.images[p].img, Img::Ready(..))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(paths.iter().all(|p| matches!(media.images[p].img, Img::Ready(_, [10, 10]))));
        assert_eq!(media.texture_bytes, 12 * 10 * 10 * 4);

        // A result for a request that was replaced since is dropped.
        media.forget(&paths[0]);
        pass(&ctx, &mut media, &paths[..1]);
        let request = media.images[&paths[0]].request;
        media.tx.send((paths[0].clone(), request - 1, Err("stale".into()))).unwrap();
        pass(&ctx, &mut media, &[]);
        assert!(!matches!(media.images[&paths[0]].img, Img::Failed(_)));
        // (Its real decode is let in first, so it doesn't land in the middle of what follows.)
        for _ in 0..200 {
            pass(&ctx, &mut media, &paths[..1]);
            if matches!(media.images[&paths[0]].img, Img::Ready(..)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        // Over a budget of 4 textures: only those drawn in the last two passes are kept.
        for _ in 0..3 {
            pass(&ctx, &mut media, &paths[8..]);
        }
        media.trim(ctx.cumulative_pass_nr(), 4 * 10 * 10 * 4);
        assert!(media.texture_bytes <= 4 * 10 * 10 * 4);
        assert!(paths[8..].iter().all(|p| media.images.contains_key(p)));

        // One let go is read again at the size it had: drawn at that size while it loads, and
        // when it is back, nothing laid out around it has to change (no new generation).
        let gone = paths[..8].iter().find(|p| !media.images.contains_key(*p)).expect("some were let go").clone();
        let generation = media.generation;
        pass(&ctx, &mut media, std::slice::from_ref(&gone));
        assert!(matches!(media.images[&gone].img, Img::Loading(Some([10, 10]))));
        for _ in 0..200 {
            pass(&ctx, &mut media, std::slice::from_ref(&gone));
            if matches!(media.images[&gone].img, Img::Ready(..)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(media.images[&gone].img, Img::Ready(_, [10, 10])));
        assert_eq!(media.generation, generation);
        // A file that changed is read as new.
        media.forget(&gone);
        pass(&ctx, &mut media, std::slice::from_ref(&gone));
        assert!(matches!(media.images[&gone].img, Img::Loading(None) | Img::Ready(..)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
