//! `find`: where a symbol is, what it looks like and what uses it.

use crate::Engine;
use crate::facts::*;
use crate::graph::{Confidence, DefId, Edge, Graph, parent_dir};
use crate::lang::is_test_path;
use crate::links;
use crate::mentions::{Mentions, account};
use crate::proof::Proof;
use crate::query::{Lookup, Symbol, is_place, look_up};
use crate::render::*;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::cell::{Cell, OnceCell};
use std::cmp::Reverse;

/// Symbols of one name that are each answered in full.
pub(crate) const FULL: usize = 2;
/// And up to how many while they are used no more than this in total.
pub(crate) const FULL_IF_SMALL: (usize, usize) = (4, 12);
/// Symbols of one name that are listed to choose from.
const CHOICES: usize = 15;
/// Other names of a symbol whose uses are listed as well.
const ALIASES: usize = 5;
/// Bytes to keep free for the line about guesses.
const GUESS_LINE: usize = 120;
/// Bytes for saying whether the list of uses is complete.
pub(crate) const COMPLETE_LINE: usize = 160;
/// Tokens for saying how many names were too many.
const NOT_ANSWERED: usize = 10;
/// Lines without a proven link that are shown with their code.
const UNLINKED: usize = 8;
/// Symbols of one name whose uses are counted to find the one that is meant.
pub(crate) const COUNTED: usize = 200;
/// Files with guesses that are listed when nothing better is known.
pub(crate) const GUESSED_FILES: usize = 15;

#[derive(Clone, Copy, Debug)]
pub struct FindOptions {
    /// Print the source too.
    pub body: bool,
    /// List uses that only match by name.
    pub guesses: bool,
    pub limit: usize,
}

impl FindOptions {
    /// Source needs more room than a list of uses.
    pub fn default_limit(body: bool) -> usize {
        if body { 1500 } else { 1000 }
    }
}

/// Answers for each name, sharing the limit.
pub fn find(engine: &Engine, names: &[String], options: FindOptions) -> Result<String> {
    each(engine, names, options.limit, |name, limit| {
        find_one(engine, name, FindOptions { limit, ..options })
    })
}

/// The answers for several names in one, or the only one as it is.
pub(crate) fn each(
    engine: &Engine,
    names: &[String],
    limit: usize,
    answer: impl Fn(&str, usize) -> Result<String>,
) -> Result<String> {
    let names = split_names(engine, names);
    if let [name] = names.as_slice() {
        return answer(name, limit);
    }
    if names.is_empty() {
        bail!("give a symbol name or path:line");
    }
    let limit = limit.max(MIN_LIMIT);
    // Each answer is followed by an empty line, and the last by a note.
    let answered = ((limit - NOT_ANSWERED) / (MIN_LIMIT + 1)).clamp(1, names.len());
    let mut note = String::new();
    if answered < names.len() {
        note = format!("+{} not answered\n", count(names.len() - answered, "name"));
    }
    let is_known = Cell::new(false);
    let room = limit - NOT_ANSWERED - answered;
    let texts = share(answered, room, |i, limit| match answer(&names[i], limit) {
        Ok(text) => {
            is_known.set(true);
            emit(&text)
        }
        Err(error) => format!(
            "{}\n",
            cut_cost(
                &emit(&format!("{error:#}")),
                (limit.saturating_mul(7) / 2).saturating_sub(1)
            )
        ),
    });
    let out = texts.join("\n") + &note;
    match is_known.get() {
        true => Ok(out),
        false => bail!(out.trim_end().to_string()),
    }
}

/// Names separated by spaces or commas, unless the whole is a place.
pub(crate) fn split_names(engine: &Engine, names: &[String]) -> Vec<String> {
    let split = |names: &String| -> Vec<String> {
        if is_place(engine, names) {
            return vec![names.clone()];
        }
        let parts = names.split(|c: char| c.is_whitespace() || c == ',');
        let parts = parts.filter(|p| !p.is_empty());
        parts.map(str::to_string).collect()
    };
    names.iter().flat_map(split).collect()
}

