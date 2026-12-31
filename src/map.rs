//! `map`: the files and symbols that matter most.

use crate::Engine;
use crate::facts::*;
use crate::graph::{DefId, Graph};
use crate::lang::is_test_path;
use crate::render::*;
use anyhow::{Result, bail};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

/// Names defined more often than this say nothing about which file is meant.
const COMMON: usize = 12;
/// Longest line for one symbol.
const WIDTH: usize = 160;

/// How much each file and each definition is relied on by the rest.
pub struct Ranks {
    files: Vec<f64>,
    defs: FxHashMap<DefId, f64>,
}

/// Spreads weight along uses, as with links between web pages.
pub fn rank(g: &Graph) -> Ranks {
    let mut names = Names::default();
    for (i, file) in g.files.iter().enumerate() {
        for (d, def) in file.defs.iter().enumerate() {
            if def.kind != Kind::Test && !file.str(def.name).is_empty() {
                let id = DefId {
                    file: i as u32,
                    def: d as u32,
                };
                let key = (file.lang.family(), file.str(def.name));
                names.entry(key).or_default().push(id);
            }
        }
    }
    let links: Vec<Vec<(DefId, f64)>> = (0..g.files.len() as u32)
        .into_par_iter()
        .map(|file| links_from(g, file, &names))
        .collect();
    let own: Vec<f64> = g
        .files
        .iter()
        .map(|f| match is_test_path(&f.path) || is_aside(&f.path) {
            true => 0.1,
            false => 1.0,
        })
        .collect();
    let total = own.iter().sum::<f64>().max(1.0);
    let start: Vec<f64> = own.iter().map(|o| o / total).collect();
    let mut files = start.clone();
    for _ in 0..20 {
        let mut next: Vec<f64> = start.iter().map(|s| s * 0.15).collect();
        for (from, links) in links.iter().enumerate() {
            let sum: f64 = links.iter().map(|l| l.1).sum();
            for (def, weight) in links {
                next[def.file as usize] += 0.85 * files[from] * weight / sum;
            }
        }
        files = next;
    }
    // However much it is used, copied code is not what a map is for.
    for (rank, own) in files.iter_mut().zip(&own) {
        *rank *= own;
    }
    let mut defs: FxHashMap<DefId, f64> = FxHashMap::default();
    for (from, links) in links.iter().enumerate() {
        for (def, weight) in links {
            *defs.entry(*def).or_default() += own[from] * weight;
        }
    }
    Ranks { files, defs }
}

type Names<'g> = FxHashMap<(Lang, &'g str), Vec<DefId>>;

/// Definitions in other files that a file's names could mean.
fn links_from(g: &Graph, file: u32, names: &Names) -> Vec<(DefId, f64)> {
    let facts = g.file(file);
    let counts = crate::store::reference_counts(facts);
    let mut out = Vec::new();
    for &(sym, n) in counts.iter() {
        let defs = names.get(&(facts.lang.family(), facts.str(sym)));
        if let Some(defs) = defs.filter(|d| d.len() <= COMMON) {
            let weight = f64::from(n).sqrt() / defs.len() as f64;
            let others = defs.iter().filter(|d| d.file != file);
            out.extend(others.map(|d| (*d, weight)));
        }
    }
    out.sort_unstable_by_key(|(d, _)| *d);
    out
}

pub fn map(engine: &Engine, path: Option<&str>, limit: usize) -> Result<String> {
    let g = engine.graph();
    let wanted = path.map(|p| engine.relative(p)).filter(|p| !p.is_empty());
    let mut page = Page::new(limit);
    if let Some(file) = wanted.as_deref().and_then(|p| g.file_at(p)) {
        outline(g, &mut page, file);
        return Ok(page.finish());
    }
    let is_wanted = |file: &FileFacts| match &wanted {
        Some(dir) => {
            let rest = file.path.strip_prefix(dir.as_str());
            rest.is_some_and(|r| r.starts_with('/'))
        }
        None => true,
    };
    let files: Vec<(usize, &FileFacts)> = g
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| (i, &**f))
        .filter(|(_, f)| f.lang != Lang::Config && is_wanted(f))
        .collect();
    if files.is_empty() {
        let closed = engine.listing.closed_note();
        let closed = closed.map_or(String::new(), |note| format!("; {note}"));
        match wanted {
            Some(path) => bail!("no code in {}{closed}", shown(&path)),
            None => bail!("no code found in {}{closed}", engine.root().display()),
        }
    }
    let ranks = engine.ranks();
    let ids = by_weight(&files, ranks);
    page.head(&summary(&files, ids.len()));
    let total = ids.len();
    // More symbols always take more room, so look for the most that fit. No
    // line is shorter than eight bytes.
    let room = page.room();
    let ids = &ids[..total.min(room / 8)];
    let (mut lo, mut hi) = (0, ids.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        match cost(&listing(g, ranks, &ids[..mid])) <= room {
            true => lo = mid,
            false => hi = mid - 1,
        }
    }
    for line in listing(g, ranks, &ids[..lo]).lines() {
        page.line(line);
    }
    if total > lo {
        let left = count(total - lo, "symbol");
        page.note(format!("+{left}; map a folder or file for more"));
    }
    if let Some(skipped) = skipped(&files) {
        page.note(skipped);
    }
    if let Some(closed) = engine.listing.closed_note() {
        page.note(closed);
    }
    Ok(page.finish())
}

