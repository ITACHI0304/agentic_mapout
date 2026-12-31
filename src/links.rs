//! Finds every use of a definition.

use crate::eval::{Eval, Resolution};
use crate::facts::*;
use crate::graph::{Confidence, DefId, Edge, Graph};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

/// One symbol whose uses are wanted.
struct Search<'a> {
    targets: &'a [DefId],
    target_set: FxHashSet<DefId>,
    /// Members that stand in for the targets, as a class does for an interface.
    stand_ins: Vec<DefId>,
    /// Members of parent types that the targets override.
    above: Vec<DefId>,
    names: FxHashSet<String>,
    family: Lang,
}

/// Uses of any of `targets`, ordered by file and line. A line that uses the
/// same definition twice counts once.
pub fn references(g: &Graph, targets: &[DefId]) -> Vec<Edge> {
    uses(g, &[targets.to_vec()]).pop().unwrap_or_default()
}

/// The [`references`] of several symbols, found in one pass over the files.
pub fn uses(g: &Graph, symbols: &[Vec<DefId>]) -> Vec<Vec<Edge>> {
    let searches: Vec<Search> = symbols
        .par_iter()
        .map(|targets| {
            let family = targets
                .first()
                .map_or(Lang::Config, |t| g.file(t.file).lang.family());
            Search {
                targets,
                target_set: targets.iter().copied().collect(),
                stand_ins: implementing(g, targets),
                above: overridden(g, targets),
                names: names_of(g, targets, family),
                family,
            }
        })
        .collect();
    if searches
        .iter()
        .any(|s| s.family == Lang::Python && (calls_super(g, &s.names) || looks_below(g, s)))
    {
        g.prepare_heirs();
    }
    let found: Vec<(usize, Edge)> = (0..g.files.len() as u32)
        .into_par_iter()
        .flat_map_iter(|file| uses_in(g, file, &searches))
        .collect();
    let mut out = vec![Vec::new(); symbols.len()];
    for (symbol, edge) in found {
        out[symbol].push(edge);
    }
    for edges in &mut out {
        edges.sort_unstable_by_key(|e| (e.file, e.line, e.confidence, e.kind, e.from));
        edges.dedup_by_key(|e| (e.file, e.line));
    }
    out
}

/// Whether some class reaches one of `names` through `super()`.
fn calls_super(g: &Graph, names: &FxHashSet<String>) -> bool {
    g.files.par_iter().any(|file| {
        let syms: Vec<Sym> = names.iter().filter_map(|n| file.strings.find(n)).collect();
        let on_super = |ty: &Ty| match ty {
            Ty::Attr(object, _) => matches!(file.ty(*object), Ty::Super(_)),
            _ => false,
        };
        !syms.is_empty()
            && file
                .refs
                .iter()
                .any(|r| syms.contains(&r.name) && on_super(file.ty(file.ref_target(r))))
    })
}

/// Whether some class takes one of `names` from itself without having it, as a
/// mixin does.
fn looks_below(g: &Graph, search: &Search) -> bool {
    (0..g.files.len() as u32).into_par_iter().any(|index| {
        let file = g.file(index);
        if file.lang.family() != search.family {
            return false;
        }
        let names = search.names.iter().filter_map(|n| file.strings.find(n));
        let syms: Vec<Sym> = names.collect();
        if syms.is_empty() {
            return false;
        }
        let mut eval = Eval::new(g);
        let mut seen = FxHashSet::default();
        file.refs
            .iter()
            .filter(|r| syms.contains(&r.name))
            .any(|r| {
                let Ty::Attr(object, _) = file.ty(file.ref_target(r)) else {
                    return false;
                };
                let (Ty::SelfInst(class) | Ty::SelfClass(class)) = file.ty(*object) else {
                    return false;
                };
                let class = DefId {
                    file: index,
                    def: *class,
                };
                seen.insert((class, r.name)) && eval.looks_below(class, file.str(r.name))
            })
    })
}

