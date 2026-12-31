//! Accounts for every place where a name is written, so that an answer can say
//! whether it is complete.

use crate::Engine;
use crate::eval::Resolution;
use crate::facts::*;
use crate::graph::{DefId, Edge, Graph};
use crate::lang::{on_deep_stack, syntax};
use crate::proof::Proof;
use crate::render::{place, shown};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;
use std::ops::Range;
use tree_sitter::Node;

/// Files that are parsed again to see what an unexplained mention is.
const PARSED: usize = 60;
/// Mentions in one file whose syntax is looked at.
const LOOKED_AT: usize = 2000;
/// Names under which a symbol is exported that are looked for.
const GLOBAL_ALIASES: usize = 5;

/// Places with the name of a symbol that are not among its uses.
#[derive(Default)]
pub struct Mentions {
    /// Lines in code where the name means something else.
    pub others: usize,
    /// What it means there, the most common first.
    pub other_defs: Vec<DefId>,
    /// Lines in code that nothing explains, by file.
    pub unlinked: Vec<(u32, u32)>,
    /// Lines with a string that could name the symbol at run time.
    pub strings: Vec<(u32, u32)>,
    /// The language has ways to use the symbol without writing its name.
    pub is_implicit: bool,
    /// Claims in this language have been compared with a language server.
    pub is_checked: bool,
    /// Other names of the symbol that were looked for too.
    pub aliases: Vec<String>,
    /// Parameters that hold the symbol unless a caller gives something else,
    /// as "`name` of place". Calls through them do not write its name.
    pub defaults: Vec<String>,
}

/// Looks up every line with the symbol's name. Gives nothing when that would
/// take too long or a file changed meanwhile.
///
/// `listed` are definitions that the answer names elsewhere.
pub fn account(
    engine: &Engine,
    symbol: &[DefId],
    listed: &[DefId],
    uses: &[Edge],
) -> Option<Mentions> {
    on_deep_stack(|| account_here(engine, symbol, listed, uses))
}

/// Whether claims for a family of languages have been compared with a language
/// server. For the others a list is never called complete.
pub(crate) fn is_checked(family: Lang) -> bool {
    matches!(family, Lang::Python | Lang::JavaScript)
}

fn account_here(
    engine: &Engine,
    symbol: &[DefId],
    listed: &[DefId],
    uses: &[Edge],
) -> Option<Mentions> {
    let g = engine.graph();
    let first = *symbol.first()?;
    let name = g.name(first);
    let mut linked: FxHashMap<u32, FxHashSet<u32>> = FxHashMap::default();
    for edge in uses {
        linked.entry(edge.file).or_default().insert(edge.line);
    }
    let family = g.file(first.file).lang.family();
    let files: Vec<u32> = (0..g.files.len() as u32)
        .filter(|f| g.file(*f).lang.family() == family && g.file(*f).skipped.is_none())
        .collect();
    // The name, and in some files also what an import calls it there.
    let aliases = aliases(g, symbol, &linked)?;
    let mut searches: Vec<(u32, &str)> = files.iter().map(|f| (*f, name)).collect();
    for (file, alias) in &aliases {
        match file {
            Some(file) => searches.push((*file, alias)),
            None => searches.extend(files.iter().map(|f| (*f, alias.as_str()))),
        }
    }
    let found: Option<Vec<Option<InFile>>> = searches
        .par_iter()
        .map(|(file, name)| {
            let text = engine.current(*file)?;
            let spans = words(name, &text);
            if spans.is_empty() {
                return Some(None);
            }
            let known = linked.get(file);
            let symbol = (symbol, listed);
            Some(Some(InFile::new(
                g, *file, name, symbol, text, spans, known,
            )))
        })
        .collect();
    let found: Vec<InFile> = found?.into_iter().flatten().collect();
    if found.iter().filter(|f| !f.unexplained.is_empty()).count() > PARSED {
        return None;
    }
    let mut out = Mentions {
        is_implicit: is_implicit(g, first),
        is_checked: is_checked(family),
        defaults: defaults(engine, first, uses, &aliases)?,
        aliases: aliases.iter().map(|(_, alias)| alias.clone()).collect(),
        ..Mentions::default()
    };
    let mut counts: FxHashMap<DefId, usize> = FxHashMap::default();
    for file in found.iter().filter(|f| f.name == name) {
        out.others += file.others.len();
        for def in file.other_defs.iter().filter(|d| !symbol.contains(d)) {
            *counts.entry(*def).or_default() += 1;
        }
    }
    let sorted: Vec<(bool, Sorted)> = found
        .par_iter()
        .filter(|f| !f.unexplained.is_empty())
        .map(|f| (f.name == name, f.sort(g, first)))
        .collect();
    for (is_name, sorted) in sorted {
        out.unlinked.extend(sorted.unlinked);
        if is_name {
            out.others += sorted.others;
            out.strings.extend(sorted.strings);
        }
    }
    let mut counts: Vec<(DefId, usize)> = counts.into_iter().collect();
    counts.sort_by_key(|(def, n)| (usize::MAX - n, *def));
    out.other_defs = counts.into_iter().map(|c| c.0).collect();
    Some(out)
}