fn find_one(engine: &Engine, query: &str, options: FindOptions) -> Result<String> {
    let g = engine.graph();
    let symbols = match look_up(engine, query)? {
        Lookup::File(path) => return crate::map::map(engine, Some(&path), options.limit),
        Lookup::Inside(symbol) => vec![symbol],
        Lookup::Symbols(symbols) => symbols,
    };
    let next = Next::Find;
    if symbols.len() > COUNTED {
        return Ok(choices(engine, &symbols, None, options.limit, next));
    }
    let all_uses = links::uses(g, &symbols);
    if let Some(main) = dominant(&all_uses) {
        return Ok(main_and_others(engine, &symbols, &all_uses, main, options));
    }
    let used: usize = all_uses.iter().map(|u| certain(u)).sum();
    let is_small = symbols.len() <= FULL_IF_SMALL.0 && used <= FULL_IF_SMALL.1;
    // Tiny limits leave room for fewer answers than there are symbols.
    if (symbols.len() > FULL && !is_small) || options.limit < MIN_LIMIT * symbols.len() {
        return Ok(choices(
            engine,
            &symbols,
            Some(&all_uses),
            options.limit,
            next,
        ));
    }
    let subjects = symbols.iter().zip(&all_uses);
    let subjects: Vec<Subject> = subjects.map(|(s, u)| Subject::new(s, u)).collect();
    let texts = share(subjects.len(), options.limit, |i, limit| {
        describe(engine, &subjects[i], FindOptions { limit, ..options })
    });
    Ok(texts.concat())
}

/// Lets several answers share a limit. Each gets what it needs if that is less
/// than its part, and the others get more for it.
pub(crate) fn share(
    answers: usize,
    limit: usize,
    answer: impl Fn(usize, usize) -> String,
) -> Vec<String> {
    let mut texts: Vec<String> = (0..answers).map(|i| answer(i, limit)).collect();
    // Rounded up for each, as each is counted on its own.
    let mut left = limit;
    let mut order: Vec<usize> = (0..answers).collect();
    order.sort_by_key(|i| tokens(&texts[*i]));
    for (done, i) in order.into_iter().enumerate() {
        let part = left / (answers - done);
        if tokens(&texts[i]) > part {
            texts[i] = answer(i, part);
        }
        left = left.saturating_sub(tokens(&texts[i]));
    }
    texts
}

fn certain(uses: &[Edge]) -> usize {
    let is_exact = |e: &&Edge| e.confidence == Confidence::Exact;
    uses.iter().filter(is_exact).count()
}

/// The symbol that a name most likely means, if its use leaves little doubt.
fn dominant(uses: &[Vec<Edge>]) -> Option<usize> {
    let counts: Vec<usize> = uses.iter().map(|u| certain(u)).collect();
    let main = (0..counts.len()).max_by_key(|i| (counts[*i], usize::MAX - i))?;
    let others = counts.iter().enumerate().filter(|(i, _)| *i != main);
    let next = others.map(|(_, n)| *n).max()?;
    (counts[main] >= 5 && counts[main] >= next * 10).then_some(main)
}

/// The main symbol in full and a line for each of the others.
fn main_and_others(
    engine: &Engine,
    symbols: &[Symbol],
    uses: &[Vec<Edge>],
    main: usize,
    options: FindOptions,
) -> String {
    let g = engine.graph();
    let mut others: Vec<(&Symbol, usize)> = symbols
        .iter()
        .zip(uses)
        .map(|(s, u)| (s, certain(u)))
        .collect();
    others.remove(main);
    others.sort_by_key(|(_, n)| usize::MAX - n);
    let most = options.limit.saturating_mul(7) / 8;
    let mut tail = String::new();
    let mut left = 0;
    for (symbol, n) in &others {
        let line = format!("other: {}, {}\n", place(g, symbol[0]), count(*n, "use"));
        match left == 0 && cost(&tail) + cost(&line) <= most {
            true => tail += &line,
            false => left += 1,
        }
    }
    if left > 0 {
        tail += &format!("+{} of this name\n", count(left, "symbol"));
    }
    let tail = emit(&tail);
    let options = FindOptions {
        limit: options.limit.max(MIN_LIMIT).saturating_sub(tokens(&tail)),
        ..options
    };
    if options.limit < MIN_LIMIT {
        return choices(engine, symbols, Some(uses), MIN_LIMIT, Next::Find);
    }
    describe(engine, &Subject::new(&symbols[main], &uses[main]), options) + &tail
}

