//! A compact CLI index for exact definition navigation. Never used to infer edges.
use crate::facts::{Skip, Stamp};
use crate::lang::on_deep_stack;
use crate::render::{Page, shown};
use crate::{store, walk};
use anyhow::{Result, ensure};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::path::Path;

const MAX: u64 = 64 << 20;
// Each record borrows a path and a length-delimited sequence of definitions.
// There is no allocation based on a decoded count.
type Record<'a> = (&'a str, Stamp, i64, bool, [u8; 32], &'a [u8]);
type Definition<'a> = (&'a str, &'a str, u32, u32);

fn records(mut bytes: &[u8]) -> Option<FxHashMap<&str, Record<'_>>> {
    let mut files = FxHashMap::default();
    while !bytes.is_empty() {
        let (r, tail) = postcard::take_from_bytes::<Record>(bytes).ok()?;
        if files.len() >= 100_000 || files.insert(r.0, r).is_some() {
            return None;
        }
        bytes = tail;
    }
    Some(files)
}

fn extract(entry: &walk::Entry, root: &Path) -> Result<Vec<u8>> {
    let f = store::read(entry, None, root);
    let mut defs = Vec::new();
    for d in &f.defs {
        let owner = d
            .owner
            .map(|id| f.type_name(id))
            .or_else(|| d.parent.map(|id| f.def_name(id)))
            .unwrap_or("");
        postcard::to_io(&(f.str(d.name), owner, d.line, d.end_line), &mut defs)?;
    }
    Ok(postcard::to_stdvec(&(
        &f.path,
        f.stamp,
        f.read_at,
        f.skipped == Some(Skip::Unreadable),
        f.hash,
        defs.as_slice(),
    ))?)
}

fn refresh(root: &Path, listing: &walk::Listing, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let old = records(&bytes).unwrap_or_default();
    let stale: Vec<_> = listing
        .files
        .iter()
        .filter(|entry| {
            !old.get(entry.path.as_str()).is_some_and(|r| {
                !r.3 && r.1 == entry.stamp && r.2.saturating_sub(r.1.ctime) > store::SETTLE_NANOS
            })
        })
        .collect();
    if stale.is_empty() && old.len() == listing.files.len() {
        return Ok(bytes);
    }
    let updated = on_deep_stack(|| {
        stale
            .par_iter()
            .map(|e| Ok((e.path.as_str(), extract(e, root)?)))
            .collect::<Result<FxHashMap<_, _>>>()
    })?;
    let mut out = Vec::new();
    for e in &listing.files {
        if let Some(record) = updated.get(e.path.as_str()) {
            out.extend_from_slice(record)
        } else {
            postcard::to_io(&old[e.path.as_str()], &mut out)?;
        }
    }
    if out.len() < MAX as usize - 256 {
        let _ = store::save_cache(root, &root.join(".mapout/nav.bin"), &out);
    }
    Ok(out)
}

/// Print exact names or immediate Owner.name matches, in request order.
pub fn find(
    root: &Path,
    names: &[String],
    body: bool,
    lines: Option<&str>,
    limit: usize,
) -> Result<String> {
    ensure!(
        !names.is_empty() && names.len() <= 32,
        "give 1 to 32 definition names"
    );
    let filter = lines
        .map(|pattern| {
            regex::RegexBuilder::new(pattern)
                .size_limit(1 << 20)
                .build()
        })
        .transpose()?;
    let (listing, cache) = rayon::join(
        || walk::list(root),
        || store::read_cache(&root.join(".mapout/nav.bin"), MAX),
    );
    let listing = listing?;
    let bytes = refresh(root, &listing, cache.unwrap_or_default())?;
    let mut wanted = FxHashMap::default();
    let mut qualified = FxHashMap::default();
    for (i, name) in names.iter().enumerate() {
        ensure!(!name.trim().is_empty(), "empty definition name");
        if let Some(pair) = name.rsplit_once('.') {
            qualified.entry(pair).or_insert(i);
        }
        wanted.entry(name.as_str()).or_insert(i);
    }
    let mut hits = Vec::new();
    let mut found = vec![false; names.len()];
    // Names are stored as contiguous UTF-8 in each record. A byte miss
    // excludes that record. Always decode and verify positive candidates.
    let needle = (names.len() == 1).then(|| {
        memchr::memmem::Finder::new(names[0].rsplit('.').next().unwrap_or_default().as_bytes())
    });
    let mut remaining = bytes.as_slice();
    while !remaining.is_empty() {
        let ((path, _, _, _, hash, mut defs), tail) =
            postcard::take_from_bytes::<Record>(remaining)?;
        remaining = tail;
        if needle.as_ref().is_some_and(|n| n.find(defs).is_none()) {
            continue;
        }
        while !defs.is_empty() {
            let ((name, owner, start, end), tail) = postcard::take_from_bytes::<Definition>(defs)?;
            defs = tail;
            let bare = wanted.get(name).copied();
            let member = qualified.get(&(owner, name)).copied();
            for i in [bare, member].into_iter().flatten() {
                found[i] = true;
            }
            if let Some(i) = bare.or(member) {
                ensure!(
                    hits.len() < 100_000,
                    "too many definitions, qualify the name"
                );
                hits.push((i, path.len(), path, start, end, name, hash));
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    let mut page = Page::new(limit);
    let mut printed = 0;
    for &(_, _, path, start, end, name, _) in &hits {
        if !page.line(&format!("{}:{start}-{end} {name}", shown(path))) {
            break;
        }
        printed += 1;
    }
    for (n, &i) in &wanted {
        if !found[i] {
            page.head(&format!("no exact definition: {n}"))
        }
    }
    if let Some(closed) = listing.closed_note() {
        page.note(closed);
    }
    if printed < hits.len() {
        page.note(format!("+{} definitions", hits.len() - printed))
    }
    if body || filter.is_some() {
        let mut seen = rustc_hash::FxHashSet::default();
        let mut delivered = rustc_hash::FxHashSet::default();
        'files: for &(_, _, path, start, end, _, hash) in hits.iter().take(printed) {
            if seen.len() >= 32 || page.room() < 12 {
                page.note("source truncated".into());
                break;
            }
            if !seen.insert((path, start, end)) {
                continue;
            }
            let text = store::read_text(root, path)?;
            ensure!(
                blake3::hash(text.as_bytes()).as_bytes() == &hash,
                "source changed, retry"
            );
            // Multiline credentials must be removed before filtering by
            // line, even when only a middle line of the block matches.
            let text = crate::secrets::redact(&text);
            let mut header = hits.len() > 1;
            for (j, line) in text
                .lines()
                .enumerate()
                .take(end as usize)
                .skip(start.saturating_sub(1) as usize)
            {
                if line.trim().is_empty()
                    || filter.as_ref().is_some_and(|re| !re.is_match(line))
                    || !delivered.insert((path, j))
                {
                    continue;
                }
                if header && !page.line(&shown(path)) {
                    page.note("source truncated".into());
                    break 'files;
                }
                header = false;
                if !page.line(&format!("{} {}", j + 1, line.trim_end())) {
                    page.note("source truncated".into());
                    break 'files;
                }
            }
        }
    }
    Ok(page.finish())
}
