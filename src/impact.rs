//! `impact`: what a change, or a change to one symbol, can reach.

use crate::Engine;
use crate::facts::*;
use crate::find::{
    COMPLETE_LINE, COUNTED, FULL, FULL_IF_SMALL, GUESSED_FILES, Next, Subject, choices, each,
    first_lines, lines_of, share,
};
use crate::git::{self, Change, Diff, Status};
use crate::graph::{Confidence, DefId, Edge, Graph};
use crate::lang::{extract, is_test_path, language_of};
use crate::links;
use crate::mentions::is_checked;
use crate::query::{Lookup, Symbol, look_up};
use crate::render::*;
use anyhow::{Result, anyhow, bail};
use rustc_hash::{FxHashMap, FxHashSet};

/// Callers whose own callers are looked up.
const WALKED: usize = 400;
/// Longest signature shown when it changed.
const WIDTH: usize = 160;

/// What each of the named symbols reaches, sharing the limit.
pub fn of_symbols(engine: &Engine, names: &[String], limit: usize) -> Result<String> {
    each(engine, names, limit, |name, limit| {
        of_symbol(engine, name, limit)
    })
}

fn of_symbol(engine: &Engine, name: &str, limit: usize) -> Result<String> {
    let g = engine.graph();
    let symbols = match look_up(engine, name)? {
        Lookup::File(path) => bail!("{} is a file; name a symbol", shown(&path)),
        Lookup::Inside(symbol) => vec![symbol],
        Lookup::Symbols(symbols) => symbols,
    };
    if symbols.len() > COUNTED {
        return Ok(choices(engine, &symbols, None, limit, Next::Impact));
    }
    let uses = links::uses(g, &symbols);
    let choose = || choices(engine, &symbols, Some(&uses), limit, Next::Impact);
    if symbols.len() > FULL_IF_SMALL.0 || limit < MIN_LIMIT * symbols.len() {
        return Ok(choose());
    }
    // A few namesakes are each answered, which saves asking again.
    let subjects = symbols.iter().zip(&uses);
    let subjects: Vec<(Subject, Reach)> = subjects
        .map(|(symbol, uses)| {
            let reach = Reach::new(
                g,
                std::slice::from_ref(symbol),
                vec![uses.clone()],
                Some(symbol[0].file),
            );
            (Subject::new(symbol, uses), reach)
        })
        .collect();
    let answer = |i: usize, limit| of_one(engine, &symbols[i], &subjects[i], limit);
    if symbols.len() > FULL {
        // More of them only when nothing has to be cut for it.
        let whole: Vec<String> = (0..symbols.len()).map(|i| answer(i, limit)).collect();
        return Ok(
            match whole.iter().map(|t| tokens(t)).sum::<usize>() <= limit {
                true => whole.concat(),
                false => choose(),
            },
        );
    }
    Ok(share(symbols.len(), limit, answer).concat())
}

fn of_one(
    engine: &Engine,
    symbol: &Symbol,
    (subject, reach): &(Subject, Reach),
    limit: usize,
) -> String {
    let g = engine.graph();
    let id = symbol[0];
    let mut page = Page::new(limit);
    page.head(&place(g, id));
    let all = &reach.direct[0];
    let mut direct = outside_tests(g, all);
    order(g, &mut direct, Some(id.file));
    match direct.is_empty() {
        true => page.head("no certain uses outside tests"),
        false => page.head(&format!("used {}x:", direct.len())),
    }
    let is_certain = reach.guesses.is_empty();
    let for_claim = match is_certain {
        true => COMPLETE_LINE.min(page.room() / 4),
        false => 0,
    };
    let reserve = reach.reserve(&page);
    let left = add_uses(
        &mut page,
        g,
        &direct,
        "",
        Detail::Names,
        usize::MAX,
        reserve + for_claim,
    );
    note_left(&mut page, left, "use");
    // Tests are listed by case, and further down.
    let scope = match all.len() > direct.len() {
        true => " outside tests",
        false => "",
    };
    // Uses through an alias are not followed here, so they end the claim.
    let is_checked = is_checked(g.file(id.file).lang.family());
    let is_shown = left.0 == 0 && is_certain && is_checked;
    let has_aliases = is_shown && subject.has_aliases(engine, all);
    subject.add_completeness(
        engine,
        &mut page,
        all,
        (is_shown, !has_aliases),
        scope,
        reserve,
    );
    reach.finish(g, &mut page, 0);
    page.finish()
}