/// Other names that imports and exports give to a symbol, each with the file
/// that it is limited to. `None` when there are too many to look for.
fn aliases(
    g: &Graph,
    symbol: &[DefId],
    linked: &FxHashMap<u32, FxHashSet<u32>>,
) -> Option<Vec<(Option<u32>, String)>> {
    let first = *symbol.first()?;
    let name = g.name(first);
    let mut proof = Proof::new(g, first);
    let mut out: Vec<(Option<u32>, String)> = Vec::new();
    let mut add = |file: Option<u32>, alias: &str| {
        let is_name = !matches!(alias, "" | "*" | "_" | "default" | "export=") && alias != name;
        let alias = (file, alias.to_string());
        if is_name && !out.contains(&alias) {
            out.push(alias);
        }
    };
    for (file, lines) in linked {
        let facts = g.file(*file);
        for (import, index) in facts.imports.iter().zip(0..) {
            let alias = facts.str(import.alias);
            let is_ours = |defs: Vec<DefId>| defs.iter().any(|d| symbol.contains(d));
            if alias != name
                && lines.contains(&import.line)
                && is_ours(proof.imported(*file, index))
            {
                let is_local = !import.reexport || facts.lang == Lang::Python;
                add(is_local.then_some(*file), alias);
            }
        }
    }
    let homes = symbol.iter().map(|d| d.file).chain(linked.keys().copied());
    for file in homes.collect::<FxHashSet<u32>>() {
        let facts = g.file(file);
        for (alias, ty) in &facts.exports {
            let alias = facts.str(*alias);
            if alias != name && proof.leads_to(file, *ty).iter().any(|d| symbol.contains(d)) {
                add(None, alias);
            }
        }
    }
    let is_few = out.iter().filter(|(file, _)| file.is_none()).count() <= GLOBAL_ALIASES;
    is_few.then_some(out)
}