/// What to call with one of several symbols.
#[derive(Clone, Copy)]
pub enum Next {
    Find,
    Impact,
}

/// The symbols that an ambiguous name can mean, those most likely meant first,
/// and the call that names one.
pub fn choices(
    engine: &Engine,
    symbols: &[Symbol],
    uses: Option<&[Vec<Edge>]>,
    limit: usize,
    next: Next,
) -> String {
    let g = engine.graph();
    let mut page = Page::new(limit);
    page.head(&format!("{} symbols match:", symbols.len()));
    let mut order: Vec<usize> = (0..symbols.len()).collect();
    let used = |i: usize| uses.and_then(|u| u.get(i)).map_or(0, |u| certain(u));
    order.sort_by_key(|i| {
        let far = distance(&g.file(symbols[*i][0].file).path, None);
        (far >= ASIDE_FROM, Reverse(used(*i)))
    });
    let mut left = symbols.len();
    for i in order.iter().take(CHOICES) {
        let id = symbols[*i][0];
        let mut line = place(g, id);
        if let Some(all) = uses.and_then(|u| u.get(*i)) {
            line += &format!(", {}", count(used(*i), "use"));
            if all.len() > used(*i) {
                line += &format!(" +{}?", all.len() - used(*i));
            }
        }
        let signature = &g.def(id).signature;
        if !signature.is_empty() {
            line += &format!(": {}", cut(signature, 80));
        }
        if !page.line(&line) {
            break;
        }
        left -= 1;
    }
    if left > 0 {
        page.note(format!("+{left} more"));
    }
    if let Some(first) = order.first().map(|i| symbols[*i][0]) {
        let call = match next {
            Next::Find => "find",
            Next::Impact => "impact",
        };
        let place = format!("{}:{}", shown(&g.file(first.file).path), g.def(first).line);
        page.note(format!("name one by its place, as in: {call} {place}"));
    }
    page.finish()
}

/// A symbol to describe, perhaps more than once until the answer fits.
pub(crate) struct Subject<'a> {
    symbol: &'a Symbol,
    uses: &'a [Edge],
    mentions: OnceCell<Option<Mentions>>,
    aliases: OnceCell<Vec<Alias>>,
}

/// Another name for a symbol, given by an assignment or a type alias.
struct Alias {
    symbol: Symbol,
    uses: Vec<Edge>,
    mentions: Option<Mentions>,
}

impl<'a> Subject<'a> {
    pub(crate) fn new(symbol: &'a Symbol, uses: &'a [Edge]) -> Self {
        Subject {
            symbol,
            uses,
            mentions: OnceCell::new(),
            aliases: OnceCell::new(),
        }
    }

    fn aliases(&self, engine: &Engine, exact: &[Edge]) -> &[Alias] {
        self.aliases
            .get_or_init(|| aliases(engine, self.symbol, exact))
    }

    /// Whether some use goes by a name that an assignment gave the symbol.
    pub(crate) fn has_aliases(&self, engine: &Engine, exact: &[Edge]) -> bool {
        !self.aliases(engine, exact).is_empty()
    }

    /// Says that the uses are complete, or what else has the name. Asked only
    /// when all of them are certain and shown. `scope` limits the claim.
    pub(crate) fn add_completeness(
        &self,
        engine: &Engine,
        page: &mut Page,
        exact: &[Edge],
        (is_shown, are_aliases_shown): (bool, bool),
        scope: &str,
        reserve: usize,
    ) {
        let g = engine.graph();
        let name = g.name(self.symbol[0]);
        let skipped = engine.skipped_mentioning(name);
        let is_whole = is_shown && skipped.is_none();
        if let Some(note) = skipped {
            page.note(note);
        }
        let find_all = || account(engine, self.symbol, &implementations(g, self.symbol), exact);
        if is_whole && let Some(mentions) = self.mentions.get_or_init(find_all) {
            let aliases = (self.aliases(engine, exact), are_aliases_shown);
            add_mentions(engine, page, name, mentions, aliases, scope, reserve);
        }
    }
}