/// Uses of the changed symbols, and what lies behind them.
struct Reach {
    /// Certain uses of each symbol.
    direct: Vec<Vec<Edge>>,
    /// Certain uses of the callers, outside of tests.
    second: Vec<Edge>,
    /// Test cases that get to a symbol in one step or two.
    tests: Vec<Edge>,
    /// Uses that only match by name. Nothing is concluded from them.
    guesses: Vec<Edge>,
    /// Callers that were not followed because there are too many.
    unfollowed: usize,
}

impl Reach {
    /// `direct` are the uses of each symbol.
    fn new(g: &Graph, symbols: &[Symbol], mut direct: Vec<Vec<Edge>>, home: Option<u32>) -> Reach {
        let is_guess = |e: &mut Edge| e.confidence == Confidence::Guess;
        let mut guesses: Vec<Edge> = direct
            .iter_mut()
            .flat_map(|edges| edges.extract_if(.., is_guess).collect::<Vec<_>>())
            .collect();
        guesses.sort_unstable_by_key(|e| (e.file, e.line));
        guesses.dedup_by_key(|e| (e.file, e.line));
        order(g, &mut guesses, home);
        let targets: FxHashSet<DefId> = symbols.iter().flatten().copied().collect();
        let first: Vec<Edge> = direct.iter().flatten().copied().collect();
        let mut callers: Vec<DefId> = first
            .iter()
            .filter(|e| !is_test(g, e))
            .filter_map(|e| caller(g, e))
            .filter(|c| !targets.contains(c))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        let unfollowed = callers.len().saturating_sub(WALKED);
        callers.truncate(WALKED);
        let callers: Vec<Symbol> = callers.iter().map(|c| g.same_symbol(*c)).collect();
        let known: FxHashSet<(u32, u32)> = first.iter().map(|e| (e.file, e.line)).collect();
        let mut second: Vec<Edge> = links::uses(g, &callers)
            .into_iter()
            .flatten()
            .filter(|e| e.confidence == Confidence::Exact && e.kind != RefKind::Import)
            .filter(|e| !known.contains(&(e.file, e.line)))
            .collect();
        second.sort_unstable_by_key(|e| (e.file, e.line));
        second.dedup_by_key(|e| (e.file, e.line));
        let is_case = |e: &&Edge| is_test(g, e) && e.kind != RefKind::Import;
        let mut tests: Vec<Edge> = first.iter().filter(is_case).copied().collect();
        tests.extend(second.iter().filter(is_case));
        // One place for each test case, however often it gets there.
        let mut seen = FxHashSet::default();
        tests.retain(|e| seen.insert((e.file, caller(g, e).ok_or(e.line))));
        tests.sort_by_key(|e| e.file);
        second.retain(|e| !is_test(g, e));
        order(g, &mut second, home);
        Reach {
            direct,
            second,
            tests,
            guesses,
            unfollowed,
        }
    }

    /// Bytes to keep free for the parts after the direct uses.
    fn reserve(&self, page: &Page) -> usize {
        let parts = usize::from(!self.second.is_empty()) + usize::from(!self.tests.is_empty());
        page.room() * parts / 4
    }