/// Parameters of Python functions with the symbol in their default value.
/// `None` when there are too many files to look at.
fn defaults(
    engine: &Engine,
    symbol: DefId,
    uses: &[Edge],
    aliases: &[(Option<u32>, String)],
) -> Option<Vec<String>> {
    let g = engine.graph();
    let kind = g.def(symbol).kind;
    if g.file(symbol.file).lang != Lang::Python || !(kind.is_callable() || kind.is_type()) {
        return Some(Vec::new());
    }
    let mut lines: BTreeMap<u32, Vec<&Edge>> = BTreeMap::new();
    for edge in uses {
        if matches!(edge.kind, RefKind::Call | RefKind::Value) {
            lines.entry(edge.file).or_default().push(edge);
        }
    }
    let texts: Option<Vec<(u32, Vec<&Edge>, String)>> = lines
        .into_par_iter()
        .map(|(file, edges)| Some((file, edges, engine.current(file)?)))
        .collect();
    let mut texts = texts?;
    for (file, edges, text) in &mut texts {
        let text: Vec<&str> = text.lines().collect();
        edges.retain(|e| {
            let in_signature = e.from.is_some_and(|def| {
                let def = &g.file(*file).defs[def as usize];
                def.kind.is_callable() && (def.line..=def.sig_end_line).contains(&e.line)
            });
            let line = text.get(e.line as usize - 1);
            in_signature || line.is_some_and(|l| l.contains("lambda"))
        });
    }
    texts.retain(|(_, edges, _)| !edges.is_empty());
    if texts.len() > PARSED {
        return None;
    }
    let found = texts.par_iter().map(|(file, edges, text)| {
        let facts = g.file(*file);
        let (_, _, tree) = syntax(&facts.path, facts.lang, text);
        let tree = tree?;
        let local = aliases.iter().filter(|a| a.0.is_none_or(|f| f == *file));
        let names = local.map(|a| a.1.as_str()).chain([g.name(symbol)]);
        let mut spans: Vec<Range<usize>> = names.flat_map(|name| words(name, text)).collect();
        spans.sort_unstable_by_key(|s| s.start);
        let mut out = Vec::new();
        let (mut line, mut at) = (1, 0);
        for span in spans {
            line += text[at..span.start].matches('\n').count() as u32;
            at = span.start;
            let Some(edge) = edges.iter().find(|e| e.line == line) else {
                continue;
            };
            let path = path_to(tree.root_node(), &span);
            if let Some((name, is_lambda)) = holding_parameter(&path, text) {
                let holder = edge.from.filter(|_| !is_lambda);
                let holder = match holder {
                    Some(def) => place(g, DefId { file: *file, def }),
                    None => format!("a lambda {}:{line}", shown(&facts.path)),
                };
                out.push(format!("`{name}` of {holder}"));
            }
        }
        out.dedup();
        Some(out)
    });
    let found: Option<Vec<Vec<String>>> = found.collect();
    Some(found?.concat())
}

/// The parameter whose default value holds what a name stands for, and whether
/// it is one of a lambda.
fn holding_parameter<'t>(path: &[Node], text: &'t str) -> Option<(&'t str, bool)> {
    let span = path.first()?.byte_range();
    for (i, outer) in path.iter().enumerate().skip(1) {
        let is_within = |field: &str| {
            let part = outer.child_by_field_name(field).map(|n| n.byte_range());
            part.is_some_and(|p| p.start <= span.start && span.end <= p.end)
        };
        match outer.kind() {
            // Here it is called or asked for something else.
            "call" if is_within("function") => return None,
            "attribute" if is_within("object") => return None,
            "default_parameter" | "typed_default_parameter" => {
                let name = outer.child_by_field_name("name")?;
                let is_lambda = path.get(i + 1)?.kind() == "lambda_parameters";
                return is_within("value").then_some((text.get(name.byte_range())?, is_lambda));
            }
            "block" => return None,
            _ => {}
        }
    }
    None
}

/// Whether a symbol can be used without its name being written, like a
/// constructor or an operator.
fn is_implicit(g: &Graph, symbol: DefId) -> bool {
    let name = g.name(symbol);
    let Some(holder) = g
        .holder(symbol)
        .filter(|_| g.def(symbol).kind.is_callable())
    else {
        return false;
    };
    let is_constructor = g.name(holder) == name;
    match g.file(symbol.file).lang {
        Lang::Python => name.starts_with("__") && name.ends_with("__"),
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => {
            matches!(
                name,
                "constructor" | "toString" | "valueOf" | "toJSON" | "then"
            )
        }
        Lang::Java => is_constructor || matches!(name, "toString" | "iterator" | "close"),
        Lang::C | Lang::Cpp => {
            is_constructor
                || name.starts_with('~')
                || name.starts_with("operator")
                || matches!(name, "begin" | "end")
        }
        Lang::Rust => IMPLICIT_RUST.contains(&name),
        Lang::Go | Lang::Config => false,
    }
}

/// Methods of Rust's own traits that operators, macros, loops, conversions and
/// the end of a scope call.
const IMPLICIT_RUST: &[&str] = &[
    "add",
    "add_assign",
    "bitand",
    "bitor",
    "bitxor",
    "call",
    "cmp",
    "deref",
    "deref_mut",
    "div",
    "div_assign",
    "drop",
    "eq",
    "fmt",
    "from",
    "from_iter",
    "from_str",
    "index",
    "index_mut",
    "into_future",
    "into_iter",
    "mul",
    "mul_assign",
    "ne",
    "neg",
    "next",
    "not",
    "partial_cmp",
    "poll",
    "rem",
    "shl",
    "shr",
    "sub",
    "sub_assign",
    "try_from",
];

