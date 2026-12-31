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
    // Rust's static musl builds can report Unsupported for created() even
    // on filesystems with birth times. Query the open descriptor directly,
    // retaining the same device, inode and birth-time checks on Linux.
    #[cfg(target_os = "linux")]
    let created = {
        use rustix::fs::{AtFlags, StatxFlags, statx};
        let stat = statx(file, "", AtFlags::EMPTY_PATH, StatxFlags::BTIME).ok()?;
        let birth = stat.stx_btime;
        if stat.stx_mask & StatxFlags::BTIME.bits() == 0 || birth.tv_nsec >= 1_000_000_000 {
            return None;
        }
        Duration::new(birth.tv_sec.try_into().ok()?, birth.tv_nsec)
    };
    #[cfg(not(target_os = "linux"))]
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

// Single atomic snapshot: magic, file identity, directory checksum,
// directory length, directory records and finally per-file table pages.
// A reader pins the descriptor through renames. Positional reads never
// share a seek cursor on Unix. Small records stay inline.
const PREFIX: usize = MAGIC.len() + 32 + HASH_LEN + 8;
const INLINE: usize = 1024;
type Descriptor = (u32, u32, u32, [u8; 32]);

#[derive(Debug)]
struct Snapshot {
    file: std::fs::File,
    fault: std::sync::atomic::AtomicBool,
}

// Retain just the two tables after validating a page. Its directory
// fields already have a canonical copy in the graph.
#[derive(Debug)]
pub(crate) struct Tables {
    charge: usize,
    tys: crate::tables::Table<crate::facts::Ty>,
    refs: crate::tables::Table<crate::facts::Ref>,
}

#[derive(Debug)]
pub(crate) struct Page {
    snapshot: Arc<Snapshot>,
    bounds: crate::facts::Bounds,
    tail: u64,
    desc: Descriptor,
    counts: Arc<[(u32, u32)]>,
    loaded: std::sync::OnceLock<Option<Tables>>,
    touched: std::sync::atomic::AtomicBool,
}

fn positional(file: &std::fs::File, offset: u64, bytes: &mut [u8]) -> Option<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(bytes, offset).ok()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut n = 0;
        while n < bytes.len() {
            let read = file.seek_read(&mut bytes[n..], offset + n as u64).ok()?;
            if read == 0 {
                return None;
            }
            n += read;
        }
        Some(())
    }
}

impl Page {
    fn new(
        snapshot: Arc<Snapshot>,
        bounds: crate::facts::Bounds,
        tail: u64,
        desc: Descriptor,
        counts: Arc<[(u32, u32)]>,
    ) -> Self {
        Self {
            snapshot,
            bounds,
            tail,
            desc,
            counts,
            loaded: Default::default(),
            touched: Default::default(),
        }
    }
    fn bytes(&self) -> Option<Vec<u8>> {
        let (_, b, _, digest) = self.desc;
        let mut bytes = vec![0; b as usize];
        positional(&self.snapshot.file, self.tail, &mut bytes)?;
        (*blake3::hash(&bytes).as_bytes() == digest).then_some(bytes)
    }
    fn load(&self) -> Option<Tables> {
        let bytes = self.bytes()?;
        let (decoded, charge) =
            crate::facts::bounded::measured(bytes.len() + self.desc.0 as usize, || {
                postcard::take_from_bytes::<(
                    crate::tables::Table<crate::facts::Ty>,
                    crate::tables::Table<crate::facts::Ref>,
                )>(&bytes)
                .ok()
            });
        let ((mut tys, mut refs), rest) = decoded?;
        if !rest.is_empty() || tys.len() != self.desc.2 as usize || !self.bounds.valid(&tys, &refs)
        {
            return None;
        }
        tys.keep_decoded();
        refs.keep_decoded();
        Some(Tables { tys, refs, charge })
    }
    pub(crate) fn get(&self) -> Option<&Tables> {
        use std::sync::atomic::Ordering::Relaxed;
        if !self.touched.load(Relaxed) {
            self.touched.store(true, Relaxed)
        }
        self.loaded
            .get_or_init(|| {
                let result = self.load();
                if result.is_none() {
                    self.snapshot.fault.store(true, Relaxed)
                }
                result
            })
            .as_ref()
    }
    fn attach(self, f: &mut FileFacts) {
        let page = Arc::new(self);
        f.tys.attach(page.clone(), |f| &f.tys);
        f.refs.attach(page, |f| &f.refs);
    }
}