fn describe(engine: &Engine, subject: &Subject, options: FindOptions) -> String {
    let g = engine.graph();
    let symbol = subject.symbol;
    let mut page = Page::new(options.limit);
    let id = symbol[0];
    let def = g.def(id);
    let file = g.file(id.file);
    let mut span = format!("{}:{}", shown(&file.path), def.line);
    if def.end_line > def.line {
        span += &format!("-{}", def.end_line);
    }
    page.head(&format!("{}  {span}", title(file, id.def)));
    let quarter = page.room() / 4;
    match options.body {
        true => add_body(engine, &mut page, id),
        false if !def.signature.is_empty() => page.head(&signature(engine, id)),
        false => {}
    }
    let elsewhere: Vec<String> = symbol[1..]
        .iter()
        .map(|d| match d.file == id.file {
            true => g.def(*d).line.to_string(),
            false => format!("{}:{}", shown(&g.file(d.file).path), g.def(*d).line),
        })
        .collect();
    page.list("also at", &elsewhere, ", ", quarter);
    let parents = links::overridden(g, symbol);
    let parents: Vec<String> = parents.iter().map(|d| place(g, *d)).collect();
    page.list("overrides", &parents, ", ", quarter);
    let implementations = implementations(g, symbol);
    let places: Vec<String> = implementations.iter().map(|d| place(g, *d)).collect();
    let missing = page.list("implemented by", &places, ", ", quarter);
    if missing > 0 {
        page.note(format!("+{}", count(missing, "implementation")));
    }
    if def.kind.is_type() && !options.body {
        let missing = page.list("members", &members(g, id), " ", quarter);
        if missing > 0 {
            page.note(format!("+{}", count(missing, "member")));
        }
    }
    let callees = match def.kind.is_callable() && !options.body {
        true => called(g, id),
        false => Vec::new(),
    };
    // A few uses less are a fair price for what the symbol itself calls.
    let length = callees.iter().map(|c| cost(c) + 2).sum::<usize>() + 8;
    let kept = if callees.is_empty() {
        0
    } else {
        length.min(quarter)
    };
    add_edges(engine, &mut page, subject, options.guesses, kept);
    let missing = page.list("calls", &callees, ", ", quarter);
    if missing > 0 {
        page.note(format!("+{}", count(missing, "call")));
    }
    page.finish()
}

/// Functions and types that a function uses for certain.
fn called(g: &Graph, id: DefId) -> Vec<String> {
    let mut used = links::used_by(g, id);
    used.retain(|u| {
        let kind = g.def(*u).kind;
        kind.is_callable() || (kind.is_type() && kind != Kind::Type)
    });
    places(g, id.file, &used)
}

/// The whole signature, of which the index only keeps the start.
fn signature(engine: &Engine, id: DefId) -> String {
    let g = engine.graph();
    let def = g.def(id);
    let kept = &def.signature;
    let Some(start) = kept.strip_suffix('…').or_else(|| kept.strip_suffix("...")) else {
        return kept.clone();
    };
    let text = engine.current(id.file).unwrap_or_default();
    let text = emit(&lines_of(&text, def.line, def.sig_end_line));
    let mut whole = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Written over several lines, brackets stand alone.
    for (wide, tight) in [
        ("( ", "("),
        ("[ ", "["),
        (", )", ")"),
        (" )", ")"),
        (" ]", "]"),
    ] {
        whole = whole.replace(wide, tight);
    }
    let whole = whole.trim_end_matches(['{', ':', ' ']);
    // Without the same beginning this is not the text that was cut.
    let begins = start.chars().take(20).collect::<String>();
    match whole.find(&begins) {
        Some(at) => whole[at..].to_string(),
        None => kept.clone(),
    }
}

fn members(g: &Graph, id: DefId) -> Vec<String> {
    let members = g.members(id).into_iter();
    let members = members.filter(|m| !g.name(*m).is_empty());
    let show = |m: DefId| match m.file == id.file {
        true => format!("{}:{}", g.name(m), g.def(m).line),
        false => format!(
            "{}@{}:{}",
            g.name(m),
            shown(&g.file(m.file).path),
            g.def(m).line
        ),
    };
    members.map(show).collect()
}