/// Where the name stands as a word of its own.
fn words(name: &str, text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let is_part = |b: Option<&u8>| {
        b.is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || *b >= 0x80)
    };
    text.match_indices(name)
        .map(|(at, name)| at..at + name.len())
        .filter(|r| {
            let before = r.start.checked_sub(1).and_then(|i| bytes.get(i));
            !is_part(before) && !is_part(bytes.get(r.end))
        })
        .collect()
}

/// The mentions in one file, as far as the index explains them.
struct InFile {
    file: u32,
    /// The symbol's name, or what it is called in this file.
    name: String,
    text: String,
    spans: Vec<Range<usize>>,
    /// Lines whose use of the name leads to another symbol.
    others: FxHashSet<u32>,
    other_defs: Vec<DefId>,
    /// Mentions that the index says nothing about, with their lines.
    unexplained: Vec<(u32, Range<usize>)>,
    /// Lines that may well mean the symbol, whatever their syntax.
    doubtful: FxHashSet<u32>,
    /// Names bound to something outside of the project.
    foreign: FxHashSet<String>,
    /// Names bound to modules that may be part of the project but were not found.
    unsure: FxHashSet<String>,
    /// Lines where the name is looked up in something without such a member.
    absent: FxHashSet<u32>,
    /// The symbol is defined or used in this file.
    is_home: bool,
}

/// What the unexplained mentions of a file turned out to be.
#[derive(Default)]
struct Sorted {
    others: usize,
    unlinked: Vec<(u32, u32)>,
    strings: Vec<(u32, u32)>,
}

enum Sort {
    /// Of no meaning to the program.
    Comment,
    Text,
    Other,
    Unlinked,
}

