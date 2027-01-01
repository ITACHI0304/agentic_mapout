//! Task retrieval. Only file-local lexical facts are memoized. Ranking,
//! relationships and source coverage depend on the current project snapshot.
use crate::{
    DefId, Engine, edit,
    facts::{Lang, RefKind},
    find,
    graph::Confidence,
    links,
    query::{self, Lookup},
    render::{Page, place, shown},
    session::{self, Seen},
};
use anyhow::{Result, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Queries that can participate in a serial task session.
#[derive(Debug)]
pub enum Request<'a> {
    Context(&'a str),
    Local(&'a str),
    Hybrid(&'a str),
    Map(Option<&'a str>),
    Impact(&'a [String], Option<&'a str>),
    Surface,
}

impl Engine {
    /// Share versioned evidence across requests. A missing session is stateless.
    pub fn query(
        &mut self,
        request: Request<'_>,
        session: Option<&str>,
        limit: usize,
        brake: Option<u32>,
    ) -> Result<String> {
        let run = |e: &mut Engine, limit, prior: &Seen| {
            let text = match request {
                Request::Map(path) => e.map(path, limit)?,
                Request::Impact([], base) => e.impact(None, base, limit)?,
                Request::Impact(names, _) => e.impact_all(names, limit)?,
                Request::Surface => e.surface(limit)?,
                Request::Local(q) | Request::Context(q) | Request::Hybrid(q) => {
                    return e.settled(|e| {
                        let mut next = prior.clone();
                        let q = q.trim();
                        if q.is_empty() || q.len() > 4096 || q.contains(['\n', '\r']) {
                            bail!("expected a single line of 1 to 4096 bytes")
                        }
                        let history = session.map(|s| (s, &mut next));
                        let page = if matches!(request, Request::Local(_)) {
                            edit::find_edit(
                                e,
                                &[q.to_owned()],
                                None,
                                limit,
                                edit::Mode::Local,
                                history,
                            )?
                        } else if matches!(request, Request::Hybrid(_)) {
                            hybrid(e, q, limit, history)?
                        } else {
                            context(e, q, limit, history)?
                        };
                        let output = page.finish();
                        let output = match (&request, session) {
                            (Request::Hybrid(_), Some(id)) => next.report(e, id, &request, output),
                            _ => output,
                        };
                        Ok((output, next))
                    });
                }
            };
            let mut next = prior.clone();
            let text = if let Some(id) = session {
                next.report(e, id, &request, text)
            } else {
                text
            };
            Ok((text, next))
        };
        if let Some(id) = session {
            session::scoped(self, id, limit, brake, run)
        } else if brake.is_some() {
            bail!("brake requires session")
        } else {
            Ok(run(self, limit, &Seen::default())?.0)
        }
    }
}

fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric())
        .flat_map(|part| {
            let mut start = 0;
            let mut lower = false;
            part.char_indices()
                .filter_map(move |(i, c)| {
                    let split = lower && c.is_uppercase();
                    lower = c.is_lowercase();
                    split.then_some(i)
                })
                .chain([part.len()])
                .map(move |end| {
                    let word = &part[start..end];
                    start = end;
                    word.to_lowercase()
                })
        })
        .filter(|w| {
            !matches!(
                w.as_str(),
                "" | "a"
                    | "an"
                    | "the"
                    | "to"
                    | "in"
                    | "of"
                    | "fix"
                    | "add"
                    | "and"
                    | "for"
                    | "with"
                    | "how"
                    | "is"
                    | "where"
            )
        })
}

#[derive(Clone, Copy)]
pub(super) struct Hit {
    def: u32,
    name: u32,
    path: u32,
    phrase: bool,
}
pub(super) type Cache = HashMap<blake3::Hash, Vec<Hit>>;

fn compact_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn select(e: &Engine, q: &str, limit: usize) -> Vec<DefId> {
    // Treat a leading search verb as optional in a phrase. Otherwise
    // "find after context" can be dominated by unrelated find() methods.
    let phrase = compact_name(q);
    let without_verb = q.strip_prefix("find ").map(compact_name);
    let mut terms = BTreeMap::new();
    for word in words(q) {
        let bit = 1u32 << terms.len();
        terms.entry(word).or_insert(bit);
        if terms.len() == 32 {
            break;
        }
    }
    let mask = |s: &str| words(s).fold(0, |bits, w| bits | terms.get(&w).copied().unwrap_or(0));
    let g = e.graph();
    let mut hits = Vec::new();
    let mut counts = [0usize; 32];
    let mut total = 0;
    let mut old = e.matches.lock().unwrap_or_else(|err| err.into_inner());
    let mut cache = Cache::new();
    let mut prefix = blake3::Hasher::new();
    prefix
        .update(&(q.len() as u64).to_le_bytes())
        .update(q.as_bytes())
        .update(&[0]);
    for (index, f) in g.files.iter().enumerate() {
        if f.defs.is_empty() || f.skipped.is_some() {
            continue;
        }
        total += f.defs.len();
        let key = prefix
            .clone()
            .update(f.path.as_bytes())
            .update(&f.hash)
            .finalize();
        let local = old.remove(&key).unwrap_or_else(|| {
            let path = mask(&f.path);
            f.defs
                .iter()
                .enumerate()
                .filter_map(|(i, d)| {
                    let name = mask(f.str(d.name));
                    (name != 0).then(|| Hit {
                        phrase: {
                            let full = compact_name(f.str(d.name));
                            full == phrase || without_verb.as_ref() == Some(&full)
                        },
                        def: i as u32,
                        name,
                        path,
                    })
                })
                .collect()
        });
        for &h in &local {
            for (i, count) in counts.iter_mut().enumerate() {
                *count += usize::from(h.name & (1 << i) != 0)
            }
            hits.push((
                DefId {
                    file: index as u32,
                    def: h.def,
                },
                h,
            ));
        }
        if cache.len() < 4096 && local.len() <= 16 {
            cache.insert(key, local);
        }
    }
    *old = cache;
    drop(old);
    // Rare terms carry more weight. Reward new coverage on each pick and
    // discount repeated files, names and definitions too large for the budget.
    let weights = counts.map(|n| (((total + 1) as f64 / (n + 1) as f64).ln() + 1.0) * 100.0);
    let score = |mut bits: u32| {
        let mut value = 0;
        while bits != 0 {
            value += weights[bits.trailing_zeros() as usize] as u64;
            bits &= bits - 1;
        }
        value
    };
    let mut result: Vec<DefId> = Vec::new();
    let mut covered = 0;
    let mut first = 0;
    for _ in 0..(limit / 300).clamp(1, 6) {
        let best = hits
            .iter()
            .enumerate()
            .map(|(i, &(id, h))| {
                let d = g.def(id);
                let mut rank = 4 * score(h.name) + score(h.path) + 2 * score(h.name & !covered);
                if h.phrase {
                    rank *= 4;
                }
                if result.iter().any(|p| p.file == id.file) {
                    rank = rank * 3 / 4;
                }
                if result.iter().any(|p| g.name(*p) == g.name(id)) {
                    rank /= 2;
                }
                if d.end_line.saturating_sub(d.start_line) as usize > limit / 10 {
                    rank = rank * 2 / 3;
                }
                (rank, std::cmp::Reverse(i))
            })
            .max();
        let Some((rank, std::cmp::Reverse(i))) = best else {
            break;
        };
        if rank * 3 < first {
            break;
        }
        first = first.max(rank);
        let (id, h) = hits.swap_remove(i);
        result.push(id);
        covered |= h.name;
    }
    result
}

#[derive(Ord, PartialOrd, Eq, PartialEq, Debug)]
enum Effect {
    FileRead,
    FileWrite,
    Environment,
    Network,
}
fn effects(e: &Engine, targets: &[DefId]) -> BTreeSet<Effect> {
    let mut out = BTreeSet::new();
    for id in targets {
        let f = e.graph().file(id.file);
        for r in f
            .refs
            .iter()
            .filter(|r| r.from == Some(id.def) && r.kind == RefKind::Call)
        {
            out.insert(match f.str(r.name) {
                "read_to_string" | "readFile" | "readFileSync" | "ReadFile" => Effect::FileRead,
                "writeFile" | "writeFileSync" | "WriteFile" | "remove_file" => Effect::FileWrite,
                "getenv" | "Getenv" | "getenv_s" => Effect::Environment,
                "fetch" | "Dial" | "listen" | "connect" => Effect::Network,
                _ => continue,
            });
        }
    }
    out
}

type History<'a> = Option<(&'a str, &'a mut Seen)>;
fn context(e: &Engine, q: &str, limit: usize, history: History<'_>) -> Result<Page> {
    let names = find::split_names(e, &[q.into()]);
    // For lower-case prose, individual words may all be real symbols.
    // Commas and qualified names explicitly request a batch.
    let prose = names.len() > 1 && q.chars().all(|c| c.is_lowercase() || c.is_whitespace());
    if !prose && !names.is_empty() && names.len() <= 32 {
        let known = names
            .iter()
            .filter(|n| {
                e.graph().files.iter().any(|f| {
                    f.strings.find(n).is_some_and(|sym| {
                        f.defs
                            .iter()
                            .any(|d| d.name == sym && d.kind != crate::facts::Kind::Test)
                    })
                }) || (n.contains(['.', ':'])
                    && matches!(
                        query::resolve(e, n, false),
                        Ok(Lookup::Symbols(_) | Lookup::Inside(_))
                    ))
            })
            .count();
        // A batch for an edit often includes the name about to be added.
        // Preserve all existing targets and flag the unresolved names.
        if known == names.len() || (known > 0 && (q.contains(',') || known * 2 > names.len())) {
            return edit::find_edit(e, &names, None, limit, edit::Mode::Pack, history);
        }
    }
    let targets = select(e, q, limit);
    if targets.is_empty() {
        return hybrid(e, q, limit, history);
    }
    let g = e.graph();
    // When the phrase spells an identifier, use the same declaration,
    // overload and implementation handling as a packed symbol search.
    let best = g.name(targets[0]);
    let normalized = compact_name(best);
    if (normalized == compact_name(q)
        || q.strip_prefix("find ")
            .is_some_and(|s| compact_name(s) == normalized))
        && !g.defs_named(best, None).is_empty()
    {
        let mut page = edit::find_edit(
            e,
            &[best.to_owned()],
            None,
            limit,
            edit::Mode::Pack,
            history,
        )?;
        page.note("ranked name".into());
        return Ok(page);
    }
    let locations = targets
        .iter()
        .map(|&id| format!("{}:{}", g.file(id.file).path, g.def(id).line))
        .collect::<Vec<_>>();
    let mut page = edit::find_edit(e, &locations, None, limit, edit::Mode::Pack, history)?;
    let hints = effects(e, &targets);
    if !hints.is_empty() {
        page.note(format!("? effects {hints:?}"));
    }
    page.note("ranked candidates".into());
    Ok(page)
}

fn hybrid(e: &Engine, q: &str, limit: usize, mut history: History<'_>) -> Result<Page> {
    let g = e.graph();
    let mut page = Page::new(limit);
    let symbols = match query::resolve(e, q, false) {
        Ok(Lookup::Symbols(s)) => s,
        Ok(Lookup::Inside(s)) => vec![s],
        _ => vec![],
    };
    let mut occupied = BTreeSet::new();
    let mut guesses = BTreeSet::new();
    let selected = &symbols[..symbols.len().min(4)];
    // A busy interface must not crowd out its concrete implementations.
    // Number the groups so a use stays tied to its symbol even after batching.
    let group = |i: usize| {
        if selected.len() > 1 {
            format!(" [{}]", i + 1)
        } else {
            String::new()
        }
    };
    for (i, symbol) in selected.iter().enumerate() {
        for &id in symbol {
            if !page.line(&format!("def{} {}", group(i), place(g, id))) {
                page.note("more definitions".into());
                return Ok(page);
            }
            occupied.insert((id.file, g.def(id).line));
        }
    }
    let uses = if selected.is_empty() {
        vec![]
    } else {
        links::uses(g, selected)
    };
    for (i, edges) in uses.into_iter().enumerate() {
        let label = group(i);
        for edge in edges {
            let loc = (edge.file, edge.line);
            if edge.confidence == Confidence::Exact {
                occupied.insert(loc);
                if !page.line(&format!(
                    "  use{label} {}:{}",
                    shown(&g.file(edge.file).path),
                    edge.line
                )) {
                    page.note("more uses".into());
                    return Ok(page);
                }
            } else {
                guesses.insert(loc);
            }
        }
    }
    if symbols.len() > selected.len() {
        page.note("more definitions".into());
    }
    page.note("? = unverified, bounded search".into());
    for &(file, line) in guesses.difference(&occupied) {
        if !page.line(&format!("? link {}:{line}", shown(&g.file(file).path))) {
            return Ok(page);
        }
    }
    let mut files = g
        .files
        .iter()
        .enumerate()
        .filter(|(_, f)| f.skipped.is_none() && f.lang != Lang::Config)
        .collect::<Vec<_>>();
    files.sort_by_cached_key(|(i, f)| {
        (
            f.strings.find(q).is_none(),
            !f.path.contains(q),
            occupied
                .range((*i as u32, 0)..=(*i as u32, u32::MAX))
                .next()
                .is_none(),
        )
    });
    let mut left = 2 * 1024 * 1024;
    let mut seen = false;
    let mut found = !selected.is_empty();
    for (i, f) in files.into_iter().take(128) {
        if f.stamp.size > left {
            continue;
        }
        left -= f.stamp.size;
        let file = i as u32;
        let Some(text) = e.current(file) else {
            continue;
        };
        if !text.contains(q) {
            continue;
        }
        for (index, s) in crate::secrets::redact(&text).lines().enumerate() {
            let n = index as u32 + 1;
            if !s.contains(q) || occupied.contains(&(file, n)) || guesses.contains(&(file, n)) {
                continue;
            }
            found = true;
            let span = (n, n);
            let label = format!("? text {}:{n}", shown(&f.path));
            if history
                .as_ref()
                .is_some_and(|(id, h)| h.missing(e, id, file, span).is_empty())
            {
                seen = true;
                continue;
            }
            if page.line(&format!("{label} {}", s.trim())) {
                if let Some((id, h)) = &mut history {
                    h.record(e, id, file, span);
                }
            } else if !page.line(&label) {
                return Ok(page);
            }
        }
    }
    if !found {
        page.head("No match in search window");
    }
    if seen {
        page.note("seen lines skipped".into());
    }
    Ok(page)
}
