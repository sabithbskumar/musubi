//! Deleting moves files to the trash instead of removing them, so a wrong click can be undone
//! from the file manager. On Linux and the BSDs this is the freedesktop.org trash that file
//! managers share: the home one, or for a vault on another drive, that drive's own
//! (`.Trash-<uid>` at its top). Elsewhere, or when neither can be used, it is the vault's own
//! `.trash` folder (hidden from the file tree).

use std::fs;
use std::io;
use std::path::Path;
#[cfg(all(unix, not(target_os = "macos")))]
use std::path::PathBuf;

/// Where a deleted file went.
#[derive(Debug, PartialEq, Eq)]
pub enum Trashed {
    /// The freedesktop.org trash (Linux and the BSDs only).
    #[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
    System,
    Vault,
}

pub fn trash(abs: &Path, vault_root: &Path) -> io::Result<Trashed> {
    // `symlink_metadata`: a broken link doesn't "exist", but it can still be trashed.
    if fs::symlink_metadata(abs).is_err() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "file not found"));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = system_trash_dir();
        if let Some(dir) = &home
            && system_trash(abs, dir).is_ok()
        {
            return Ok(Trashed::System);
        }
        // A file can't move to another drive's trash: its own drive's is used instead.
        if let Some(dir) = drive_trash_dir(abs, home.as_deref())
            && system_trash(abs, &dir).is_ok()
        {
            return Ok(Trashed::System);
        }
    }
    vault_trash(abs, vault_root)?;
    Ok(Trashed::Vault)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_trash_dir() -> Option<PathBuf> {
    // Tests never fill the user's own trash.
    #[cfg(test)]
    let data = Some(crate::test_dir("data"));
    #[cfg(not(test))]
    let data =
        std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| dirs::home_dir().map(|h| h.join(".local/share")));
    Some(data?.join("Trash"))
}

/// The trash of the drive `abs` is on, when that isn't the home trash's drive (`home`): as the
/// freedesktop.org spec says, `$top/.Trash/$uid` when the drive has a shared `.Trash` folder
/// set up for it, else `$top/.Trash-$uid`, made if it isn't there. None if neither can be used.
#[cfg(all(unix, not(target_os = "macos")))]
fn drive_trash_dir(abs: &Path, home: Option<&Path>) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let dev = fs::symlink_metadata(abs).ok()?.dev();
    // The home trash's drive: that of the nearest folder of it there is (it may not exist yet).
    if home.and_then(|h| h.ancestors().find_map(|a| fs::metadata(a).ok())).is_some_and(|m| m.dev() == dev) {
        return None;
    }
    // SAFETY: getuid has no preconditions and can't fail.
    let uid = unsafe { libc::getuid() };
    drive_trash_in(&drive_top(abs, dev)?, uid)
}

/// The top folder of the drive `abs` is on (`dev`): its highest folder on the same drive.
#[cfg(all(unix, not(target_os = "macos")))]
fn drive_top(abs: &Path, dev: u64) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let mut top = abs.parent()?.canonicalize().ok()?;
    if fs::metadata(&top).ok()?.dev() != dev {
        return None;
    }
    while let Some(up) = top.parent()
        && fs::metadata(up).is_ok_and(|m| m.dev() == dev)
    {
        top = up.to_path_buf();
    }
    Some(top)
}

/// The trash for user `uid` at the top of a drive (see `drive_trash_dir`). Only a real folder
/// of the user's counts, not a link or someone else's: they could read what is trashed.
#[cfg(all(unix, not(target_os = "macos")))]
fn drive_trash_in(top: &Path, uid: u32) -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let own = |dir: &Path| fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir() && m.uid() == uid);
    let make = |dir: &Path| {
        let _ = fs::DirBuilder::new().mode(0o700).create(dir);
        own(dir).then(|| dir.to_path_buf())
    };
    // A shared `.Trash` must be a real folder with the sticky bit, so users can't remove each
    // other's trash.
    let shared = top.join(".Trash");
    if fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0)
        && let Some(dir) = make(&shared.join(uid.to_string()))
    {
        return Some(dir);
    }
    make(&top.join(format!(".Trash-{uid}")))
}

/// freedesktop.org Trash spec: write `info/<name>.trashinfo` first (it claims the name), then move
/// the file to `files/<name>`.
#[cfg(all(unix, not(target_os = "macos")))]
fn system_trash(abs: &Path, dir: &Path) -> io::Result<()> {
    use std::io::Write;
    let (files, info) = (dir.join("files"), dir.join("info"));
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&info)?;
    let base = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let (stem, ext) = split_ext(&base);
    for n in 0..1000 {
        let name = if n == 0 { base.clone() } else { format!("{stem} {n}{ext}") };
        let info_path = info.join(format!("{name}.trashinfo"));
        let mut f = match fs::OpenOptions::new().write(true).create_new(true).open(&info_path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        if fs::symlink_metadata(files.join(&name)).is_ok() {
            drop(f);
            let _ = fs::remove_file(&info_path);
            continue;
        }
        let date = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
        let path = original_path(abs);
        // An info file that couldn't be written in full mustn't stay behind, naming nothing.
        if let Err(e) = write!(f, "[Trash Info]\nPath={}\nDeletionDate={date}\n", encode_path(&path)) {
            drop(f);
            let _ = fs::remove_file(&info_path);
            return Err(e);
        }
        drop(f);
        // Never replaces a file that took the name since the check above: the next name is
        // tried instead. Fails across drives: the caller then falls back to the vault trash.
        match crate::vault::rename_no_replace(abs, &files.join(&name)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&info_path);
                if e.kind() != io::ErrorKind::AlreadyExists {
                    return Err(e);
                }
            }
        }
    }
    Err(io::Error::other("trash is full of files with this name"))
}