impl InFile {
    fn new(
        g: &Graph,
        file: u32,
        name: &str,
        (symbol, listed): (&[DefId], &[DefId]),
        text: String,
        spans: Vec<Range<usize>>,
        linked: Option<&FxHashSet<u32>>,
    ) -> InFile {
        let facts = g.file(file);
        let is_linked = |line: u32| linked.is_some_and(|l| l.contains(&line));
        let mut found = InFile {
            file,
            name: name.to_string(),
            text,
            spans,
            others: FxHashSet::default(),
            other_defs: Vec::new(),
            unexplained: Vec::new(),
            doubtful: FxHashSet::default(),
            foreign: FxHashSet::default(),
            unsure: FxHashSet::default(),
            absent: FxHashSet::default(),
            is_home: linked.is_some() || symbol.iter().any(|d| d.file == file),
        };
        let Some(first) = symbol.first() else {
            return found;
        };
        let mut proof = Proof::new(g, *first);
        let holder = g.holder(*first).map(|h| g.def(h).kind);
        let is_interface = matches!(holder, Some(Kind::Interface | Kind::Type));
        // Members are not imported, except by the names of their class.
        let is_member = g.is_member(*first);
        let is_scoped = is_member && !matches!(facts.lang, Lang::Java | Lang::Rust);
        let sym = facts.strings.find(name);
        for (index, import) in facts.imports.iter().enumerate() {
            let is_outside = leads_outside(g, file, index, symbol);
            let alias = facts.str(import.alias).to_string();
            if is_outside {
                found.foreign.insert(alias);
            } else if facts.lang != Lang::Rust && g.places(file, index as u32).is_empty() {
                found.unsure.insert(alias);
            }
            let is_named = Some(import.alias) == sym || sym.map(What::Item) == Some(import.what);
            if is_named && !is_linked(import.line) {
                let defs = proof.imported(file, index as u32);
                let is_other =
                    is_scoped || is_outside || !defs.is_empty() || is_submodule(g, file, import);
                match is_other && !defs.iter().any(|d| symbol.contains(d)) {
                    true => found.others.insert(import.line),
                    false => found.doubtful.insert(import.line),
                };
                found.other_defs.extend(defs.first());
            }
        }
        let refs = facts.refs.iter().filter(|r| Some(r.name) == sym);
        for r in refs.filter(|r| !is_linked(r.line)) {
            let object = match facts.ty(facts.ref_target(r)) {
                Ty::Attr(object, _) => Some(*object),
                _ => None,
            };
            let is_other = match (proof.resolve(file, r), object) {
                (
                    Resolution::Defs(defs) | Resolution::Below(defs) | Resolution::Ambiguous(defs),
                    _,
                ) => {
                    let is_mixed = object.is_some_and(|o| proof.is_mixed(file, o));
                    found.other_defs.extend(defs.first().filter(|_| !is_mixed));
                    !is_mixed && !defs.iter().any(|d| symbol.contains(d))
                }
                // Go looks up the keys of a literal like members, but the key of
                // a map can be a constant.
                (Resolution::None, Some(_)) if facts.lang == Lang::Go && !is_member => {
                    found.absent.insert(r.line);
                    continue;
                }
                (Resolution::None, Some(object)) => match proof.is_unrelated(file, object) {
                    true if found.unsure.is_empty() => true,
                    true => {
                        found.absent.insert(r.line);
                        continue;
                    }
                    false => false,
                },
                (Resolution::Unknown, Some(_)) => false,
                // A plain name that is defined nowhere: its syntax may tell.
                (Resolution::None | Resolution::Unknown, None) => continue,
            };
            match is_other {
                true => found.others.insert(r.line),
                false => found.doubtful.insert(r.line),
            };
        }
        let mut defined: Vec<u32> = Vec::new();
        for (def, d) in facts.defs.iter().enumerate() {
            if Some(d.name) != sym {
                continue;
            }
            let id = DefId {
                file,
                def: def as u32,
            };
            // The key of a literal may carry out the member of an interface.
            let parent = d.parent.and_then(|p| facts.defs.get(p as usize));
            let is_key = parent.is_some_and(|p| p.kind.is_value());
            if is_key && is_interface && !listed.contains(&id) && !symbol.contains(&id) {
                found.doubtful.insert(d.line);
            } else {
                defined.push(d.line);
            }
        }
        let (mut line, mut at) = (1, 0);
        for span in &found.spans {
            let skipped = found
                .text
                .as_bytes()
                .get(at..span.start)
                .unwrap_or_default();
            line += skipped.iter().filter(|b| **b == b'\n').count() as u32;
            at = span.start;
            if let Some(def) = defined.iter().position(|d| *d == line) {
                defined.swap_remove(def);
                continue;
            }
            let is_doubtful = found.doubtful.contains(&line);
            if !is_linked(line) && (is_doubtful || !found.others.contains(&line)) {
                found.unexplained.push((line, span.clone()));
            }
        }
        found.others.retain(|line| !found.doubtful.contains(line));
        found
    }

    /// Reads the syntax around each unexplained mention.
    fn sort(&self, g: &Graph, symbol: DefId) -> Sorted {
        let facts = g.file(self.file);
        let (_, lang, tree) = syntax(&facts.path, facts.lang, &self.text);
        let tree = tree.filter(|_| self.spans.len() <= LOOKED_AT);
        let root = tree.as_ref().map(|t| t.root_node());
        let mut scopes = Vec::new();
        for span in self.spans.iter().filter(|_| !self.unexplained.is_empty()) {
            let path = root.map(|root| path_to(root, span));
            scopes.extend(path.and_then(|path| scope_of_declared(&path, lang)));
        }
        let mut out = Sorted::default();
        let mut other_lines = FxHashSet::default();
        for (line, span) in &self.unexplained {
            let sort = match root.map(|root| path_to(root, span)) {
                Some(path) => self.sort_of(&path, *line, &scopes, g, symbol),
                None => Sort::Unlinked,
            };
            let sort = match sort {
                Sort::Other if self.doubtful.contains(line) => Sort::Unlinked,
                sort => sort,
            };
            let place = (self.file, *line);
            match sort {
                Sort::Comment => {}
                Sort::Text => out.strings.push(place),
                Sort::Unlinked => out.unlinked.push(place),
                Sort::Other => out.others += usize::from(other_lines.insert(*line)),
            }
        }
        out.strings.dedup();
        out.unlinked.dedup();
        out
    }