/// Members of classes that carry out an interface's or trait's member.
fn implementations(g: &Graph, symbol: &Symbol) -> Vec<DefId> {
    let holder = g.holder(symbol[0]).filter(|h| {
        matches!(g.def(*h).kind, Kind::Interface | Kind::Trait) && g.is_member(symbol[0])
    });
    let Some(holder) = holder else {
        return Vec::new();
    };
    let mut out = g.implementing_members(holder, g.name(symbol[0]));
    out.sort_unstable();
    out.dedup();
    out
}

fn add_body(engine: &Engine, page: &mut Page, id: DefId) {
    let g = engine.graph();
    let (def, path) = (g.def(id), &g.file(id.file).path);
    let Some(text) = engine.current(id.file) else {
        return page.head(&def.signature);
    };
    // Credentials can span lines, so remove them before cutting any off.
    let text = crate::secrets::redact(&text);
    let text = emit(&lines_of(&text, def.start_line, def.end_line));
    for (at, line) in (def.start_line..).zip(text.lines()) {
        // The number shows where to edit, and that the line is source.
        if !page.line(&format!("{at}|{line}")) {
            return page.note(format!("rest at {}:{at}-{}", shown(path), def.end_line));
        }
    }
}

/// Lines `first` to `last` of a text.
pub fn lines_of(text: &str, first: u32, last: u32) -> String {
    let skipped = first.max(1) as usize - 1;
    let lines = text.lines().take(last as usize).skip(skipped);
    lines.collect::<Vec<_>>().join("\n")
}

/// Certain uses first. Guesses are only counted unless there is nothing else
/// or they were asked for.
fn add_edges(engine: &Engine, page: &mut Page, subject: &Subject, guesses: bool, reserve: usize) {
    let g = engine.graph();
    let Subject { symbol, uses, .. } = subject;
    let id = symbol[0];
    let (home, name) = (id.file, g.name(id));
    let (mut exact, mut guessed): (Vec<Edge>, Vec<Edge>) =
        uses.iter().partition(|e| e.confidence == Confidence::Exact);
    order(g, &mut exact, Some(home));
    let aliases = subject.aliases(engine, &exact);
    let for_aliases: usize = aliases.iter().map(|a| alias_length(g, a)).sum();
    let for_aliases = for_aliases.min(page.room() / 3);
    let last_line = match guessed.is_empty() {
        true => COMPLETE_LINE,
        false => GUESS_LINE,
    };
    let kept = (reserve + last_line).min(page.room() / 2);
    match exact.is_empty() {
        true => page.head(match guessed.is_empty() {
            true => "no uses found",
            false => "no certain uses",
        }),
        false => {
            let files = count(by_file(&exact).count(), "file");
            page.head(&format!("used {}x in {files}:", exact.len()));
        }
    }
    let left = add_with_code(engine, page, &exact, "", name, kept + for_aliases);
    note_left(page, left, "use");
    let mut are_aliases_whole = true;
    for alias in aliases {
        are_aliases_whole &= add_alias(engine, page, alias, kept);
    }
    let is_shown = (left.0 == 0 && guessed.is_empty(), are_aliases_whole);
    subject.add_completeness(engine, page, &exact, is_shown, "", reserve);
    if guessed.is_empty() {
        return;
    }
    guessed.sort_by_key(|e| {
        let (path, home) = (&g.file(e.file).path, &g.file(home).path);
        let unshared = usize::MAX - shared_dirs(path, home);
        let far = distance(path, Some(home));
        (e.through.is_none(), far, unshared, e.file)
    });
    let through = guessed.iter().filter(|e| e.through.is_some()).count();
    let why = match guessed.len() - through {
        0 => "through what it overrides",
        _ if through == 0 => "by name only",
        _ => "by name or through what it overrides",
    };
    if guesses || exact.is_empty() {
        let uses = count(guessed.len(), "possible use");
        let files = count(by_file(&guessed).count(), "file");
        page.line(&format!("{uses} in {files}, {why}:"));
        // One file's guesses may be split by how likely they are.
        let most = if guesses { usize::MAX } else { GUESSED_FILES };
        if by_file(&guessed).count() <= most
            && add_with_code_only(engine, page, &guessed, "?", name, reserve)
        {
            return;
        }
        let left = add_uses(page, g, &guessed, "?", Detail::Names, most, reserve);
        return note_left(page, left, "possible use");
    }
    let nearest = first_lines(g, &guessed, 3);
    let label = format!("+{} {why}, nearest", guessed.len());
    let room = page.room().saturating_sub(reserve);
    if page.list(&label, &nearest, " ", room) == nearest.len() {
        page.note(format!("+{} {why}", guessed.len()));
    }
}