    fn finish(&self, g: &Graph, page: &mut Page, reserve: usize) {
        let half = |page: &Page| match self.tests.is_empty() {
            true => 0,
            false => page.room() / 2,
        };
        if !self.second.is_empty() {
            page.line("reached through those:");
            let reserve = half(page);
            let left = add_uses(
                page,
                g,
                &self.second,
                "",
                Detail::Names,
                usize::MAX,
                reserve,
            );
            note_left(page, left, "indirect use");
        }
        if !self.tests.is_empty() {
            page.line("tests:");
            let left = add_uses(page, g, &self.tests, "", Detail::Names, usize::MAX, 0);
            note_left(page, left, "test");
        }
        if self.unfollowed > 0 {
            page.note(format!("{} callers not followed", self.unfollowed));
        }
        if self.guesses.is_empty() {
            return;
        }
        let label = format!("+{} uncertain", count(self.guesses.len(), "use"));
        let files = by_file(&self.guesses).count();
        let places = first_lines(g, &self.guesses, GUESSED_FILES);
        let room = page.room().saturating_sub(reserve);
        let missing = page.list(&format!("{label}:"), &places, " ", room);
        match files - places.len() + missing {
            0 => {}
            left if missing == places.len() => {
                page.note(format!("{label} in {}", count(left, "file")));
            }
            left => page.note(format!("+{} with uncertain uses", count(left, "file"))),
        }
    }
}

pub(crate) fn is_test(g: &Graph, edge: &Edge) -> bool {
    let facts = g.file(edge.file);
    let parent = |def: &u32| facts.defs[*def as usize].parent;
    let mut around = std::iter::successors(edge.from, parent);
    is_test_path(&facts.path) || around.any(|def| facts.defs[def as usize].has(flag::TEST))
}

fn outside_tests(g: &Graph, edges: &[Edge]) -> Vec<Edge> {
    edges.iter().filter(|e| !is_test(g, e)).copied().collect()
}

/// The function or test case that a use sits in.
fn caller(g: &Graph, edge: &Edge) -> Option<DefId> {
    let facts = g.file(edge.file);
    let parent = |def: &u32| facts.defs[*def as usize].parent;
    let def = std::iter::successors(edge.from, parent).find(|def| {
        let kind = facts.defs[*def as usize].kind;
        kind.is_callable() || kind == Kind::Test
    })?;
    Some(DefId {
        file: edge.file,
        def,
    })
}

/// How a symbol changed.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Touch {
    Removed,
    Signature { was: String },
    Renamed { was: String },
    Body,
    Added,
}

impl Touch {
    fn order(&self) -> u8 {
        match self {
            Touch::Removed => 0,
            Touch::Signature { .. } => 1,
            Touch::Renamed { .. } => 2,
            Touch::Body => 3,
            Touch::Added => 4,
        }
    }
}

/// A symbol that differs between the two versions of a file.
struct Touched {
    touch: Touch,
    /// Where it is now; for a removed one, nowhere.
    id: Option<DefId>,
    name: String,
    path: String,
    kind: Kind,
    lang: Lang,
    member: bool,
}