fn vault_trash(abs: &Path, root: &Path) -> io::Result<()> {
    let dir = root.join(".trash");
    fs::create_dir_all(&dir)?;
    let base = abs.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    let (stem, ext) = split_ext(&base);
    // No check first: a file that took the name since would be replaced by a plain rename.
    for n in 0.. {
        let dest = if n == 0 { dir.join(&base) } else { dir.join(format!("{stem} {n}{ext}")) };
        match crate::vault::rename_no_replace(abs, &dest) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            r => return r,
        }
    }
    unreachable!()
}

/// The absolute path to record as where a trashed item was. Only the folder is resolved: for a
/// link, that is where the link itself lives, which is what moves to the trash and where
/// Restore must put it back (resolving the whole path would name the link's target).
#[cfg(all(unix, not(target_os = "macos")))]
fn original_path(abs: &Path) -> PathBuf {
    match (abs.parent().and_then(|p| p.canonicalize().ok()), abs.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => abs.to_path_buf(),
    }
}

fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Percent-encode a path for `.trashinfo`, keeping `/` and unreserved characters.
#[cfg(all(unix, not(target_os = "macos")))]
fn encode_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_the_vault_trash_and_keeps_both_copies() {
        let root = std::env::temp_dir().join(format!("rn-trash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        for _ in 0..2 {
            fs::write(root.join("a.md"), "x").unwrap();
            vault_trash(&root.join("a.md"), &root).unwrap();
        }
        assert!(!root.join("a.md").exists());
        assert!(root.join(".trash/a.md").exists() && root.join(".trash/a 1.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn system_trash_writes_info_then_moves() {
        let root = std::env::temp_dir().join(format!("rn-systrash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("v/sub dir")).unwrap();
        fs::write(root.join("v/sub dir/n ö.md"), "x").unwrap();
        system_trash(&root.join("v/sub dir/n ö.md"), &root.join("Trash")).unwrap();
        let info = fs::read_to_string(root.join("Trash/info/n ö.md.trashinfo")).unwrap();
        assert!(info.contains("sub%20dir/n%20%C3%B6.md"), "{info}");
        assert!(root.join("Trash/files/n ö.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// A drive's trash: the user's own folder, made private, or under a shared sticky `.Trash`;
    /// never a link put in its place. (`top` stands in for the drive's top folder.)
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn drive_trash_is_the_users_own() {
        use std::os::unix::fs::PermissionsExt;
        // SAFETY: getuid has no preconditions and can't fail.
        let uid = unsafe { libc::getuid() };
        let top = std::env::temp_dir().join(format!("rn-drivetrash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&top);
        fs::create_dir_all(top.join("elsewhere")).unwrap();
        let own = top.join(format!(".Trash-{uid}"));
        assert_eq!(drive_trash_in(&top, uid), Some(own.clone()));
        assert_eq!(fs::metadata(&own).unwrap().permissions().mode() & 0o777, 0o700);
        // A folder of another user's isn't used (the test can't make one, but it can ask for
        // another uid: the folder there is the test's own).
        assert_eq!(drive_trash_in(&top, uid + 1), None);
        // Nor a link in place of the folder.
        fs::remove_dir(&own).unwrap();
        std::os::unix::fs::symlink(top.join("elsewhere"), &own).unwrap();
        assert_eq!(drive_trash_in(&top, uid), None);
        fs::remove_file(&own).unwrap();
        // A shared `.Trash` only with the sticky bit.
        fs::create_dir(top.join(".Trash")).unwrap();
        assert_eq!(drive_trash_in(&top, uid), Some(own.clone()));
        fs::set_permissions(top.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        assert_eq!(drive_trash_in(&top, uid), Some(top.join(format!(".Trash/{uid}"))));
        // The drive's top folder of a file here: an ancestor on the same drive.
        use std::os::unix::fs::MetadataExt;
        fs::write(top.join("f.md"), "x").unwrap();
        let dev = fs::metadata(top.join("f.md")).unwrap().dev();
        let t = drive_top(&top.join("f.md"), dev).unwrap();
        assert!(top.canonicalize().unwrap().starts_with(&t));
        assert!(t.parent().is_none_or(|p| fs::metadata(p).unwrap().dev() != dev));
        let _ = fs::remove_dir_all(&top);
    }

    /// A link is trashed as itself, and recorded at its own path, even when it is broken.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn links_are_trashed_where_they_are() {
        let root = std::env::temp_dir().join(format!("rn-linktrash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("v")).unwrap();
        fs::write(root.join("target.md"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("target.md"), root.join("v/link.md")).unwrap();
        std::os::unix::fs::symlink(root.join("gone.md"), root.join("v/broken.md")).unwrap();
        trash(&root.join("v/broken.md"), &root.join("v")).unwrap();
        system_trash(&root.join("v/link.md"), &root.join("Trash")).unwrap();
        let info = fs::read_to_string(root.join("Trash/info/link.md.trashinfo")).unwrap();
        assert!(info.contains("/v/link.md\n"), "{info}");
        assert!(root.join("target.md").exists(), "the link's target stays");
        assert!(fs::symlink_metadata(root.join("v/broken.md")).is_err());
        let _ = fs::remove_dir_all(&root);
    }
}