    fn sort_of(
        &self,
        path: &[Node],
        line: u32,
        scopes: &[Range<usize>],
        g: &Graph,
        symbol: DefId,
    ) -> Sort {
        let Some(node) = path.first() else {
            return Sort::Unlinked;
        };
        let span = node.byte_range();
        for (i, outer) in path.iter().enumerate() {
            let parent = path.get(i + 1);
            let kind = outer.kind();
            // A closing tag repeats the opening one.
            if kind.contains("comment") || kind == "jsx_closing_element" {
                return Sort::Comment;
            }
            if kind.contains("interpolation") || kind.contains("substitution") {
                break;
            }
            if kind.contains("string") || kind == "jsx_text" {
                let is_inner = |p: &Node| p.kind().contains("string");
                if parent.is_some_and(is_inner) {
                    continue;
                }
                // A string on its own is documentation, and one with spaces is
                // a text for people.
                let is_alone = parent.is_some_and(|p| p.kind() == "expression_statement");
                let text = self.text.get(outer.byte_range()).unwrap_or_default();
                let is_prose = text.contains(char::is_whitespace);
                // As in `from "./name"`.
                let is_path = parent.is_some_and(|p| {
                    let source = p.child_by_field_name("source");
                    source.is_some_and(|s| s.byte_range() == outer.byte_range())
                });
                // `object["name"]` is `object.name`.
                let is_index = parent.is_some_and(|p| p.kind() == "subscript_expression");
                if is_index && g.is_member(symbol) {
                    return Sort::Unlinked;
                }
                return match is_alone || is_prose || is_path {
                    true => Sort::Comment,
                    false => Sort::Text,
                };
            }
        }
        let is_member = g.is_member(symbol);
        if names_module(path, is_member) {
            return Sort::Comment;
        }
        if let Some(role) = role_of(path) {
            let is_field = !g.def(symbol).kind.is_callable();
            let is_other = match role {
                Role::Definition => true,
                Role::Argument => !(is_member && is_field && is_copy(path, &self.text)),
                // In Go it can be a constant, as the key of a map.
                Role::Key => !is_member && g.file(self.file).lang != Lang::Go,
            };
            return if is_other {
                Sort::Other
            } else {
                Sort::Unlinked
            };
        }
        let before = self.text.get(..span.start).unwrap_or_default().trim_end();
        if [".", "->", "::"].iter().any(|dot| before.ends_with(dot)) {
            let owner = before.trim_end_matches(['.', '-', '>', ':', '?']);
            let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':');
            let start = owner
                .char_indices()
                .rev()
                .take_while(|(_, c)| is_part(*c))
                .last();
            let owner = start
                .and_then(|(at, _)| owner.get(at..))
                .unwrap_or_default();
            let first = owner.split(['.', ':']).next().unwrap_or_default();
            let is_own = matches!(first, "self" | "this" | "cls") && !is_member;
            let is_absent = self.absent.contains(&line) && !self.unsure.contains(first);
            let is_foreign = self.foreign.contains(first) && (!is_member || first == owner);
            return match is_own || is_absent || is_foreign || follows_literal(path) {
                true => Sort::Other,
                false => Sort::Unlinked,
            };
        }
        let lang = g.file(self.file).lang;
        if is_member && !matches!(lang, Lang::Java | Lang::C | Lang::Cpp) {
            return Sort::Other;
        }
        if self.foreign.contains(&self.name)
            || scopes
                .iter()
                .any(|s| s.start <= span.start && span.end <= s.end)
        {
            return Sort::Other;
        }
        // Taken out of an object that may be the symbol's own module.
        let is_taken = node.kind() == "shorthand_property_identifier_pattern";
        match declares(path) && !self.is_home && !is_taken {
            true => Sort::Other,
            false => Sort::Unlinked,
        }
    }
}