/// What the difference between the files and a commit reaches.
pub fn of_changes(engine: &Engine, base: Option<&str>, limit: usize) -> Result<String> {
    let g = engine.graph();
    let diff = git::diff(engine.root(), base)
        .map_err(|e| anyhow!("{e:#}; `impact <name>` works without git"))?;
    let mut touched = Vec::new();
    let mut others: Vec<String> = Vec::new();
    let modules = diff.modules.iter().map(|(path, diff)| (&**path, diff));
    let changes = [("", &diff)].into_iter().chain(modules);
    let changes: Vec<(&str, &Diff, Change)> = changes
        .flat_map(|(module, diff)| {
            let changes = diff.changes.iter().cloned();
            changes.map(move |c| (module, diff, c.inside(module)))
        })
        .collect();
    for (module, diff, change) in &changes {
        // A skipped file still exists. An unavailable new version is not a deletion.
        if change.status != Status::Deleted
            && let Some(reason) = g.file_at(&change.path).and_then(|f| g.file(f).skipped)
        {
            let mut path = shown(&change.path).into_owned();
            if let Some(old) = &change.old_path {
                path += &format!(" (was {})", shown(old));
            }
            others.push(format!("{path} (not indexed: {})", reason.label()));
            continue;
        }
        let before = touched.len();
        compare(engine, change, module, diff.base.as_deref(), &mut touched);
        if touched.len() == before || change.status == Status::Renamed {
            let path = shown(&change.path);
            others.push(match (&change.old_path, change.status) {
                (Some(old), _) => format!("{path} (was {})", shown(old)),
                (_, Status::Deleted) => format!("{path} (deleted)"),
                _ => path.into_owned(),
            });
        }
    }
    let against = match (base, &diff.base) {
        (Some(base), _) => format!("changes since {base}"),
        (None, Some(_)) => "uncommitted changes".to_string(),
        (None, None) => "no commits yet, all files are new".to_string(),
    };
    let mut page = Page::new(limit);
    let uncompared = diff.uncompared.iter();
    let uncompared: Vec<String> = uncompared
        .map(|(path, why)| format!("{} ({why})", shown(path)))
        .collect();
    let add_uncompared = |page: &mut Page| {
        let left = page.list("not compared:", &uncompared, ", ", page.room());
        if left > 0 {
            page.note(format!("+{left} not compared"));
        }
    };
    if changes.is_empty() {
        page.head(&format!("{against}: none"));
        add_uncompared(&mut page);
        return Ok(page.finish());
    }
    page.head(&format!(
        "{against}: {}, {}",
        count(changes.len(), "file"),
        count(touched.len(), "symbol")
    ));
    add_uncompared(&mut page);
    touched.sort_by_key(|t| {
        let is_test = t.kind == Kind::Test || is_test_path(&t.path);
        (t.touch.order(), is_test)
    });
    let split = touched.partition_point(|t| t.touch != Touch::Added);
    let (changed, added) = touched.split_at(split);
    let symbols: Vec<Symbol> = changed
        .iter()
        .map(|t| t.id.map_or_else(Vec::new, |id| g.same_symbol(id)))
        .collect();
    let reach = Reach::new(g, &symbols, links::uses(g, &symbols), None);
    let for_added = if added.is_empty() { 0 } else { page.room() / 8 };
    let reserve = reach.reserve(&page) + for_added;
    let mut left = 0;
    for (i, (t, uses)) in changed.iter().zip(&reach.direct).enumerate() {
        let room = page.room().saturating_sub(reserve);
        let fits = left == 0 && add_touched(g, &mut page, t, uses, room, changed.len() - i);
        left += usize::from(!fits);
    }
    if left > 0 {
        page.note(format!("+{}", count(left, "changed symbol")));
    }
    let added: Vec<DefId> = added.iter().filter_map(|t| t.id).collect();
    let room = page.room().saturating_sub(reach.reserve(&page));
    let left = page.list("added", &places(g, u32::MAX, &added), ", ", room);
    if left > 0 {
        page.note(format!("+{left} added"));
    }
    let for_others = if others.is_empty() {
        0
    } else {
        page.room() / 4
    };
    reach.finish(g, &mut page, for_others);
    let room = page.room();
    let left = page.list("other files:", &others, ", ", room);
    if left > 0 {
        page.note(format!("+{}", count(left, "other file")));
    }
    Ok(page.finish())
}

