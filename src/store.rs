//! The index on disk, and keeping it equal to the files it describes.

use crate::facts::{FileFacts, Lang, Skip};
use crate::lang::{extract, on_deep_stack};
use crate::walk::{Entry, Listing, stamp_of};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC: &[u8] = concat!("mapout ", env!("MAPOUT_BUILD"), "\n").as_bytes();
const MAX_INDEX: u64 = 512 << 20;
const MAX_BLOB: usize = 8 << 20;
const HASH_LEN: usize = 32;
const MAX_FILE: u64 = 1_000_000;
/// A file changed this close to when it was read may have changed again
/// without its timestamp moving, so its content is compared instead.
pub(crate) const SETTLE_NANOS: i64 = 2_000_000_000;

/// No writer takes this long, so an older temporary file has no owner.
const STALE: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefreshStats {
    pub parsed: usize,
    pub removed: usize,
    pub total: usize,
}

pub fn index_dir(root: &Path) -> PathBuf {
    root.join(".mapout")
}

fn index_file(root: &Path) -> PathBuf {
    index_dir(root).join("index.bin")
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i64)
}

/// Reads the saved index. Anything wrong with it means starting over.
pub fn load(root: &Path) -> Vec<Arc<FileFacts>> {
    load_for(root, false)
}

pub fn load_for(root: &Path, ranking: bool) -> Vec<Arc<FileFacts>> {
    read_index(&index_file(root), ranking).unwrap_or_default()
}

fn open_regular(path: &Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    #[cfg(unix)]
    return open_with(path, libc::O_NOFOLLOW);
    #[cfg(not(unix))]
    open_with(path, 0)
}

/// Opens a file by a path without links in it. A folder on the way can become
/// a link at any moment, so checking the path before or after is not enough.
#[cfg(target_os = "macos")]
fn open_inside(path: &Path, _: &Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    open_with(path, libc::O_NOFOLLOW_ANY)
}

#[cfg(target_os = "linux")]
fn open_inside(path: &Path, root: &Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    use std::os::fd::AsRawFd;
    let (file, meta) = open_regular(path)?;
    // Where the opened file really is. Without /proc, `is_inside` has to do.
    let real = std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()));
    if real.is_ok_and(|real| !real.starts_with(root)) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok((file, meta))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn open_inside(path: &Path, _: &Path) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    open_regular(path)
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn open_with(path: &Path, flags: i32) -> std::io::Result<(std::fs::File, std::fs::Metadata)> {
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(flags | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    Ok((file, meta))
}

/// What makes the index the very file that [`save`] created, so that a copied
/// or planted one never counts. A rename keeps it.
#[cfg(windows)]
fn identity(file: &std::fs::File) -> Option<[u8; 32]> {
    // Not the creation time: Windows hands that on to a replacement.
    let info = winapi_util::file::information(file).ok()?;
    if info.file_index() == 0 {
        return None;
    }
    let mut id = [0; 32];
    id[..8].copy_from_slice(&info.volume_serial_number().to_le_bytes());
    id[8..16].copy_from_slice(&info.file_index().to_le_bytes());
    Some(id)
}

#[cfg(not(windows))]
fn identity(file: &std::fs::File) -> Option<[u8; 32]> {
    let meta = file.metadata().ok()?;
    let created = meta.created().ok()?.duration_since(UNIX_EPOCH).ok()?;
    if created.is_zero() {
        return None;
    }
    let mut id = [0; 32];
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.ino() == 0 || meta.dev() == 0 {
            return None;
        }
        id[..8].copy_from_slice(&meta.dev().to_le_bytes());
        id[8..16].copy_from_slice(&meta.ino().to_le_bytes());
    }
    id[16..].copy_from_slice(&created.as_nanos().to_le_bytes());
    Some(id)
}

fn read_index(path: &Path, ranking: bool) -> Option<Vec<Arc<FileFacts>>> {
    read_cache(path, MAX_INDEX).and_then(|body| decode_index(&body, ranking))
}

pub(crate) fn read_cache(path: &Path, max: u64) -> Option<Vec<u8>> {
    if !path.parent()?.symlink_metadata().ok()?.is_dir() || !path.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let (mut file, meta) = open_regular(path).ok()?;
    if meta.len() > max {
        return None;
    }
    let mut magic = [0; MAGIC.len()];
    let mut id = [0; 32];
    let mut hash = [0; HASH_LEN];
    file.read_exact(&mut magic).ok()?;
    file.read_exact(&mut id).ok()?;
    if magic != MAGIC || identity(&file)? != id {
        return None;
    }
    file.read_exact(&mut hash).ok()?;
    let size = meta
        .len()
        .checked_sub((MAGIC.len() + 32 + HASH_LEN) as u64)?;
    let mut body = Vec::with_capacity(size as usize + 1);
    file.take(size + 1).read_to_end(&mut body).ok()?;
    if body.len() != size as usize || hash_of(&body) != hash {
        return None;
    }
    Some(body)
}