/// Where uses are in the first files, as `a.py:3,8,12,…`.
pub(crate) fn first_lines(g: &Graph, uses: &[Edge], files: usize) -> Vec<String> {
    let show = |group: &[Edge]| {
        let lines: Vec<String> = group.iter().take(3).map(|e| e.line.to_string()).collect();
        let more = if group.len() > 3 { ",…" } else { "" };
        let path = &g.file(group[0].file).path;
        format!("{}:{}{more}", shown(path), lines.join(","))
    };
    by_file(uses).take(files).map(show).collect()
}

/// Assignments and type aliases among the uses that only give a new name.
fn aliases(engine: &Engine, symbol: &Symbol, uses: &[Edge]) -> Vec<Alias> {
    let g = engine.graph();
    // The value of a variable is copied, which gives it no second name.
    if g.def(symbol[0]).kind.is_value() {
        return Vec::new();
    }
    let mut proof = Proof::new(g, symbol[0]);
    let mut found: Vec<Symbol> = Vec::new();
    let mut uses = uses.to_vec();
    while let Some(edge) = uses.pop().filter(|_| found.len() < ALIASES) {
        let facts = g.file(edge.file);
        for (def, i) in facts.defs.iter().zip(0..) {
            let id = DefId {
                file: edge.file,
                def: i,
            };
            let is_named = def.line == edge.line && (def.kind.is_value() || def.kind == Kind::Type);
            let is_known = |s: &Symbol| s.contains(&id);
            if !is_named || is_known(symbol) || found.iter().any(is_known) {
                continue;
            }
            let ty = match facts.ty(def.ty) {
                Ty::Inst(ty) if def.kind == Kind::Type => *ty,
                _ => def.ty,
            };
            let is_name = matches!(
                facts.ty(ty),
                Ty::Name(..) | Ty::Attr(..) | Ty::Import(_) | Ty::Def(_) | Ty::Scoped(..)
            );
            let targets = if is_name {
                proof.leads_to(edge.file, ty)
            } else {
                Vec::new()
            };
            let is_ours = |d: &DefId| symbol.contains(d) || found.iter().any(|s| s.contains(d));
            if targets.iter().any(is_ours) {
                let alias = g.same_symbol(id);
                // A new name can be given another one in turn.
                uses.extend(links::references(g, &alias).iter().filter(|e| is_exact(e)));
                found.push(alias);
            }
        }
    }
    let all_uses = links::uses(g, &found);
    let make = |(symbol, mut uses): (Symbol, Vec<Edge>)| {
        order(g, &mut uses, Some(symbol[0].file));
        let is_certain = uses.iter().all(is_exact);
        let mentions = is_certain.then(|| account(engine, &symbol, &[], &uses));
        Alias {
            mentions: mentions.flatten(),
            symbol,
            uses,
        }
    };
    found.into_iter().zip(all_uses).map(make).collect()
}

fn is_exact(edge: &Edge) -> bool {
    edge.confidence == Confidence::Exact
}

fn alias_length(g: &Graph, alias: &Alias) -> usize {
    let title = cost(&place(g, alias.symbol[0])) + 40;
    title + uses_length(g, &alias.uses, "", Detail::NoTestNames)
}