/// One changed symbol with its uses, if at least the symbol fits in `room`.
fn add_touched(
    g: &Graph,
    page: &mut Page,
    t: &Touched,
    uses: &[Edge],
    room: usize,
    remaining: usize,
) -> bool {
    let at = match t.id {
        Some(id) => place(g, id),
        None => format!("{} from {}", t.name, shown(&t.path)),
    };
    let head = match &t.touch {
        Touch::Removed => format!("removed {at}"),
        Touch::Signature { was } => {
            let now = t.id.map_or("", |id| &g.def(id).signature);
            format!(
                "signature changed: {at}\n was {}\n now {}",
                cut(was, WIDTH),
                cut(now, WIDTH)
            )
        }
        Touch::Renamed { was } => format!("renamed {was} to {at}"),
        Touch::Body => format!("body changed: {at}"),
        Touch::Added => format!("added {at}"),
    };
    let size = cost(&head);
    if size > room || !page.line(&head) {
        return false;
    }
    // Leave something for the symbols still to come.
    let share = (room - size) / remaining.min(6);
    let old_name = match &t.touch {
        Touch::Removed => Some(&t.name),
        Touch::Renamed { was } => Some(was),
        _ => None,
    };
    if let Some(name) = old_name {
        let name = name.rsplit('.').next().unwrap_or(name);
        let lost = links::dangling(g, name, t.lang.family(), t.member);
        add_short_uses(g, page, " still named in", &lost, share);
    }
    add_short_uses(g, page, " used in", &outside_tests(g, uses), share);
    true
}

/// Uses on one line.
fn add_short_uses(g: &Graph, page: &mut Page, label: &str, uses: &[Edge], bytes: usize) {
    let mut parts = Vec::new();
    let mut uses = uses.to_vec();
    order(g, &mut uses, None);
    for group in by_file(&uses) {
        let path = shown(&g.file(group[0].file).path);
        // The import says nothing more once a use is known.
        let is_use = |e: &&Edge| e.kind != RefKind::Import;
        let real: Vec<Edge> = group.iter().filter(is_use).copied().collect();
        let group = if real.is_empty() { group } else { &real };
        let uses: Vec<String> = uses_in_file(g, group).into_iter().map(|u| u.0).collect();
        parts.push(format!("{path}: {}", uses.join(", ")));
    }
    let left = page.list(label, &parts, "; ", bytes);
    if left > 0 {
        let place = if left == parts.len() { label } else { " and" };
        page.line(&format!("{place} {}", count(left, "more file")));
    }
}

/// Finds the symbols that differ in one file.
fn compare(
    engine: &Engine,
    change: &Change,
    module: &str,
    base: Option<&str>,
    out: &mut Vec<Touched>,
) {
    let g = engine.graph();
    let old_path = change.old_path.as_deref().unwrap_or(&change.path);
    let commit = base.filter(|_| change.status != Status::Added);
    let old = commit.and_then(|commit| {
        let lang = language_of(old_path).filter(|l| *l != Lang::Config)?;
        let inner = old_path.strip_prefix(module)?.trim_start_matches('/');
        let bytes = git::old_file(&engine.root().join(module), commit, inner).ok()?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Some((extract(old_path, lang, &bytes), text))
    });
    let file = g.file_at(&change.path).filter(|f| {
        let facts = g.file(*f);
        change.status != Status::Deleted && facts.lang != Lang::Config && facts.skipped.is_none()
    });
    let new = file.and_then(|f| Some((f, engine.current(f)?)));
    let before = old.as_ref().map(|(facts, text)| Version { facts, text });
    let mut old_defs: FxHashMap<Key, u32> = before.iter().flat_map(|v| v.ordered()).collect();
    if let Some((file, text)) = &new {
        let after = Version {
            facts: g.file(*file),
            text,
        };
        let mut added = Vec::new();
        for (key, def) in after.ordered() {
            match (old_defs.remove(&key), &before) {
                (Some(old), Some(before)) => {
                    let touch = before.difference(old, &after, def);
                    out.extend(touch.map(|t| after.touched(t, *file, def)));
                }
                _ => added.push(def),
            }
        }
        for def in added {
            // The same text under another name is a rename.
            let twin = before.as_ref().and_then(|before| {
                let is_twin = |old: &u32| before.is_renamed(*old, &after, def);
                let key = old_defs
                    .iter()
                    .filter(|(_, d)| is_twin(d))
                    .min_by_key(|(_, d)| **d);
                key.map(|(k, _)| k.clone())
            });
            let touch = match twin {
                Some(key) => {
                    old_defs.remove(&key);
                    Touch::Renamed { was: key.0 }
                }
                None => Touch::Added,
            };
            out.push(after.touched(touch, *file, def));
        }
    }
    let Some(before) = &before else { return };
    let mut removed: Vec<u32> = old_defs.into_values().collect();
    removed.sort_unstable();
    for def in &removed {
        let d = &before.facts.defs[*def as usize];
        // Members go with their type.
        if d.parent.is_some_and(|p| removed.contains(&p)) {
            continue;
        }
        let in_type = |p: u32| before.facts.defs[p as usize].kind.is_type();
        out.push(Touched {
            touch: Touch::Removed,
            id: None,
            name: before.facts.qualified(*def),
            path: old_path.to_string(),
            kind: d.kind,
            lang: before.facts.lang,
            member: d.owner.is_some() || d.parent.is_some_and(in_type),
        });
    }
}