/// The node at a place and everything around it, innermost first.
fn path_to<'t>(root: Node<'t>, span: &Range<usize>) -> Vec<Node<'t>> {
    // Going up instead would search from the root at every step.
    let mut path = vec![root];
    let mut cursor = root.walk();
    while cursor.goto_first_child_for_byte(span.start).is_some() {
        let node = cursor.node();
        if node.start_byte() > span.start || node.end_byte() < span.end {
            break;
        }
        path.push(node);
    }
    path.reverse();
    path
}

/// Where a variable or parameter that is declared here can be seen. `None` when
/// this is no declaration, or one that everybody sees.
fn scope_of_declared(path: &[Node], lang: Lang) -> Option<Range<usize>> {
    let is_taken = path.first()?.kind() == "shorthand_property_identifier_pattern";
    if is_taken || !declares(path) {
        return None;
    }
    let has = |n: &&Node, parts: &[&str]| parts.iter().any(|part| n.kind().contains(part));
    let functions = [
        "function",
        "method",
        "lambda",
        "closure",
        "comprehension",
        "generator",
    ];
    let blocks = [
        "block",
        "compound_statement",
        "for_",
        "if_",
        "while_",
        "catch",
        "switch_",
    ];
    let is_function = |n: &&Node| has(n, &functions) && !n.kind().contains("parameter");
    let function = path.iter().skip(1).find(is_function)?;
    let is_parameter = path.iter().take(6).any(|n| n.kind().contains("parameter"));
    let scope = match lang == Lang::Python || is_parameter {
        true => function,
        false => path
            .iter()
            .skip(1)
            .find(|n| has(n, &blocks) || is_function(n))?,
    };
    Some(scope.byte_range())
}

enum Role {
    /// Names something of its own, as in `{ name: string }`.
    Definition,
    /// `f(name=1)`.
    Argument,
    /// `{ name: 1 }`, or `{ name }` in a literal or a pattern.
    Key,
}

/// What a name is within a structure that is written out.
fn role_of(path: &[Node]) -> Option<Role> {
    let (node, parent) = (path.first()?, path.get(1)?);
    if node.kind().starts_with("shorthand_") {
        return Some(Role::Key);
    }
    let is_named = |field: &str| {
        let part = parent.child_by_field_name(field);
        part.is_some_and(|n| n.byte_range() == node.byte_range())
    };
    match parent.kind() {
        "keyword_argument" if is_named("name") => Some(Role::Argument),
        "keyword_pattern" => Some(Role::Key),
        "pair" | "pair_pattern" if is_named("key") && node.kind() != "identifier" => {
            Some(Role::Key)
        }
        "field_initializer" | "field_pattern" if is_named("field") || is_named("name") => {
            Some(Role::Key)
        }
        "field_designator" => Some(Role::Key),
        // Go wraps each side of `Name: value`.
        "literal_element" => {
            let pair = path.get(2).filter(|p| p.kind() == "keyed_element")?;
            let first = pair.named_child(0)?;
            (first.byte_range() == node.byte_range()).then_some(Role::Key)
        }
        "property_signature"
        | "method_signature"
        | "method_definition"
        | "public_field_definition"
        | "field_definition"
        | "abstract_method_signature"
        | "enum_assignment"
        | "method_elem"
            if is_named("name") || is_named("property") =>
        {
            Some(Role::Definition)
        }
        "field_declaration" | "function_expression" | "class" if is_named("name") => {
            Some(Role::Definition)
        }
        _ => None,
    }
}

/// Whether a keyword argument goes to a function that copies an object with
/// some of its fields replaced.
fn is_copy(path: &[Node], text: &str) -> bool {
    let call = path.iter().find(|n| n.kind() == "call");
    let callee = call.and_then(|c| c.child_by_field_name("function"));
    let callee = callee
        .and_then(|c| text.get(c.byte_range()))
        .unwrap_or_default();
    let name = callee.rsplit('.').next().unwrap_or_default();
    matches!(
        name,
        "replace" | "_replace" | "__replace__" | "evolve" | "assoc" | "partial"
    )
}