/// Top-level symbols outside of tests, the most relied on first.
fn by_weight(files: &[(usize, &FileFacts)], ranks: &Ranks) -> Vec<DefId> {
    let mut found: Vec<(f64, DefId)> = Vec::new();
    for (i, file) in files.iter().filter(|(_, f)| !is_test_path(&f.path)) {
        for (d, def) in file.defs.iter().enumerate() {
            let is_module = |p: u32| file.defs[p as usize].kind == Kind::Module;
            let name = file.str(def.name);
            let is_top = def.parent.is_none_or(is_module) && def.owner.is_none();
            if !is_top || name.is_empty() || matches!(def.kind, Kind::Test | Kind::Module) {
                continue;
            }
            let id = DefId {
                file: *i as u32,
                def: d as u32,
            };
            let used = ranks.defs.get(&id).copied().unwrap_or(0.0);
            let telling = match def.kind {
                k if k.is_type() => 2.0,
                k if k.is_callable() => 1.0,
                _ => 0.3,
            };
            let public = if name.starts_with('_') { 0.3 } else { 1.0 };
            found.push(((0.2 + used) * telling * public * ranks.files[*i], id));
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    found.into_iter().map(|f| f.1).collect()
}

fn summary(files: &[(usize, &FileFacts)], symbols: usize) -> String {
    let mut langs: Vec<(usize, &str)> = Vec::new();
    for (_, file) in files {
        let name = match file.lang {
            Lang::Rust => "Rust",
            Lang::Python => "Python",
            Lang::JavaScript => "JavaScript",
            Lang::TypeScript | Lang::Tsx => "TypeScript",
            Lang::Go => "Go",
            Lang::Java => "Java",
            Lang::C | Lang::Cpp => "C/C++",
            Lang::Config => continue,
        };
        match langs.iter_mut().find(|l| l.1 == name) {
            Some(lang) => lang.0 += 1,
            None => langs.push((1, name)),
        }
    }
    langs.sort_unstable_by(|a, b| b.cmp(a));
    let langs: Vec<String> = langs.iter().map(|(n, l)| format!("{n} {l}")).collect();
    format!("{} files, {}", langs.join(", "), count(symbols, "symbol"))
}

/// Files that were left out of the index, by reason.
fn skipped(files: &[(usize, &FileFacts)]) -> Option<String> {
    let mut reasons: Vec<(Skip, usize)> = Vec::new();
    for reason in files.iter().filter_map(|(_, f)| f.skipped) {
        match reasons.iter_mut().find(|r| r.0 == reason) {
            Some(known) => known.1 += 1,
            None => reasons.push((reason, 1)),
        }
    }
    reasons.sort_unstable();
    let parts = reasons.iter().map(|(r, n)| format!("{n} {}", r.label()));
    let parts: Vec<String> = parts.collect();
    (!parts.is_empty()).then(|| format!("not indexed: {}", parts.join(", ")))
}

/// Symbols under their files, the most used file first.
fn listing(g: &Graph, ranks: &Ranks, ids: &[DefId]) -> String {
    let mut ids = ids.to_vec();
    ids.sort_by(|a, b| {
        let rank = |id: &DefId| ranks.files[id.file as usize];
        rank(b).total_cmp(&rank(a)).then(a.cmp(b))
    });
    let mut out = String::new();
    for group in ids.chunk_by(|a, b| a.file == b.file) {
        out += &shown(&g.file(group[0].file).path);
        out.push('\n');
        for id in group {
            out += &emit(&entry(g, *id));
            out.push('\n');
        }
    }
    out
}

/// ` 28 class Store(Base)  get:33 put:40`
fn entry(g: &Graph, id: DefId) -> String {
    let def = g.def(id);
    let text = match def.signature.is_empty() {
        true => g.name(id),
        false => &def.signature,
    };
    let mut line = format!(" {} {}", def.line, cut(text, WIDTH));
    if !def.kind.is_type() {
        return line;
    }
    let mut gap = "  ";
    for member in g.members(id) {
        let is_shown = g.def(member).kind.is_callable() && !g.name(member).starts_with('_');
        if !is_shown || member.file != id.file {
            continue;
        }
        let part = format!("{gap}{}:{}", g.name(member), g.def(member).line);
        if line.len() + part.len() > WIDTH {
            line.push('…');
            break;
        }
        line += &part;
        gap = " ";
    }
    line
}

/// Everything defined in one file, in order.
fn outline(g: &Graph, page: &mut Page, index: u32) {
    let file = g.file(index);
    page.head(&shown(&file.path));
    if let Some(reason) = file.skipped {
        return page.note(format!("not indexed: {}", reason.label()));
    }
    let mut left = 0;
    for def in file.defs.iter().filter(|d| !file.str(d.name).is_empty()) {
        let depth = std::iter::successors(def.parent, |p| file.defs[*p as usize].parent).count();
        let text = match (def.kind, def.signature.is_empty()) {
            (Kind::Test, _) => format!("test \"{}\"", file.str(def.name)),
            (_, true) => file.str(def.name).to_string(),
            (_, false) => def.signature.clone(),
        };
        let line = format!("{}{} {}", " ".repeat(depth), def.line, cut(&text, WIDTH));
        left += usize::from(left > 0 || !page.line(&line));
    }
    if left > 0 {
        page.note(format!("+{}", count(left, "symbol")));
    }
}
