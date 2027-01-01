//! Versioned source coverage for serial CLI and MCP reads. Cached records
//! contain only opaque keys, counters and ranges, never queries or source.
use crate::{
    Engine,
    facts::Lang,
    query::{Lookup, look_up},
    render::{Page, shown},
    store,
};
use anyhow::{Result, bail};
use std::collections::BTreeMap;

const MAX_RECORDS: usize = 512;
const RECORD: usize = 40;
const MAGIC: &[u8] = b"seen1\0";
type Key = [u8; 32];
type Span = (u32, u32);
#[derive(Clone, Default)]
pub(crate) struct Seen {
    // File keys carry inclusive spans, hint keys carry (0,0), and a
    // domain-separated task key carries (cap,spent). The latest task
    // counter is appended last so its own coverage cannot evict it.
    records: Vec<(Key, (u32, u32))>,
    task: Option<Key>,
}

fn key(engine: &Engine, session: &str, file: u32) -> Key {
    let facts = engine.graph().file(file);
    let mut hash = blake3::Hasher::new();
    for part in [
        engine.root().as_os_str().as_encoded_bytes(),
        session.as_bytes(),
        facts.path.as_bytes(),
        &facts.hash,
    ] {
        hash.update(&(part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    *hash.finalize().as_bytes()
}

impl Seen {
    // Keep structured reports intact. An isolated line could mean something
    // different under another heading or a different graph revision.
    pub(crate) fn report(
        &mut self,
        engine: &Engine,
        session: &str,
        request: &crate::Request<'_>,
        text: String,
    ) -> String {
        let mut hash = blake3::Hasher::new_derive_key("mapout report v1");
        for part in [
            engine.root().as_os_str().as_encoded_bytes(),
            session.as_bytes(),
            format!("{request:?}").as_bytes(),
            text.as_bytes(),
        ] {
            hash.update(&(part.len() as u64).to_le_bytes()).update(part);
        }
        for f in &engine.graph().files {
            hash.update(f.path.as_bytes()).update(&[0]).update(&f.hash);
        }
        let record = (*hash.finalize().as_bytes(), (0, 0));
        if self.records.contains(&record) {
            return "Unchanged report already shown.\n".into();
        }
        self.records.push(record);
        text
    }

    pub(crate) fn missing(
        &self,
        engine: &Engine,
        session: &str,
        file: u32,
        span: Span,
    ) -> Vec<Span> {
        self.gaps(key(engine, session, file), span)
    }
    pub(crate) fn record(&mut self, engine: &Engine, session: &str, file: u32, span: Span) {
        self.records.push((key(engine, session, file), span));
    }

    pub(crate) fn braked(&self) -> bool {
        self.task.is_some()
    }

    pub(crate) fn filter_hints(&mut self, page: &mut Page) {
        if let Some(task) = self.task {
            page.filter_hints(|tail| {
                // Call relationships are specific to the query, even when
                // two symbols have the same caller.
                if tail.starts_with("sample calls:") {
                    return false;
                }
                let key = *blake3::keyed_hash(&task, tail.as_bytes()).as_bytes();
                let repeat = self.records.contains(&(key, (0, 0)));
                if !repeat {
                    self.records.push((key, (0, 0)));
                }
                repeat
            });
        }
    }
    fn decode(bytes: &[u8]) -> Self {
        let Some(data) = bytes.strip_prefix(MAGIC) else {
            return Self::default();
        };
        if data.len() > RECORD * MAX_RECORDS || !data.len().is_multiple_of(RECORD) {
            return Self::default();
        }
        Self {
            records: data
                .as_chunks::<RECORD>()
                .0
                .iter()
                .map(|r| {
                    let key = r[..32].try_into().unwrap();
                    (
                        key,
                        (
                            u32::from_le_bytes(r[32..36].try_into().unwrap()),
                            u32::from_le_bytes(r[36..].try_into().unwrap()),
                        ),
                    )
                })
                .collect(),
            task: None,
        }
    }
    fn encode(&self) -> Vec<u8> {
        let mut data = MAGIC.to_vec();
        for (key, (a, b)) in &self.records[self.records.len().saturating_sub(MAX_RECORDS)..] {
            data.extend(key);
            data.extend(a.to_le_bytes());
            data.extend(b.to_le_bytes());
        }
        data
    }
    fn gaps(&self, key: Key, (mut start, end): Span) -> Vec<Span> {
        let mut spans: Vec<_> = self
            .records
            .iter()
            .filter_map(|(k, s)| (*k == key && s.0 > 0 && s.0 <= s.1).then_some(*s))
            .collect();
        spans.sort_unstable();
        let mut gaps = vec![];
        for (a, b) in spans {
            if a > end || start > end {
                break;
            }
            if a > start {
                gaps.push((start, a - 1))
            }
            start = start.max(b.saturating_add(1));
        }
        if start <= end {
            gaps.push((start, end))
        }
        gaps
    }
}

pub(super) fn find(
    engine: &mut Engine,
    names: &[String],
    session: &str,
    limit: usize,
    pack: bool,
    brake: Option<u32>,
) -> Result<String> {
    scoped(engine, session, limit, brake, |engine, limit, prior| {
        // Refresh retries must not count the discarded attempt as delivered.
        let render_full = |e: &Engine| {
            if pack {
                let mut next = prior.clone();
                let page = crate::edit::find_edit(
                    e,
                    names,
                    None,
                    limit,
                    crate::edit::Mode::Pack,
                    Some((session, &mut next)),
                )?;
                Ok((page, next))
            } else {
                render(e, names, session, limit, prior.clone())
            }
        };
        let (page, next) =
            if !pack && let Some(result) = ranges_only(engine, names, session, limit, prior)? {
                result
            } else {
                engine.settled(render_full)?
            };
        Ok((page.finish(), next))
    })
}

pub(super) fn scoped(
    engine: &mut Engine,
    session: &str,
    limit: usize,
    brake: Option<u32>,
    answer: impl FnOnce(&mut Engine, usize, &Seen) -> Result<(String, Seen)>,
) -> Result<String> {
    if session.trim().is_empty() || session.len() > 128 {
        bail!("use a unique session ID of 1 to 128 bytes")
    }
    let path = store::index_dir(engine.root()).join("seen.bin");
    let mut prior =
        store::read_cache(&path, 24 * 1024).map_or_else(Seen::default, |b| Seen::decode(&b));
    // Domain separation keeps counters distinct from coverage and hint keys.
    let mut hash = blake3::Hasher::new_derive_key("mapout task brake v1");
    hash.update(engine.root().as_os_str().as_encoded_bytes())
        .update(&[0])
        .update(session.as_bytes());
    let task = *hash.finalize().as_bytes();
    let previous = prior
        .records
        .iter()
        .find(|(k, _)| *k == task)
        .map(|(_, pair)| *pair);
    let cap = brake.or(previous.map(|p| p.0));
    let spent = previous.map_or(0, |p| p.1);
    let mut limit = limit;
    if let Some(cap) = cap {
        if cap < crate::render::MIN_LIMIT as u32 {
            bail!("brake must be at least 50")
        }
        let remaining = cap.saturating_sub(spent) as usize;
        if remaining < crate::render::MIN_LIMIT {
            return Ok("Brake: stop. Raise brake to resume.\n".into());
        }
        prior.task = Some(task);
        prior.records.retain(|(k, _)| *k != task);
        limit = limit.min(remaining);
    }
    let (mut output, mut next) = answer(engine, limit, &prior)?;
    if let Some(cap) = cap {
        let cost = u32::try_from(crate::render::tokens(&output)).unwrap_or(u32::MAX);
        next.records.push((task, (cap, spent.saturating_add(cost))));
        store::save_cache(engine.root(), &path, &next.encode())?;
        return Ok(output);
    }
    if next.records.len() > prior.records.len()
        && store::save_cache(engine.root(), &path, &next.encode()).is_err()
    {
        let note = "history unavailable, lines may repeat\n";
        output = crate::render::cut_cost(&output, limit.max(50).saturating_mul(7) / 2 - note.len())
            .into_owned()
            + note;
    }
    Ok(output)
}

/// A location needs file eligibility and a content hash, not project-wide
/// reference tables. Never publish this partial snapshot as the project index.
fn ranges_only(
    engine: &Engine,
    names: &[String],
    session: &str,
    limit: usize,
    prior: &Seen,
) -> Result<Option<(Page, Seen)>> {
    use std::path::{Component, Path};
    if names.is_empty() || names.len() > 32 {
        return Ok(None);
    }
    let root = engine.root();
    let mut paths = Vec::new();
    for name in names {
        let Some((path, suffix)) = name.trim().rsplit_once(':') else {
            return Ok(None);
        };
        let Some((lo, hi)) = suffix.split_once('-') else {
            return Ok(None);
        };
        if path.is_empty()
            || path.contains([':', '\\', ','])
            || path.split_whitespace().count() != 1
            || !Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
            || lo.parse::<u32>().is_err()
            || hi.parse::<u32>().is_err()
        {
            return Ok(None);
        }
        let file = root.join(path);
        // It may be relative to a folder that only the full index resolves.
        if !engine.folder.is_empty() && !file.exists() {
            return Ok(None);
        }
        paths.push(file);
    }
    let listing = crate::walk::list_selected(root, paths)?;
    let mut selected = Engine::for_command(root)?;
    let (files, _, _) = store::refresh(&[], &listing);
    selected.graph = crate::graph::Graph::new(files);
    let result = render(&selected, names, session, limit, prior.clone());
    if selected.changed.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(None);
    }
    result.map(Some)
}

fn resolve(engine: &Engine, name: &str) -> Result<Vec<(u32, Span)>> {
    let g = engine.graph();
    if let Some((path, suffix)) = name.rsplit_once(':')
        && let Some((a, b)) = suffix.split_once('-')
        && let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>())
    {
        if a == 0 || b < a {
            bail!("invalid range {a}-{b}")
        }
        let Some(file) = g.file_at(&engine.relative(path)) else {
            bail!("not indexed: {}", shown(path))
        };
        let facts = g.file(file);
        if facts.skipped.is_some() || facts.lang == Lang::Config {
            bail!("not source: {}", shown(path))
        }
        return Ok(vec![(file, (a, b))]);
    }
    let symbols = match look_up(engine, name)? {
        Lookup::Symbols(v) => v,
        Lookup::Inside(ids) => vec![ids],
        Lookup::File(_) => bail!("give a name or path:LO-HI"),
    };
    Ok(symbols
        .into_iter()
        .flatten()
        .map(|id| {
            let d = g.def(id);
            (id.file, (d.start_line, d.end_line))
        })
        .take(33)
        .collect())
}

fn render(
    engine: &Engine,
    names: &[String],
    session: &str,
    limit: usize,
    mut seen: Seen,
) -> Result<(Page, Seen)> {
    let mut page = Page::new(limit);
    let mut files = BTreeMap::<u32, Vec<Span>>::new();
    let mut order = vec![];
    // MCP passes the entire list in one string. Preserve a single indexed
    // path with spaces, but split a list beginning with a path and range.
    let names: Vec<_> = names
        .iter()
        .flat_map(|name| {
            let name = name.trim();
            let path = name.rsplit_once(':').map_or(name, |(path, _)| path);
            if engine.graph().file_at(&engine.relative(path)).is_some()
                && !name
                    .strip_prefix(path)
                    .unwrap_or_default()
                    .contains([' ', ',', '\t', '\n'])
            {
                return vec![name];
            }
            name.split(|c: char| c.is_whitespace() || c == ',')
                .filter(|v| !v.is_empty())
                .take(33)
                .collect()
        })
        .take(33)
        .collect();
    if names.len() > 32 {
        page.note("names after 32 omitted".into())
    }
    let mut problem = None;
    for name in names.iter().take(32) {
        match resolve(engine, name) {
            Ok(ranges) => {
                if ranges.len() > 32 {
                    page.note("extra definitions omitted".into())
                }
                for (file, span) in ranges.into_iter().take(32) {
                    files
                        .entry(file)
                        .or_insert_with(|| {
                            order.push(file);
                            vec![]
                        })
                        .push(span);
                }
            }
            Err(err) => {
                problem.get_or_insert(err);
            }
        }
    }
    if files.is_empty() {
        bail!(
            "{}",
            problem.map_or_else(|| "give a name or path:LO-HI".into(), |e| e.to_string())
        )
    }
    if let Some(err) = problem {
        page.note(format!("unresolved: {err}"))
    }
    if order.len() > 32 {
        page.note("files after 32 omitted".into())
    }
    let mut skipped = 0;
    'files: for file in order.into_iter().take(32) {
        let facts = engine.graph().file(file);
        let path = shown(&facts.path);
        let Some(text) = engine.current(file) else {
            page.note(format!("{path} unavailable"));
            continue;
        };
        let safe = crate::secrets::redact(&text);
        let lines: Vec<_> = safe.lines().collect();
        let key = key(engine, session, file);
        let ranges = files.get_mut(&file).unwrap();
        ranges.sort_unstable();
        let mut merged: Vec<Span> = vec![];
        for &(a, b) in ranges.iter() {
            if let Some(last) = merged.last_mut()
                && a <= last.1.saturating_add(1)
            {
                last.1 = last.1.max(b)
            } else {
                merged.push((a, b))
            }
        }
        for (start, end) in merged {
            let end = end.min(lines.len() as u32);
            if start == 0 || start > end {
                page.note(format!("{path}:{start} outside file"));
                continue;
            }
            let gaps = seen.gaps(key, (start, end));
            skipped += end - start + 1 - gaps.iter().map(|(a, b)| b - a + 1).sum::<u32>();
            for (a, b) in gaps {
                if !page.line(&format!("{path}:{a}-{b}")) {
                    page.note("more source omitted".into());
                    break 'files;
                }
                for n in a..=b {
                    if !page.line(lines[(n - 1) as usize]) {
                        if n > a {
                            seen.records.push((key, (a, n - 1)))
                        }
                        page.note(format!("omitted from line {n}, retry with higher limit"));
                        break 'files;
                    }
                }
                seen.records.push((key, (a, b)));
            }
        }
    }
    if skipped > 0 {
        page.note(format!("{skipped} lines already shown"))
    }
    Ok((page, seen))
}
