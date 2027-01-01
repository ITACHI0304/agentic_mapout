//! Finds the symbols that a name or a place refers to.

use crate::Engine;
use crate::eval::Eval;
use crate::facts::*;
use crate::graph::{DefId, Graph, parent_dir};
use crate::lang::is_test_path;
use crate::render::{count, place, shown};
use anyhow::{Result, bail};
use rustc_hash::FxHashSet;

/// Definitions that make up one symbol, the most telling one first.
pub type Symbol = Vec<DefId>;

pub enum Lookup {
    Symbols(Vec<Symbol>),
    /// A line inside of a definition rather than one that names it.
    Inside(Symbol),
    File(String),
}

/// Reads `name`, `Outer.name`, `module.name`, `path:line`, `path:name` or a path.
pub fn look_up(engine: &Engine, query: &str) -> Result<Lookup> {
    resolve(engine, query, true)
}

// Candidate searches have their own fallback. Avoid diagnostics that scan
// skipped files or construct a potentially expensive spelling suggestion.
pub(crate) fn resolve(engine: &Engine, query: &str, diagnostics: bool) -> Result<Lookup> {
    let g = engine.graph();
    let query = query.trim().trim_matches('`').trim_end_matches("()");
    if query.is_empty() {
        bail!("give a symbol name or path:line");
    }
    if let Some((path, rest)) = split_path(engine, query) {
        let Some(rest) = rest else {
            return Ok(Lookup::File(path));
        };
        let skipped = g.file_at(&path).and_then(|f| g.file(f).skipped);
        let number = rest.split(':').next().and_then(|n| n.parse::<u32>().ok());
        if let Some(line) = number {
            let Some(id) = engine.definition_around(&path, line) else {
                if let Some(reason) = skipped {
                    bail!(
                        "no symbol at {}:{line}; not indexed ({})",
                        shown(&path),
                        reason.label()
                    );
                }
                bail!("no symbol at {}:{line}", shown(&path));
            };
            let mut symbol = g.same_symbol(id);
            symbol.sort_by_key(|d| *d != id);
            return Ok(match engine.definition_at(&path, line) {
                Some(_) => Lookup::Symbols(vec![symbol]),
                None => Lookup::Inside(symbol),
            });
        }
        let mut found = named(g, rest);
        found.retain(|s| s.iter().any(|d| g.file(d.file).path == path));
        if found.is_empty() {
            if let Some(reason) = skipped {
                bail!(
                    "no `{rest}` in {}; not indexed ({})",
                    shown(&path),
                    reason.label()
                );
            }
            bail!("no `{rest}` in {}", shown(&path));
        }
        return Ok(Lookup::Symbols(found));
    }
    let mut found = named(g, query);
    if found.is_empty() {
        found = in_crate(g, query);
    }
    if found.is_empty() {
        if diagnostics {
            bail!(unknown(engine, query));
        }
        bail!("no symbol named `{query}`");
    }
    Ok(Lookup::Symbols(found))
}

/// Whether a text is a path here, perhaps followed by a line or name.
pub fn is_place(engine: &Engine, text: &str) -> bool {
    // What follows a path is one word. More words mean a list of names.
    split_path(engine, text.trim()).is_some_and(|(_, rest)| {
        !rest.is_some_and(|r| r.contains(|c: char| c.is_whitespace() || c == ','))
    })
}

/// Splits off a leading path of an indexed file.
fn split_path<'q>(engine: &Engine, query: &'q str) -> Option<(String, Option<&'q str>)> {
    let g = engine.graph();
    let whole = engine.relative(query);
    if g.file_at(&whole).is_some() {
        return Some((whole, None));
    }
    query.match_indices(':').find_map(|(at, _)| {
        let path = engine.relative(&query[..at]);
        let rest = query[at + 1..].trim_start_matches(':');
        g.file_at(&path).map(|_| (path, Some(rest)))
    })
}

fn segments(name: &str) -> Vec<&str> {
    let parts = name.split(['.', ':', '#', '/']).filter(|p| !p.is_empty());
    parts
        .skip_while(|p| matches!(*p, "crate" | "self"))
        .collect()
}

/// Symbols by name, where leading parts may be outer symbols or modules.
fn named(g: &Graph, query: &str) -> Vec<Symbol> {
    let wanted = segments(query);
    let Some(last) = wanted.last() else {
        return Vec::new();
    };
    let ids = g.defs_named(last, None).into_iter();
    symbols_of(g, ids.filter(|id| matches(g, *id, &wanted)))
}

/// What a Rust path that starts with the name of a crate here leads to.
fn in_crate(g: &Graph, query: &str) -> Vec<Symbol> {
    let parts: Vec<&str> = query.split("::").collect();
    let [name, path @ ..] = parts.as_slice() else {
        return Vec::new();
    };
    let mut found: Vec<DefId> = Vec::new();
    for root in g.crates_named(name) {
        found.extend(Eval::new(g).at_path(root, path));
    }
    symbols_of(g, found.into_iter())
}