pub(crate) fn damaged(files: &[Arc<FileFacts>]) -> bool {
    files.iter().any(|f| {
        f.tys
            .page()
            .is_some_and(|p| p.snapshot.fault.load(std::sync::atomic::Ordering::Relaxed))
    })
}

// Keep recent pages first. Eviction only happens between requests, with
// exclusive ownership, so no outstanding resolver references can be invalidated.
pub(crate) fn trim(files: &mut [Arc<FileFacts>], budget: usize) {
    let mut hot = Vec::new();
    let mut cold = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let Some(page) = f.tys.page() else { continue };
        if page.loaded.get().is_none() {
            continue;
        }
        if page
            .touched
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            hot.push(i)
        } else {
            cold.push(i)
        }
    }
    let mut left = budget;
    for i in hot.into_iter().chain(cold) {
        let Some(f) = Arc::get_mut(&mut files[i]) else {
            continue;
        };
        let p = f.tys.page().unwrap();
        let cost = p
            .loaded
            .get()
            .and_then(Option::as_ref)
            .map_or(0, |v| v.charge);
        if cost <= left {
            left -= cost;
            continue;
        }
        Page::new(
            p.snapshot.clone(),
            p.bounds.clone(),
            p.tail,
            p.desc,
            p.counts.clone(),
        )
        .attach(f);
    }
}

fn read_index(path: &Path, ranking: bool) -> Option<Vec<Arc<FileFacts>>> {
    let (mut file, size, hash) = open_cache(path, MAX_INDEX)?;
    let mut n = [0; 8];
    file.read_exact(&mut n).ok()?;
    let len = u64::from_le_bytes(n);
    let remaining = size.checked_sub(8)?.checked_sub(len)?;
    let mut body = vec![0; len as usize];
    file.read_exact(&mut body).ok()?;
    if hash_of(&body) != hash {
        return None;
    }
    let snapshot = Arc::new(Snapshot {
        file,
        fault: Default::default(),
    });
    let (count, mut table) = postcard::take_from_bytes::<usize>(&body).ok()?;
    if count > 100_000 || count > table.len() / 32 {
        return None;
    }
    let mut parts = Vec::with_capacity(count);
    let mut at = 0usize;
    for _ in 0..count {
        let (desc, rest) = postcard::take_from_bytes::<Descriptor>(table).ok()?;
        let (a, b, _, _) = desc;
        if (a as usize).checked_add(b as usize)? > MAX_BLOB {
            return None;
        }
        let (header, rest2) = rest.split_at_checked(a as usize)?;
        let (counts, rest2) = postcard::take_from_bytes::<&[u8]>(rest2).ok()?;
        if counts.len() > MAX_BLOB {
            return None;
        }
        parts.push((desc, header, at, counts));
        at = at.checked_add(b as usize)?;
        table = rest2;
    }
    if !table.is_empty() || at as u64 != remaining {
        return None;
    }
    let files: Vec<Arc<FileFacts>> = parts
        .into_par_iter()
        .map(|(desc, header, at, counts)| {
            let (a, b, count, _) = desc;
            if b == 0 {
                return crate::facts::decode(header, ranking).map(Arc::new);
            }
            let mut blob = Vec::with_capacity(a as usize + 4);
            blob.extend_from_slice(header);
            // Two byte strings, each containing an empty Postcard vector.
            blob.extend_from_slice(&[1, 0, 1, 0]);
            let mut f = crate::facts::directory(&blob, count as usize)?;

            let (summary, rest) = crate::facts::bounded::with_budget(counts.len(), || {
                let mut reader = postcard::Deserializer::from_bytes(counts);
                let values = crate::facts::bounded::vec::<_, (u32, u32)>(&mut reader).ok()?;
                Some((values, reader.finalize().ok()?))
            })?;
            if !rest.is_empty()
                || summary
                    .iter()
                    .any(|&(sym, n)| n == 0 || n > 2_000_000 || !f.strings.contains_id(sym))
            {
                return None;
            }
            Page::new(
                snapshot.clone(),
                crate::facts::Bounds::new(&f),
                (PREFIX + body.len() + at) as u64,
                desc,
                summary.into(),
            )
            .attach(&mut f);
            Some(Arc::new(f))
        })
        .collect::<Option<_>>()?;
    files
        .windows(2)
        .all(|p| p[0].path < p[1].path)
        .then_some(files)
}