fn decode_index(body: &[u8], ranking: bool) -> Option<Vec<Arc<FileFacts>>> {
    // Decode the sequence count separately, before allocating the table.
    let (count, mut table) = postcard::take_from_bytes::<usize>(body).ok()?;
    if count > 100_000 || count > table.len() / 32 {
        return None;
    }
    let mut lengths = Vec::with_capacity(count);
    for _ in 0..count {
        let (len, rest) = postcard::take_from_bytes::<u32>(table).ok()?;
        if len as usize > MAX_BLOB {
            return None;
        }
        lengths.push(len);
        table = rest;
    }
    let mut parts = Vec::with_capacity(count);
    for len in lengths {
        let (blob, rest) = table.split_at_checked(len as usize)?;
        parts.push(blob);
        table = rest;
    }
    if !table.is_empty() {
        return None;
    }
    let files: Vec<Arc<FileFacts>> = parts
        .into_par_iter()
        .map(|blob| crate::facts::decode(blob, ranking).map(Arc::new))
        .collect::<Option<_>>()?;
    files
        .windows(2)
        .all(|pair| pair[0].path < pair[1].path)
        .then_some(files)
}

fn hash_of(bytes: &[u8]) -> [u8; HASH_LEN] {
    let mut hasher = blake3::Hasher::new();
    // Large indexes are worth several cores.
    if bytes.len() > 1 << 20 {
        bytes
            .par_chunks(1 << 20)
            .map(blake3::hash)
            .collect::<Vec<_>>()
            .iter()
            .for_each(|h| {
                hasher.update(h.as_bytes());
            });
    } else {
        hasher.update(bytes);
    }
    *hasher.finalize().as_bytes()
}

/// Writes the index next to its final place and renames it, so that readers
/// and other writers only ever see a whole file.
pub fn save(root: &Path, files: &[Arc<FileFacts>]) -> Result<()> {
    let blobs: Vec<Vec<u8>> = files
        .par_iter()
        .map(|f| postcard::to_stdvec(f.as_ref()))
        .collect::<Result<_, _>>()?;
    if blobs.len() > 100_000
        || blobs.iter().any(|b| b.len() > MAX_BLOB)
        || blobs.iter().map(|b| b.len() + 5).sum::<usize>() + MAGIC.len() + 80 > MAX_INDEX as usize
    {
        bail!("index too large");
    }
    let lengths: Vec<u32> = blobs.iter().map(|b| b.len() as u32).collect();
    let mut body = postcard::to_stdvec(&lengths)?;
    body.reserve_exact(blobs.iter().map(Vec::len).sum());
    for blob in blobs {
        body.extend_from_slice(&blob);
    }

    save_cache(root, &index_file(root), &body)
}

pub(crate) fn save_cache(root: &Path, target: &Path, body: &[u8]) -> Result<()> {
    let dir = prepare_dir(root)?;
    remove_leftovers(&dir);
    let temporary = dir.join(format!("index.{}.{}.tmp", std::process::id(), now()));
    let mut options = std::fs::File::options();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.write(true).create_new(true).open(&temporary)?;
    let written = (|| {
        let id = identity(&out).ok_or(std::io::ErrorKind::Unsupported)?;
        out.write_all(MAGIC)?;
        out.write_all(&id)?;
        out.write_all(&hash_of(body))?;
        out.write_all(body)
    })();
    drop(out);
    let written = written.and_then(|()| replace_file(&temporary, target));
    if written.is_err() {
        // Best effort: the original error is the one worth reporting.
        let _ = std::fs::remove_file(&temporary);
    }
    written.context("cannot write the index")
}

/// Replaces `to` with `from`, retrying briefly on Windows sharing violations.
fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(not(windows))]
    {
        std::fs::rename(from, to)
    }
    #[cfg(windows)]
    {
        let mut delay = 10;
        for _ in 0..4 {
            match std::fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(err) if matches!(err.raw_os_error(), Some(5 | 32)) => {
                    std::thread::sleep(Duration::from_millis(delay));
                    delay *= 2;
                }
                Err(err) => return Err(err),
            }
        }
        std::fs::rename(from, to)
    }
}