fn symbols_of(g: &Graph, ids: impl Iterator<Item = DefId>) -> Vec<Symbol> {
    let mut seen: FxHashSet<DefId> = FxHashSet::default();
    let mut out: Vec<Symbol> = Vec::new();
    for id in ids {
        if g.def(id).kind == Kind::Test || seen.contains(&id) {
            continue;
        }
        let mut symbol = g.same_symbol(id);
        symbol.sort_by_key(|d| (g.def(*d).has(flag::DECL), *d));
        // Two prototypes of one body are one symbol.
        let shared = out
            .iter_mut()
            .find(|s| symbol.iter().any(|d| s.contains(d)));
        seen.extend(&symbol);
        match shared {
            Some(known) => {
                known.extend(symbol);
                known.sort_by_key(|d| (g.def(*d).has(flag::DECL), *d));
                known.dedup();
            }
            None => out.push(symbol),
        }
    }
    out.sort_by_key(|s| {
        let file = &g.file(s[0].file).path;
        (is_test_path(file), g.is_member(s[0]), s[0])
    });
    out
}

fn matches(g: &Graph, id: DefId, wanted: &[&str]) -> bool {
    let file = g.file(id.file);
    let name = file.qualified(id.def);
    let own: Vec<&str> = name.split('.').collect();
    let same = wanted.iter().rev().zip(own.iter().rev());
    let same = same.take_while(|(a, b)| a == b).count();
    let rest = &wanted[..wanted.len() - same];
    if rest.is_empty() {
        return true;
    }
    if same < own.len() {
        return false;
    }
    let stem = file.path.rsplit_once('.').map_or(&*file.path, |p| p.0);
    let dir = parent_dir(&file.path);
    [stem, dir].iter().any(|path| {
        let parts: Vec<&str> = path.split('/').collect();
        parts.ends_with(rest)
    })
}

/// What to say about a name that nothing here has.
fn unknown(engine: &Engine, query: &str) -> String {
    let g = engine.graph();
    let wanted = segments(query);
    let name = wanted.last().copied().unwrap_or(query);
    let mut text = format!("no symbol named `{query}`");
    let close = close_to(g, name);
    if !close.is_empty() {
        let places: Vec<String> = close.iter().map(|id| place(g, *id)).collect();
        text += &format!("; close: {}", places.join(", "));
    }
    if wanted.len() <= 1 {
        let mut files = g.files.iter().filter(|f| {
            // Counts are at hand where the references are not.
            let counts = || crate::store::reference_counts(f);
            let sym = f.strings.find(name);
            sym.is_some_and(|sym| counts().iter().any(|c| c.0 == sym))
        });
        let uses = files.by_ref().take(3).filter_map(|f| {
            let used = f.refs.iter().find(|r| f.str(r.name) == name)?;
            Some(format!("{}:{}", shown(&f.path), used.line))
        });
        let uses: Vec<String> = uses.collect();
        if !uses.is_empty() {
            text += &format!("; used but not defined here: {}", uses.join(", "));
            match files.count() {
                0 => {}
                more => text += &format!(", +{}", count(more, "more file")),
            }
        }
    }
    let needle = if wanted.len() <= 1 { name } else { query };
    if let Some(note) = engine.skipped_mentioning(needle) {
        text += &format!("; {note}");
    }
    text += &match close.first() {
        Some(id) => format!(
            "; next: find {}:{}",
            shown(&g.file(id.file).path),
            g.def(*id).line
        ),
        None => "; next: search the text for it".to_string(),
    };
    text
}

/// Up to five symbols with a similar name, the most similar first.
fn close_to(g: &Graph, name: &str) -> Vec<DefId> {
    let wanted = name.to_lowercase();
    let far = (wanted.chars().count() / 3).max(1);
    let mut seen = FxHashSet::default();
    let mut found: Vec<(usize, bool, &str, DefId)> = Vec::new();
    for (i, file) in g.files.iter().enumerate() {
        let is_test = is_test_path(&file.path);
        for (d, def) in file.defs.iter().enumerate() {
            let other = file.str(def.name);
            if other.is_empty() || def.kind == Kind::Test || !seen.insert(other) {
                continue;
            }
            let lower = other.to_lowercase();
            let contains = wanted.len() >= 3 && lower.len() >= 3;
            let contains = contains && (lower.contains(&wanted) || wanted.contains(&lower));
            let away = match contains {
                true => 1 + lower.len().abs_diff(wanted.len()) / 4,
                false => distance(&wanted, &lower, far),
            };
            if away <= far || contains {
                let id = DefId {
                    file: i as u32,
                    def: d as u32,
                };
                found.push((away, is_test, other, id));
            }
        }
    }
    found.sort_unstable();
    found.iter().take(5).map(|f| f.3).collect()
}

/// Edits between two words, or `far + 1` when there are more than `far`.
/// Swapping two neighbours is one edit, being the most common slip.
fn distance(a: &str, b: &str, far: usize) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a.len().abs_diff(b.len()) > far {
        return far + 1;
    }
    let mut before: Vec<usize> = Vec::new();
    let mut above: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let changed = above[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut best = changed.min(above[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(before[j - 2] + 1);
            }
            row.push(best);
        }
        before = std::mem::replace(&mut above, row);
    }
    above[b.len()].min(far + 1)
}