/// Adds the uses of another name. Says whether that is certain to be all.
fn add_alias(engine: &Engine, page: &mut Page, alias: &Alias, reserve: usize) -> bool {
    let g = engine.graph();
    let place = place(g, alias.symbol[0]);
    let uses: Vec<Edge> = alias.uses.iter().filter(|e| is_exact(e)).copied().collect();
    let guessed = alias.uses.len() - uses.len();
    if guessed > 0 {
        page.note(format!("+{guessed} of the alias by name only"));
    }
    if uses.is_empty() {
        return page.line(&format!("alias {place} not used")) && alias.mentions.is_some();
    }
    let files = count(by_file(&uses).count(), "file");
    let is_said = page.line(&format!("alias {place} used {}x in {files}:", uses.len()));
    let left = add_with_code(engine, page, &uses, "", g.name(alias.symbol[0]), reserve);
    note_left(page, left, "use of the alias");
    is_said && left.0 == 0 && alias.mentions.is_some()
}

/// Adds the uses with their code. When that takes too much, tests are reduced
/// before source.
fn add_with_code(
    engine: &Engine,
    page: &mut Page,
    uses: &[Edge],
    mark: &str,
    name: &str,
    reserve: usize,
) -> (usize, usize) {
    let g = engine.graph();
    let is_test = |e: &Edge| is_test_path(&g.file(e.file).path);
    // Tests come last.
    let (source, tests) = uses.split_at(uses.partition_point(|e| !is_test(e)));
    if add_with_code_only(engine, page, uses, mark, name, reserve) {
        return (0, 0);
    }
    let details = [Detail::Names, Detail::NoTestNames];
    if !tests.is_empty() && !source.is_empty() {
        for detail in details {
            let for_tests = uses_length(g, tests, mark, detail);
            if add_with_code_only(engine, page, source, mark, name, reserve + for_tests) {
                return add_uses(page, g, tests, mark, detail, usize::MAX, reserve);
            }
        }
    }
    let room = page.room().saturating_sub(reserve);
    let fits = |detail: &Detail| uses_length(g, uses, mark, *detail) <= room;
    let detail = details
        .into_iter()
        .find(fits)
        .unwrap_or(Detail::NoTestNames);
    add_uses(page, g, uses, mark, detail, usize::MAX, reserve)
}

/// Adds the uses with their code if all of them fit.
fn add_with_code_only(
    engine: &Engine,
    page: &mut Page,
    uses: &[Edge],
    mark: &str,
    name: &str,
    reserve: usize,
) -> bool {
    let room = page.room().saturating_sub(reserve);
    // Even the shortest lines would not fit, so do not read any files.
    if uses.is_empty() || uses.len() * 12 > room {
        return uses.is_empty();
    }
    let text = uses_with_code(engine, uses, mark, name).map(|t| emit(&t));
    text.is_some_and(|t| cost(&t) <= room && page.line(t.trim_end()))
}