/// A definition by name and kind, and its place among others like it.
type Key = (String, Kind, usize);

/// One state of a file.
struct Version<'a> {
    facts: &'a FileFacts,
    text: &'a str,
}

impl Version<'_> {
    fn ordered(&self) -> Vec<(Key, u32)> {
        let mut seen: FxHashMap<(String, Kind), usize> = FxHashMap::default();
        let mut out = Vec::new();
        for (i, def) in self.facts.defs.iter().enumerate() {
            if self.facts.str(def.name).is_empty() {
                continue;
            }
            let name = self.facts.qualified(i as u32);
            let nth = seen.entry((name.clone(), def.kind)).or_default();
            out.push(((name, def.kind, *nth), i as u32));
            *nth += 1;
        }
        out
    }

    /// Lines of a definition without those of the definitions inside it.
    fn own_text(&self, def: u32) -> String {
        let d = &self.facts.defs[def as usize];
        let inner: Vec<(u32, u32)> = self
            .facts
            .defs
            .iter()
            .filter(|c| c.parent == Some(def) && !self.facts.str(c.name).is_empty())
            .map(|c| (c.start_line, c.end_line))
            .filter(|span| *span != (d.start_line, d.end_line))
            .collect();
        let text = lines_of(self.text, d.start_line, d.end_line);
        let lines = (d.start_line..).zip(text.lines());
        let own = lines.filter(|(n, _)| !inner.iter().any(|(a, b)| (a..=b).contains(&n)));
        let own: Vec<&str> = own.map(|(_, l)| l.trim_end()).collect();
        own.join("\n")
    }

    /// How definition `old` here differs from `new` in the later version.
    fn difference(&self, old: u32, later: &Version, new: u32) -> Option<Touch> {
        let was = &self.facts.defs[old as usize].signature;
        if *was != later.facts.defs[new as usize].signature {
            return Some(Touch::Signature { was: was.clone() });
        }
        (self.own_text(old) != later.own_text(new)).then_some(Touch::Body)
    }

    fn is_renamed(&self, old: u32, later: &Version, new: u32) -> bool {
        let (was, now) = (
            &self.facts.defs[old as usize],
            &later.facts.defs[new as usize],
        );
        // One line is too little to tell.
        let comparable = was.kind == now.kind && now.end_line > now.start_line;
        let (was, now) = (self.facts.def_name(old), later.facts.def_name(new));
        comparable && self.own_text(old).replace(was, now) == later.own_text(new)
    }

    fn touched(&self, touch: Touch, file: u32, def: u32) -> Touched {
        let d = &self.facts.defs[def as usize];
        let in_type = |p: u32| self.facts.defs[p as usize].kind.is_type();
        Touched {
            touch,
            id: Some(DefId { file, def }),
            name: self.facts.qualified(def),
            path: self.facts.path.clone(),
            kind: d.kind,
            lang: self.facts.lang,
            member: d.owner.is_some() || d.parent.is_some_and(in_type),
        }
    }
}