/// Whether a name is part of the path of a module in an import.
fn names_module(path: &[Node], is_member: bool) -> bool {
    let Some(span) = path.first().map(|n| n.byte_range()) else {
        return false;
    };
    for outer in path.iter().skip(1).take(8) {
        let is_within = |field: &str| {
            let part = outer.child_by_field_name(field).map(|n| n.byte_range());
            part.is_some_and(|p| p.start <= span.start && span.end <= p.end)
        };
        match outer.kind() {
            "import_from_statement" => return is_within("module_name"),
            "import_statement" => return path.get(1).is_some_and(|p| p.kind() == "dotted_name"),
            // The last part is what is imported; the others can be a type.
            "scoped_identifier" | "scoped_use_list" if is_within("path") => {}
            "use_declaration" | "import_declaration" => return is_member,
            "scoped_identifier" | "scoped_use_list" | "use_list" | "use_as_clause"
            | "dotted_name" | "aliased_import" | "relative_import" => {
                if !is_member && outer.kind() == "scoped_identifier" {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

/// Whether a member is looked up in a string, number or the like.
fn follows_literal(path: &[Node]) -> bool {
    let [node, parent, ..] = path else {
        return false;
    };
    let object = Some(parent).and_then(|p| {
        ["object", "operand", "value", "argument"]
            .iter()
            .find_map(|field| p.child_by_field_name(field))
    });
    object
        .filter(|o| o.end_byte() <= node.start_byte())
        .is_some_and(|o| {
            let literals = ["string", "number", "integer", "float", "regex", "literal"];
            literals.iter().any(|l| o.kind().contains(l)) && o.kind() != "composite_literal"
        })
}

/// Whether `from package import name` takes a module of that name.
fn is_submodule(g: &Graph, file: u32, import: &Import) -> bool {
    let facts = g.file(file);
    let What::Item(name) = import.what else {
        return false;
    };
    let module = match facts.str(import.module) {
        "" => facts.str(name).to_string(),
        module => format!("{module}.{}", facts.str(name)),
    };
    let found = match facts.lang {
        Lang::Python => g.python_module(&facts.path, &module, import.level),
        _ => None,
    };
    found.is_some()
}

/// Whether an import is certain to come from outside of the project.
fn leads_outside(g: &Graph, file: u32, index: usize, symbol: &[DefId]) -> bool {
    let facts = g.file(file);
    let Some(import) = facts.imports.get(index) else {
        return false;
    };
    let module = facts.str(import.module);
    let is_relative = import.level > 0 || module.starts_with('.');
    if is_relative || !g.places(file, index as u32).is_empty() {
        return false;
    }
    let is_mark = |c: char| matches!(c, '/' | '.' | ':');
    let first = module.split(is_mark).next().unwrap_or_default();
    if facts.lang == Lang::Rust {
        let is_own = matches!(first, "crate" | "self" | "super" | "");
        return !is_own && g.sibling_crate(file, first).is_none();
    }
    // The project may be laid out in a way that is not understood here.
    !symbol.iter().any(|def| {
        let path = &g.file(def.file).path;
        let mut parts = path.split(is_mark);
        parts.any(|part| module.split(is_mark).any(|m| m == part))
    })
}

/// Whether a name is being given to a variable or parameter here.
fn declares(path: &[Node]) -> bool {
    let Some(span) = path.first().map(|n| n.byte_range()) else {
        return false;
    };
    let holds = |outer: &Node, name: &str| {
        let part = outer.child_by_field_name(name).map(|n| n.byte_range());
        part.is_some_and(|p| p.start <= span.start && span.end <= p.end)
    };
    for outer in path.iter().skip(1).take(5) {
        let values = [
            "value",
            "right",
            "body",
            "type",
            "return_type",
            "default_value",
        ];
        if values.iter().any(|v| holds(outer, v)) {
            return false;
        }
        let kind = outer.kind();
        if kind.contains("parameter") {
            return true;
        }
        let binds = [
            "declarat",
            "assignment",
            "for_",
            "as_pattern",
            "named_expression",
            "catch",
        ]
        .iter()
        .any(|part| kind.contains(part));
        let names = [
            "left",
            "pattern",
            "name",
            "declarator",
            "alias",
            "parameter",
        ];
        if binds && names.iter().any(|n| holds(outer, n)) {
            return true;
        }
    }
    false
}