/// Says what the other places with this name are, or that there are none.
fn add_mentions(
    engine: &Engine,
    page: &mut Page,
    name: &str,
    m: &Mentions,
    (aliases, are_whole): (&[Alias], bool),
    scope: &str,
    reserve: usize,
) {
    let g = engine.graph();
    let places = |found: &[(u32, u32)]| {
        let first = found.iter().take(3);
        let first = first.map(|(f, line)| format!("{}:{line}", shown(&g.file(*f).path)));
        let more = match found.len().saturating_sub(3) {
            0 => String::new(),
            n => format!(" +{n}"),
        };
        first.collect::<Vec<_>>().join(", ") + &more
    };
    let found = aliases.iter().filter_map(|a| a.mentions.as_ref());
    let mut unlinked = m.unlinked.clone();
    unlinked.extend(found.clone().flat_map(|m| &m.unlinked));
    let mut names: Vec<&str> = aliases.iter().map(|a| g.name(a.symbol[0])).collect();
    names.extend(
        found
            .clone()
            .flat_map(|m| &m.aliases)
            .chain(&m.aliases)
            .map(String::as_str),
    );
    names.sort_unstable();
    names.dedup();
    let mut end = match (m.is_implicit, names.as_slice()) {
        (true, _) => "calls that do not write the name are not listed".to_string(),
        (false, []) => format!("complete list{scope}"),
        (false, [name]) => format!("complete list{scope}, alias {name} included"),
        (false, names) => format!(
            "complete list{scope}, aliases {} included",
            names.join(", ")
        ),
    };
    let defaults: Vec<&str> = found
        .flat_map(|m| &m.defaults)
        .chain(&m.defaults)
        .map(String::as_str)
        .collect();
    if let (false, [first, rest @ ..]) = (m.is_implicit, defaults.as_slice()) {
        end += &format!(", except calls through parameter {first}");
        for other in rest.iter().take(2) {
            end += &format!(", {other}");
        }
        if rest.len() > 2 {
            end += &format!(" +{}", rest.len() - 2);
        }
    }
    if !are_whole || !m.is_checked {
        end.clear();
    }
    if !unlinked.is_empty() {
        let edges: Vec<Edge> = unlinked
            .iter()
            .map(|(file, line)| Edge {
                file: *file,
                line: *line,
                kind: RefKind::Value,
                confidence: Confidence::Guess,
                from: None,
                candidates: 1,
                through: None,
            })
            .collect();
        let code = uses_with_code(engine, &edges, "", name).filter(|_| edges.len() <= UNLINKED);
        let code = code.map(|c| format!("not linked:\n{}", c.trim_end()));
        let room = page.room().saturating_sub(reserve);
        match code.filter(|c| cost(c) <= room) {
            Some(code) => {
                page.line(&code);
            }
            None => page.head(&format!("not linked: {}", places(&unlinked))),
        }
        end.clear();
    }
    if m.others > 0 && m.is_checked {
        let verb = if m.others == 1 {
            "is a different symbol"
        } else {
            "are different symbols"
        };
        if !end.is_empty() {
            end += "; ";
        }
        end += &format!("{} other \"{name}\" in code {verb}", m.others);
        let defs: Vec<String> = m.other_defs.iter().take(2).map(|d| place(g, *d)).collect();
        if !defs.is_empty() {
            end += &format!(": {}", defs.join(", "));
        }
    }
    if !m.strings.is_empty() {
        let gap = if end.is_empty() { "" } else { "; " };
        end += &format!("{gap}named in strings: {}", places(&m.strings));
    }
    if !end.is_empty() {
        page.head(&end);
    }
}

/// How many leading directories two files have in common.
fn shared_dirs(a: &str, b: &str) -> usize {
    let (a, b) = (parent_dir(a).split('/'), parent_dir(b).split('/'));
    a.zip(b).take_while(|(a, b)| a == b).count()
}

/// The same answers for scripts, complete and with every guess.
pub fn find_json(engine: &Engine, names: &[String]) -> Result<Value> {
    let names = split_names(engine, names);
    if let [name] = names.as_slice() {
        return json_of(engine, name);
    }
    let answer = |name: &String| {
        json_of(engine, name)
            .unwrap_or_else(|error| json!({"symbol": null, "error": emit(&format!("{error:#}"))}))
    };
    Ok(names.iter().map(answer).collect())
}

fn json_of(engine: &Engine, query: &str) -> Result<Value> {
    let g = engine.graph();
    let show = |id: DefId| {
        json!({
            "name": emit(&g.file(id.file).qualified(id.def)),
            "path": emit(&g.file(id.file).path),
            "line": g.def(id).line,
        })
    };
    let symbols = match look_up(engine, query)? {
        Lookup::File(path) => bail!("{} is a file; name a symbol", shown(&path)),
        Lookup::Inside(symbol) => {
            return Ok(json!({
                "symbol": null,
                "inside": show(symbol[0]),
                "references": [],
                "omitted": 0,
            }));
        }
        Lookup::Symbols(symbols) => symbols,
    };
    let edges = links::references(g, &symbols[0]);
    let edges: Vec<Value> = edges
        .iter()
        .map(|e| {
            json!({
                "path": emit(&g.file(e.file).path),
                "line": e.line,
                "kind": e.kind.label(),
                "confidence": e.confidence.label(),
            })
        })
        .collect();
    let mut out = json!({
        "symbol": show(symbols[0][0]),
        "references": edges,
        "omitted": 0,
    });
    if symbols.len() > 1 {
        out["others"] = symbols[1..].iter().map(|s| show(s[0])).collect();
    }
    Ok(out)
}