fn uses_in(g: &Graph, file: u32, searches: &[Search]) -> Vec<(usize, Edge)> {
    let facts = g.file(file);
    let mut wanted: FxHashMap<Sym, Vec<usize>> = FxHashMap::default();
    for (i, search) in searches.iter().enumerate() {
        if facts.lang.family() == search.family {
            for sym in search.names.iter().filter_map(|n| facts.strings.find(n)) {
                wanted.entry(sym).or_default().push(i);
            }
        }
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut eval = Eval::new(g);
    let mut out = Vec::new();
    // A repeated call has the same targets, even if the overload set
    // contains thousands of definitions. Only literal keys inspect the line.
    let mut previous = None;
    let mut edges = Vec::new();
    for r in &facts.refs {
        let Some(symbols) = wanted.get(&r.name) else {
            continue;
        };
        let key = (r.name, r.target, r.args, r.kind);
        if previous != Some(key) || matches!(facts.ty(r.target), Ty::Part(..)) {
            previous = Some(key);
            edges.clear();
            let found = eval.resolve(file, r);
            for i in symbols {
                let edge = link(g, &mut eval, file, r, &found, &searches[*i]);
                edges.extend(edge.map(|e| (*i, e)));
            }
        }
        out.extend(edges.iter().map(|&(i, e)| {
            (
                i,
                Edge {
                    line: r.line,
                    from: r.from,
                    ..e
                },
            )
        }));
    }
    out
}

/// The edge from one use to the wanted symbol, if it leads there.
fn link(
    g: &Graph,
    eval: &mut Eval,
    file: u32,
    r: &Ref,
    found: &Resolution,
    search: &Search,
) -> Option<Edge> {
    let edge = |confidence, candidates, through| Edge {
        file,
        line: r.line,
        kind: r.kind,
        confidence,
        from: r.from,
        candidates,
        through,
    };
    let targets = search.targets;
    // A literal's key both defines its own member and uses the declared one.
    let is_own = |d: &DefId| d.file == file && g.def(*d).line == r.line;
    let is_key = matches!(g.file(file).ty(r.target), Ty::Part(..));
    if is_key && targets.iter().any(is_own) {
        return None;
    }
    let candidates;
    let found: &[DefId] = match found {
        Resolution::Defs(defs) => {
            let is_target =
                |d: &DefId| search.target_set.contains(d) || search.stand_ins.contains(d);
            if defs.iter().any(is_target) {
                return Some(edge(Confidence::Exact, 1, None));
            }
            // A call on the parent type runs the override of whatever object
            // is there, which may be this one. Java `super` calls bypass overrides.
            let parent = defs.iter().find(|d| search.above.contains(d))?;
            let facts = g.file(file);
            let is_java_super = facts.lang == Lang::Java
                && matches!(
                    facts.ty(facts.ref_target(r)),
                    Ty::Attr(obj, _) if matches!(facts.ty(*obj), Ty::Super(_))
                );
            let usable =
                !is_key && !is_java_super && matches!(r.kind, RefKind::Call | RefKind::Value);
            return usable.then(|| edge(Confidence::Guess, 2, Some(*parent)));
        }
        Resolution::Ambiguous(defs) => {
            return defs
                .iter()
                .any(|d| search.target_set.contains(d))
                .then(|| edge(Confidence::Guess, defs.len() as u32, None));
        }
        Resolution::Below(defs) => defs,
        Resolution::None => return None,
        Resolution::Unknown => {
            candidates = eval.candidates(file, r);
            &candidates
        }
    };
    if !found.iter().any(|d| search.target_set.contains(d)) {
        return None;
    }
    // Overloads and setters are one symbol, so count holders instead.
    let holders: FxHashSet<(u32, Option<u32>, Option<TyId>)> = found
        .iter()
        .map(|d| (d.file, g.def(*d).parent, g.def(*d).owner))
        .collect();
    Some(edge(Confidence::Guess, holders.len() as u32, None))
}

/// What a definition itself uses, with certainty, in the order it does.
pub fn used_by(g: &Graph, id: DefId) -> Vec<DefId> {
    let facts = g.file(id.file);
    let mut eval = Eval::new(g);
    let mut out: Vec<DefId> = Vec::new();
    let mut seen = FxHashSet::default();
    for r in facts.refs.iter().filter(|r| r.kind != RefKind::Import) {
        let mut from = r.from;
        while from.is_some_and(|f| f != id.def) {
            from = from.and_then(|f| facts.defs[f as usize].parent);
        }
        if from.is_none() {
            continue;
        }
        if let Resolution::Defs(defs) = eval.resolve(id.file, r)
            && let Some(first) = defs.first()
            && !(first.file == id.file && first.def == id.def)
            && seen.insert(*first)
        {
            out.push(*first);
        }
    }
    out
}

/// Places that still mention a name which no longer leads anywhere.
pub fn dangling(g: &Graph, name: &str, family: Lang, member: bool) -> Vec<Edge> {
    let mut out: Vec<Edge> = (0..g.files.len() as u32)
        .into_par_iter()
        .flat_map_iter(|file| {
            let facts = g.file(file);
            let sym = facts.strings.find(name);
            let sym = sym.filter(|_| facts.lang.family() == family);
            let mut eval = Eval::new(g);
            let mut out = Vec::new();
            for r in facts.refs.iter().filter(|r| Some(r.name) == sym) {
                let is_member = matches!(facts.ty(facts.ref_target(r)), Ty::Attr(..));
                let is_lost = !matches!(eval.resolve(file, r), Resolution::Defs(_));
                if is_lost && is_member == member {
                    out.push(Edge {
                        file,
                        line: r.line,
                        kind: r.kind,
                        confidence: Confidence::Guess,
                        from: r.from,
                        candidates: 1,
                        through: None,
                    });
                }
            }
            out
        })
        .collect();
    out.sort_unstable_by_key(|e| (e.file, e.line));
    out.dedup_by_key(|e| (e.file, e.line));
    out
}

/// Members that carry out a TypeScript interface's member. Calling one is
/// calling the interface, as far as editors are concerned.
fn implementing(g: &Graph, targets: &[DefId]) -> Vec<DefId> {
    let mut out = Vec::new();
    for target in targets {
        let holder = g.holder(*target).filter(|h| {
            g.def(*h).kind == Kind::Interface && g.file(h.file).lang.family() == Lang::JavaScript
        });
        if let Some(holder) = holder {
            out.extend(g.implementing_members(holder, g.name(*target)));
        }
    }
    out
}

/// Members of parent types that `targets` override or implement.
pub fn overridden(g: &Graph, targets: &[DefId]) -> Vec<DefId> {
    let mut eval = Eval::new(g);
    let mut out = Vec::new();
    for target in targets {
        // Constructors are never reached through a parent.
        if matches!(g.name(*target), "__init__" | "constructor" | "__new__") {
            continue;
        }
        let Some(class) = g.holder(*target).filter(|_| g.is_member(*target)) else {
            continue;
        };
        if g.file(target.file).lang == Lang::Rust && g.def(*target).owner.is_some() {
            let trait_ty = g.def(*target).decorated;
            if trait_ty == UNKNOWN {
                continue;
            }
            for tr in eval.trait_targets(target.file, trait_ty) {
                for parent in eval.mro_classes(tr) {
                    out.extend(g.members_named(parent, g.name(*target)));
                }
            }
            continue;
        }
        // Visit bases before their children. A C++ override stays virtual
        // even if an intermediate declaration omits both specifiers.
        let mut virtuals = FxHashSet::default();
        for parent in eval.ancestors(class).into_iter().rev() {
            let found = g.members_named(parent, g.name(*target));
            let matches = found
                .iter()
                .copied()
                .filter(|d| g.same_overload(*d, *target));
            if g.file(target.file).lang == Lang::Cpp {
                if !eval.inherits_virtual(parent, &virtuals)
                    && !matches.clone().any(|id| g.def(id).has(flag::VIRTUAL))
                {
                    continue;
                }
                virtuals.insert(parent);
            }
            out.extend(matches);
        }
        if g.file(target.file).lang == Lang::Go {
            out.extend(satisfied(g, &mut eval, class, g.name(*target)));
        }
    }
    out.retain(|d| !targets.contains(d));
    out.sort_unstable();
    out.dedup();
    out
}

/// Go interface methods that a type implements just by having the methods.
fn satisfied(g: &Graph, eval: &mut Eval, class: DefId, name: &str) -> Vec<DefId> {
    let mut out = Vec::new();
    for method in g.defs_named(name, Some(Lang::Go)) {
        let interface = match g.holder(method) {
            Some(i) if g.def(i).kind == Kind::Interface && i != class => i,
            _ => continue,
        };
        let has_all = g
            .members(interface)
            .into_iter()
            .all(|m| eval.has_member(class, g.name(m)));
        if has_all {
            out.push(method);
        }
    }
    out
}

/// Every name the targets go by, following renaming imports and exports.
fn names_of(g: &Graph, targets: &[DefId], family: Lang) -> FxHashSet<String> {
    let mut names: FxHashSet<String> = targets.iter().map(|t| g.name(*t).to_string()).collect();
    // Members are always reached by their own name.
    if targets.iter().all(|t| g.is_member(*t)) {
        return names;
    }
    for _ in 0..48 {
        let found: Vec<String> = (0..g.files.len() as u32)
            .into_par_iter()
            .filter(|f| g.file(*f).lang.family() == family)
            .flat_map_iter(|f| aliases_in(g, f, targets, &names))
            .collect();
        let before = names.len();
        names.extend(found);
        if names.len() == before {
            break;
        }
    }
    names
}

fn aliases_in(g: &Graph, file: u32, targets: &[DefId], names: &FxHashSet<String>) -> Vec<String> {
    let facts = g.file(file);
    let mut out = Vec::new();
    let mut eval = None;
    for (i, import) in facts.imports.iter().enumerate() {
        let alias = facts.str(import.alias);
        let is_default = matches!(import.what, What::Item(n) if facts.str(n) == "default");
        let known = names.contains(alias) && !(is_default && !names.contains("default"));
        if alias.is_empty() || known || import.what.is_star() {
            continue;
        }
        let renames = match import.what {
            What::Item(name) => names.contains(facts.str(name)),
            What::Path(ty) => names.contains(&facts.type_text(ty)),
            _ => false,
        };
        // Default exports and `module.exports` have no name of their own.
        let unnamed = match import.what {
            What::Item(_) => is_default,
            What::Module => facts.lang.family() == Lang::JavaScript,
            _ => false,
        };
        if renames
            || (unnamed && {
                let eval = eval.get_or_insert_with(|| Eval::new(g));
                let found = eval.imported(file, i as u32);
                found.iter().any(|d| targets.contains(d))
            })
        {
            out.push(alias.to_string());
            // The import statement itself mentions only "default".
            if is_default {
                out.push("default".to_string());
            }
        }
    }
    for (key, ty) in &facts.exports {
        let key = facts.str(*key);
        if !names.contains(key) && names.contains(&facts.type_text(*ty)) {
            out.push(key.to_string());
        }
    }
    out
}