fn open_cache(path: &Path, max: u64) -> Option<(std::fs::File, u64, [u8; HASH_LEN])> {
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
    Some((file, size, hash))
}
pub(crate) fn read_cache(path: &Path, max: u64) -> Option<Vec<u8>> {
    let (file, size, hash) = open_cache(path, max)?;
    let mut body = Vec::with_capacity(size as usize + 1);
    file.take(size + 1).read_to_end(&mut body).ok()?;
    if body.len() != size as usize || hash_of(&body) != hash {
        return None;
    }
    Some(body)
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

/// Ranking only needs the frequency of each referenced name. Keep the
/// original iteration order so floating point sums stay reproducible.
pub(crate) fn reference_counts(f: &FileFacts) -> std::borrow::Cow<'_, [(u32, u32)]> {
    if let Some(page) = f.refs.page() {
        return std::borrow::Cow::Borrowed(&page.counts);
    }
    let mut counts = FxHashMap::default();
    for r in &f.refs {
        *counts.entry(r.name).or_insert(0u32) += 1;
    }
    std::borrow::Cow::Owned(counts.into_iter().collect())
}

fn encode(f: &FileFacts) -> Result<(Descriptor, Vec<u8>, Vec<u8>)> {
    // Reuse the original page only if the file metadata is still identical.
    let mut bytes = postcard::to_stdvec(&(
        &f.path, f.lang, f.stamp, f.read_at, f.hash, f.skipped, &f.package, &f.strings, &f.defs,
        &f.imports, &f.impls, &f.exports, &f.surface, &f.config,
    ))?;
    let split = bytes.len();
    let count;
    if let Some(page) = f.tys.page()
        && f.refs.page().is_some_and(|p| Arc::ptr_eq(page, p))
    {
        let original = page.bytes().context("damaged index page")?;
        bytes.extend_from_slice(&original);
        count = page.desc.2;
    } else {
        count = f.tys.len() as u32;
        postcard::to_io(&(&f.tys, &f.refs), &mut bytes)?;
    }
    if bytes.len() > MAX_BLOB {
        bail!("index too large")
    }
    let split = if bytes.len() - split < INLINE {
        bytes.len()
    } else {
        split
    };
    let digest = if split == bytes.len() {
        [0; 32]
    } else {
        *blake3::hash(&bytes[split..]).as_bytes()
    };
    Ok((
        (split as u32, (bytes.len() - split) as u32, count, digest),
        bytes,
        if digest == [0; 32] {
            Vec::new()
        } else {
            postcard::to_stdvec(reference_counts(f).as_ref())?
        },
    ))
}

pub fn save(root: &Path, files: &[Arc<FileFacts>]) -> Result<()> {
    if files.len() > 100_000 {
        bail!("index too large")
    }
    let blobs = files
        .par_iter()
        .map(|f| encode(f))
        .collect::<Result<Vec<_>>>()?;
    let total: usize = blobs.iter().map(|(_, b, c)| b.len() + c.len() + 56).sum();
    if total + PREFIX + 8 > MAX_INDEX as usize {
        bail!("index too large")
    }
    let mut body = postcard::to_stdvec(&files.len())?;
    body.reserve_exact(total);
    for (desc, bytes, counts) in &blobs {
        postcard::to_io(desc, &mut body)?;
        body.extend_from_slice(&bytes[..desc.0 as usize]);
        postcard::to_io(counts, &mut body)?;
    }
    let split = body.len();
    for (desc, bytes, _) in blobs {
        body.extend_from_slice(&bytes[desc.0 as usize..]);
    }
    write_cache(root, &index_file(root), &body, Some(split))
}
pub(crate) fn save_cache(root: &Path, target: &Path, body: &[u8]) -> Result<()> {
    write_cache(root, target, body, None)
}
fn write_cache(root: &Path, target: &Path, body: &[u8], split: Option<usize>) -> Result<()> {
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
        out.write_all(&hash_of(&body[..split.unwrap_or(body.len())]))?;
        if let Some(n) = split {
            out.write_all(&(n as u64).to_le_bytes())?;
        }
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
    read_up_to(path, root, MAX_FILE)
}