/// Removes what writers that were killed left behind.
fn remove_leftovers(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let is_temporary = name.starts_with("index.") && name.ends_with(".tmp");
        let age = entry.metadata().ok().and_then(|m| m.modified().ok());
        let age = age.and_then(|t| t.elapsed().ok()).unwrap_or_default();
        if is_temporary && age > STALE {
            // Only tidying up, so a failure can wait for the next time.
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Creates `.mapout/`, which ignores itself in git.
fn prepare_dir(root: &Path) -> Result<PathBuf> {
    let dir = index_dir(root);
    match std::fs::symlink_metadata(&dir) {
        Ok(meta) if !meta.is_dir() => bail!("{} is not a directory", dir.display()),
        Ok(_) => {}
        Err(_) => std::fs::create_dir_all(&dir)?,
    }
    let ignore = dir.join(".gitignore");
    if std::fs::symlink_metadata(&ignore).is_err() {
        match std::fs::File::create_new(&ignore) {
            Ok(mut file) => file.write_all(b"*\n")?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(dir)
}

/// Whether the file is still what was read, going by its metadata alone.
fn is_current(facts: &FileFacts, entry: &Entry) -> bool {
    // Failing to open a file leaves no trace in its metadata when it ends.
    facts.skipped != Some(Skip::Unreadable)
        && facts.stamp == entry.stamp
        && facts.read_at.saturating_sub(facts.stamp.ctime) > SETTLE_NANOS
}

/// Brings `files` in line with what is on disk now. The flag says whether the
/// saved index is out of date as a result.
pub fn refresh(
    files: &[Arc<FileFacts>],
    listing: &Listing,
) -> (Vec<Arc<FileFacts>>, RefreshStats, bool) {
    let old: FxHashMap<&str, &Arc<FileFacts>> =
        files.iter().map(|f| (f.path.as_str(), f)).collect();
    let results: Vec<(Arc<FileFacts>, bool, bool)> = on_deep_stack(|| {
        listing
            .files
            .par_iter()
            .map(|entry| {
                let known = old.get(entry.path.as_str()).copied();
                match known {
                    Some(facts) if is_current(facts, entry) => (facts.clone(), false, false),
                    _ => {
                        let fresh = read(entry, known, &listing.root);
                        let same = known
                            .is_some_and(|k| k.hash == fresh.hash && k.skipped == fresh.skipped);
                        // Worth saving only if it spares the next reader the work.
                        let settled = is_current(&fresh, entry);
                        (Arc::new(fresh), !same, settled)
                    }
                }
            })
            .collect()
    });
    let parsed = results.iter().filter(|r| r.1).count();
    let settled = results.iter().any(|r| r.2);
    let present: Vec<Arc<FileFacts>> = results.into_iter().map(|r| r.0).collect();
    let kept = present
        .iter()
        .filter(|f| old.contains_key(f.path.as_str()))
        .count();
    let stats = RefreshStats {
        parsed,
        removed: files.len().saturating_sub(kept),
        total: present.len(),
    };
    let dirty = settled || stats.parsed > 0 || stats.removed > 0;
    (present, stats, dirty)
}

/// Reads one file, reusing what is known when its content is unchanged.
pub(crate) fn read(entry: &Entry, known: Option<&Arc<FileFacts>>, root: &Path) -> FileFacts {
    let read_at = now();
    let mut stamp = entry.stamp;
    let blank = |skip: Skip, hash: [u8; 32]| {
        let mut facts = extract(&entry.path, entry.lang, b"");
        facts.skipped = Some(skip);
        facts.hash = hash;
        facts
    };
    let mut facts = match read_bytes(&entry.file, root) {
        Ok(None) => blank(Skip::TooLarge, [0; 32]),
        Err(_) => blank(Skip::Unreadable, [0; 32]),
        Ok(Some((bytes, seen))) => {
            stamp = seen;
            let hash = *blake3::hash(&bytes).as_bytes();
            match known {
                Some(k) if k.hash == hash => k.as_ref().clone(),
                _ => match unwanted(entry.lang, &bytes) {
                    Some(skip) => blank(skip, hash),
                    None => {
                        let mut facts = extract(&entry.path, entry.lang, &bytes);
                        facts.hash = hash;
                        facts
                    }
                },
            }
        }
    };
    facts.stamp = stamp;
    facts.read_at = read_at;
    facts
}

type Contents = (Vec<u8>, crate::facts::Stamp);

/// The file's bytes with the metadata of the very file that was opened.
fn read_bytes(path: &Path, root: &Path) -> std::io::Result<Option<Contents>> {
    // Opening a pipe would wait forever, so look before opening.
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let (file, meta) = open_inside(path, root)?;
    let stamp = stamp_of(&meta);
    if !is_inside(path, root, stamp.inode) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if stamp.size > MAX_FILE {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(stamp.size as usize + 1);
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= MAX_FILE).then_some((bytes, stamp)))
}

/// Text of a regular file without following links or blocking on pipes.
pub(crate) fn read_regular_text(path: &Path) -> std::io::Result<String> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let (file, meta) = open_regular(path)?;
    if meta.len() > MAX_FILE {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize + 1);
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Text of a file in the project, by its relative path.
pub fn read_text(root: &Path, path: &str) -> std::io::Result<String> {
    let contents = read_bytes(&root.join(path), root)?;
    let (bytes, _) = contents.ok_or(std::io::ErrorKind::FileTooLarge)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Text of a file, if it still has the content that was indexed.
pub fn read_indexed(root: &Path, facts: &FileFacts) -> Option<String> {
    let (bytes, _) = read_bytes(&root.join(&facts.path), root).ok()??;
    let same = *blake3::hash(&bytes).as_bytes() == facts.hash;
    same.then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether the opened file is still the one listed, and not reached through a
/// link that was put in its place since.
fn is_inside(file: &Path, root: &Path, inode: u64) -> bool {
    let same = std::fs::symlink_metadata(file)
        .is_ok_and(|meta| meta.is_file() && stamp_of(&meta).inode == inode);
    let parent = file.parent().and_then(|p| p.canonicalize().ok());
    same && parent.is_some_and(|p| p.starts_with(root))
}

/// Files that a person did not write and would not want to read.
fn unwanted(lang: Lang, bytes: &[u8]) -> Option<Skip> {
    if lang == Lang::Config {
        return None;
    }
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Some(Skip::Binary);
    }
    let lines = bytes.iter().filter(|b| **b == b'\n').count() + 1;
    if bytes.len() > 5_000 && bytes.len() / lines > 400 {
        return Some(Skip::Minified);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1_000)]);
    let marked = head.lines().take(12).any(|line| {
        let line = line.trim();
        let comment = ["//", "#", "/*", "*", "<!--"]
            .iter()
            .any(|c| line.starts_with(c));
        comment
            && (line.contains("@generated")
                || (line.contains("DO NOT EDIT") && line.to_lowercase().contains("generated")))
    });
    marked.then_some(Skip::Generated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::Ty;

    #[cfg(unix)]
    #[test]
    fn open_rejects_links_and_pipes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("source");
        std::fs::write(&path, b"text")?;
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(open_regular(&link).is_err());
        let pipe = dir.path().join("pipe");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()?
                .success()
        );
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(open_regular(&pipe).is_err());
        });
        assert!(recv.recv_timeout(Duration::from_secs(2))?);
        Ok(())
    }

    #[test]
    fn huge_length_with_valid_checksum() -> Result<()> {
        let dir = tempfile::tempdir()?;
        save(dir.path(), &[])?;
        let path = index_file(dir.path());
        let mut header = std::fs::read(&path)?;
        header.truncate(MAGIC.len() + 32);
        let body = postcard::to_stdvec(&usize::MAX)?;
        header.extend(hash_of(&body));
        header.extend(body);
        std::fs::write(path, header)?;
        assert!(read_index(&index_file(dir.path()), false).is_none());
        Ok(())
    }

    #[test]
    fn invalid_links_with_valid_checksum() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let valid = extract("x.py", Lang::Python, b"def f(): return g()");
        for i in 0..7 {
            let mut f = valid.clone();
            match i {
                0 => f.defs[0].parent = Some(0),
                1 => f.refs[0].from = Some(u32::MAX),
                2 => f.tys.push(Ty::Seq(f.tys.len() as u32)),
                3 => f.tys.push(Ty::Import(0)),
                4 => f.defs[0].name = u32::MAX,
                5 => f.tys.push(Ty::Name(0, u32::MAX)),
                _ => {
                    f.imports.push(crate::facts::Import {
                        module: 0,
                        alias: 0,
                        what: crate::facts::What::Path(f.tys.len() as u32),
                        encl: 0,
                        level: 0,
                        line: 1,
                        local: false,
                        binds: true,
                        reexport: false,
                    });
                    f.tys.push(Ty::Import(0));
                }
            }
            save(dir.path(), &[Arc::new(f)])?;
            assert!(load(dir.path()).is_empty(), "{i}");
        }
        Ok(())
    }

    #[test]
    fn amplified_blob_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut facts = extract("tsconfig.json", Lang::Config, b"{}");
        facts.config = crate::facts::Config::TsConfig {
            extends: Vec::new(),
            base_url: None,
            paths: vec![(String::new(), Vec::new()); 100_000],
        };
        save(dir.path(), &[Arc::new(facts)])?;
        assert!(load(dir.path()).is_empty());
        Ok(())
    }
}