/// Nothing if the file is larger than `most`.
fn read_up_to(path: &Path, root: &Path, most: u64) -> std::io::Result<Option<Contents>> {
    // Opening a pipe would wait forever, so look before opening.
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    let (file, meta) = open_inside(path, root)?;
    let stamp = stamp_of(&meta);
    if !is_inside(path, root, stamp.inode) {
        return Err(std::io::ErrorKind::PermissionDenied.into());
    }
    if stamp.size > most {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(stamp.size as usize + 1);
    file.take(most + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= most).then_some((bytes, stamp)))
}

/// Whether a file too large to index holds a name. One too large to search,
/// or that cannot be read, might.
pub(crate) fn large_file_contains(root: &Path, path: &str, name: &str) -> bool {
    const SEARCHED_BYTES: u64 = 32 * MAX_FILE;
    let contents = read_up_to(&root.join(path), root, SEARCHED_BYTES);
    let Ok(Some((bytes, _))) = contents else {
        return true;
    };
    memchr::memmem::find(&bytes, name.as_bytes()).is_some()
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

    #[cfg(unix)]
    #[test]
    fn a_large_file_is_not_searched_through_a_link() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let dir = dir.path().canonicalize()?;
        let root = dir.join("root");
        std::fs::create_dir_all(dir.join("outside"))?;
        std::fs::create_dir(&root)?;
        std::fs::write(dir.join("outside/big.py"), "text")?;
        std::os::unix::fs::symlink(dir.join("outside"), root.join("sub"))?;
        // Unread, so nobody can say that the name is not there.
        assert!(large_file_contains(&root, "sub/big.py", "name"));
        std::fs::write(root.join("big.py"), "text")?;
        assert!(!large_file_contains(&root, "big.py", "name"));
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

    fn paged(root: &Path) -> Result<Vec<Arc<FileFacts>>> {
        let code = "def caller():\n".to_string() + &"    target()\n".repeat(450);
        let mut files = Vec::new();
        for path in ["a.py", "b.py"] {
            std::fs::write(root.join(path), &code)?;
            let mut f = extract(path, Lang::Python, code.as_bytes());
            f.stamp = stamp_of(&std::fs::metadata(root.join(path))?);
            f.hash = *blake3::hash(code.as_bytes()).as_bytes();
            f.read_at = f.stamp.ctime.saturating_add(SETTLE_NANOS + 1);
            files.push(Arc::new(f));
        }
        save(root, &files)?;
        Ok(files)
    }

    #[test]
    fn disk_pages_load_independently_and_survive_eviction() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original = paged(dir.path())?;
        let mut files = load(dir.path());
        assert_eq!(files.len(), 2);
        let resident = |f: &FileFacts| f.refs.page().unwrap().loaded.get().is_some();
        assert!(!resident(&files[0]) && !resident(&files[1]));
        let g = crate::graph::Graph::new(files.clone());
        let _ = crate::map::rank(&g);
        drop(g);
        assert!(!resident(&files[0]) && !resident(&files[1]));
        assert_eq!(files[1].refs, original[1].refs);
        assert!(!resident(&files[0]) && resident(&files[1]));
        trim(&mut files, 0);
        assert!(!resident(&files[1]));
        // A replacement at the same path cannot redirect the pinned descriptor.
        save(dir.path(), &[])?;
        assert_eq!(files, original);
        Ok(())
    }

    #[test]
    fn damaged_page_is_detected_only_on_access_and_rebuilt() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original = paged(dir.path())?;
        let path = index_file(dir.path());
        let mut bytes = std::fs::read(&path)?;
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(path, bytes)?;
        let files = load(dir.path());
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].refs, original[0].refs);
        assert!(!damaged(&files));
        let _ = files[1].refs.len();
        assert!(damaged(&files));
        drop(files);
        let mut engine = crate::Engine::for_command(dir.path())?;
        engine.settled(|e| {
            let _ = e.files()[1].refs.len();
            Ok(())
        })?;
        let repaired = load(dir.path());
        assert_eq!(repaired[1].refs, original[1].refs);
        assert!(!damaged(&repaired));
        Ok(())
    }
}
