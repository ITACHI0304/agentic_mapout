//! Works out what a symbolic value stands for by following names, imports,
//! return types and class hierarchies across files.

use crate::facts::*;
use crate::graph::{DefId, Graph, Place, parent_dir};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;

/// Deeper chains are given up on rather than guessed at.
const MAX_DEPTH: usize = 48;
/// Bound on the work for one question, against pathological input.
const MAX_STEPS: u32 = 20_000;
const MAX_VALUES: usize = 12;

/// A symbolic value in the context of its file and, inside a method, of the
/// class it was called on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Expr {
    file: u32,
    ty: TyId,
    this: Option<DefId>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Val {
    Unknown,
    /// Defined outside of the repo.
    External,
    Class(DefId),
    Inst(DefId),
    Generic(DefId, Expr),
    Func(DefId, Option<DefId>),
    /// The parents of the second class, seen from an instance of the first.
    Super(DefId, DefId),
    Place(Place),
    /// An inline module or namespace.
    Module(DefId),
    Seq(Expr),
    Map(Expr, Expr),
    Tuple(Expr),
    Fn(Expr),
    /// The entries of a map, as key and value.
    Entries(Expr, Expr),
    Entry(Expr, Expr),
    /// A container method that gives this when called.
    Gives(Expr),
    /// A container method that gives a sequence of this when called.
    GivesSeq(Expr),
    GivesEntries(Expr, Expr),
}

/// What a name leads to, before asking for its value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Target {
    Def(DefId, Option<DefId>),
    Place(Place),
    External,
    Unknown,
}

/// What a use of a name refers to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Defs(Vec<DefId>),
    /// Known to be defined elsewhere, or known not to exist.
    None,
    /// Nothing is known about it but its name.
    Unknown,
    /// Missing from the class it is used in, but defined by classes below it.
    Below(Vec<DefId>),
    Ambiguous(Vec<DefId>),
}

struct Mro {
    /// Immediate bases for propagating C++ virtual methods along each branch.
    cpp_bases: Vec<DefId>,
    classes: Vec<DefId>,
    /// Some parent is defined outside of the repo.
    external: bool,
    /// Some parent could not be worked out.
    unknown: bool,
}

pub struct Eval<'g> {
    g: &'g Graph,
    memo: FxHashMap<Expr, Rc<[Val]>>,
    mros: FxHashMap<DefId, Rc<Mro>>,
    stack: Vec<Expr>,
    /// Lowest stack position that a value in progress depends on.
    floor: usize,
    steps: u32,
    recursion: usize,
    owners: FxHashMap<(u32, TyId), Vec<DefId>>,
    candidates: FxHashMap<(String, Lang, bool), Rc<[DefId]>>,
    /// Files that a C or C++ file sees through its includes.
    included: FxHashMap<u32, Rc<[u32]>>,
}

/// What calling a method of a container or optional gives back.
enum Container {
    Item,
    Same,
    Other,
}

fn container_method(name: &str) -> Container {
    match name {
        "unwrap" | "expect" | "unwrap_or" | "unwrap_or_else" | "unwrap_or_default" | "get"
        | "get_mut" | "first" | "last" | "pop" | "popleft" | "pop_front" | "pop_back" | "next"
        | "lock" | "read" | "write" | "borrow" | "borrow_mut" | "find" | "at" | "shift"
        | "setdefault" | "peek" | "orElse" | "orElseThrow" | "orElseGet" | "remove" | "poll"
        | "getFirst" | "getLast" | "findFirst" | "findAny" | "send" | "__next__" | "entry"
        | "into" | "try_into" | "or_insert" | "or_insert_with" | "or_default" | "nth" | "min"
        | "max" => Container::Item,
        "iter" | "iter_mut" | "into_iter" | "as_ref" | "as_mut" | "as_deref" | "clone"
        | "cloned" | "copied" | "ok" | "ok_or" | "ok_or_else" | "values" | "values_mut"
        | "into_values" | "rev" | "filter" | "slice" | "sort" | "sorted" | "concat" | "reverse"
        | "copy" | "union" | "intersection" | "difference" | "stream" | "iterator" | "drain"
        | "take" | "skip" | "chain" | "context" | "with_context" | "map_err" | "or" | "or_else"
        | "then" | "catch" | "finally" | "peekable" | "toArray" | "limit" | "distinct"
        | "toSorted" | "toReversed" | "splice" | "__iter__" | "collect" | "to_vec" | "toList"
        | "subList" => Container::Same,
        _ => Container::Other,
    }
}

impl<'g> Eval<'g> {
    pub fn new(g: &'g Graph) -> Eval<'g> {
        Eval {
            g,
            memo: FxHashMap::default(),
            mros: FxHashMap::default(),
            stack: Vec::new(),
            floor: usize::MAX,
            steps: 0,
            recursion: 0,
            owners: FxHashMap::default(),
            candidates: FxHashMap::default(),
            included: FxHashMap::default(),
        }
    }

    // --- questions from outside ---

    /// Types that a member written elsewhere belongs to.
    pub fn owners(&mut self, file: u32, owner: TyId) -> Vec<DefId> {
        if let Some(found) = self.owners.get(&(file, owner)) {
            return found.clone();
        }
        self.steps = 0;
        let targets = self.targets(Expr {
            file,
            ty: owner,
            this: None,
        });
        let mut out = Vec::new();
        for target in targets {
            let Target::Def(def, _) = target else {
                continue;
            };
            // `impl Alias` adds to the type behind the alias.
            for value in self.instance(&Val::Class(def)) {
                if let Val::Inst(def) = value
                    && !out.contains(&def)
                {
                    out.push(def);
                    // An ambiguous owner would multiply every attached member.
                    if out.len() > MAX_VALUES {
                        self.owners.insert((file, owner), Vec::new());
                        return Vec::new();
                    }
                }
            }
        }
        self.owners.insert((file, owner), out.clone());
        out
    }

    pub fn resolve(&mut self, file: u32, r: &Ref) -> Resolution {
        self.steps = 0;
        let expr = Expr {
            file,
            ty: self.g.file(file).ref_target(r),
            this: None,
        };
        let targets = self.targets(expr);
        let mut defs: Vec<DefId> = Vec::new();
        let mut seen = FxHashSet::default();
        for target in &targets {
            if let Target::Def(def, _) = target
                && seen.insert(*def)
            {
                defs.push(*def);
            }
        }
        if self.g.file(file).lang.family() == Lang::C && defs.len() <= 256 {
            self.add_bodies(&mut defs);
        }
        if defs.len() > 1 {
            self.pick_overload(&mut defs, r, file);
            // A matching signature cannot disambiguate unrelated receivers.
            // The declaration and body of one method have the same receiver.
            if self.g.file(file).lang.family() == Lang::C && defs.len() > 1 {
                let mut receivers = targets.iter().filter_map(|target| match target {
                    Target::Def(_, this) => *this,
                    _ => None,
                });
                let first = receivers.next();
                if receivers.any(|id| Some(id) != first)
                    || defs.iter().any(|d| self.g.def(*d).kind.is_type())
                {
                    return Resolution::Ambiguous(defs);
                }
            }
            if matches!(self.g.file(file).lang, Lang::Cpp | Lang::Java)
                && let Some(first) = defs.first()
                && defs.iter().any(|d| !self.g.same_overload(*first, *d))
            {
                return Resolution::Ambiguous(defs);
            }
        }
        if !defs.is_empty() {
            return Resolution::Defs(defs);
        }
        if targets.contains(&Target::Unknown) {
            // Keys of a literal and the like: only a use if the type is known.
            return match self.g.file(file).ty(r.target) {
                Ty::Part(..) => Resolution::None,
                _ => Resolution::Unknown,
            };
        }
        let below = self.below(expr);
        if below.is_empty() {
            Resolution::None
        } else {
            Resolution::Below(below)
        }
    }

    /// Adds the bodies of C functions that are only declared where they are used.
    fn add_bodies(&mut self, defs: &mut Vec<DefId>) {
        let g = self.g;
        let mut seen: FxHashSet<_> = defs.iter().copied().collect();
        for i in 0..defs.len() {
            if !g.def(defs[i]).has(flag::DECL) {
                continue;
            }
            let found = g.other_halves(defs[i]);
            for def in found {
                if !g.def(def).has(flag::DECL) && seen.insert(def) {
                    defs.push(def);
                }
            }
        }
    }

    /// Definitions an unknown use could mean, going by its name alone.
    pub fn candidates(&mut self, file: u32, r: &Ref) -> Rc<[DefId]> {
        let facts = self.g.file(file);
        let member = matches!(facts.ty(facts.ref_target(r)), Ty::Attr(..));
        let name = facts.str(r.name).to_string();
        let family = facts.lang.family();
        let g = self.g;
        self.candidates
            .entry((name, family, member))
            .or_insert_with_key(|(name, family, member)| {
                let all = g.defs_named(name, Some(*family));
                all.into_iter()
                    .filter(|d| match member {
                        true => g.is_member(*d),
                        false => !g.is_member(*d),
                    })
                    .collect()
            })
            .clone()
    }

    /// Definitions that import `index` binds, following re-exports.
    pub fn imported(&mut self, file: u32, index: u32) -> Vec<DefId> {
        self.steps = 0;
        let targets = self.import_targets(file, index, 0);
        targets
            .into_iter()
            .filter_map(|t| match t {
                Target::Def(def, _) => Some(def),
                _ => None,
            })
            .collect()
    }

    /// Parents of a class, nearest first, without the class itself.
    pub fn ancestors(&mut self, class: DefId) -> Vec<DefId> {
        self.steps = 0;
        self.mro(class).classes.iter().skip(1).copied().collect()
    }

    pub fn inherits_virtual(&mut self, class: DefId, virtuals: &FxHashSet<DefId>) -> bool {
        self.mro(class)
            .cpp_bases
            .iter()
            .any(|base| virtuals.contains(base))
    }

    pub fn has_member(&mut self, class: DefId, name: &str) -> bool {
        self.steps = 0;
        !self.member(class, name, None).defs.is_empty()
    }

    // --- values ---

    fn eval(&mut self, expr: Expr) -> Rc<[Val]> {
        if let Some(known) = self.memo.get(&expr) {
            return known.clone();
        }
        self.steps += 1;
        if let Some(at) = self.stack.iter().position(|e| *e == expr) {
            // Part of its own definition: adds nothing new.
            self.floor = self.floor.min(at);
            return Rc::new([]);
        }
        if self.stack.len() >= MAX_DEPTH || self.steps > MAX_STEPS {
            self.floor = 0;
            return Rc::new([Val::Unknown]);
        }
        let position = self.stack.len();
        self.stack.push(expr);
        let mut values: Vec<Val> = Vec::new();
        for value in self.compute(expr) {
            if values.len() < MAX_VALUES && !values.contains(&value) {
                values.push(value);
            }
        }
        self.stack.pop();
        let values: Rc<[Val]> = values.into();
        // A value cut short by a cycle depends on where the question started,
        // so remembering it would make answers depend on their order.
        if self.floor >= position {
            self.floor = usize::MAX;
            self.memo.insert(expr, values.clone());
        }
        values
    }

    fn compute(&mut self, expr: Expr) -> Vec<Val> {
        let Expr { file, this, .. } = expr;
        let at = |ty: TyId| Expr { file, ty, this };
        let own = |def: u32| DefId { file, def };
        let g = self.g;
        match g.file(file).ty(expr.ty) {
            Ty::Unknown => vec![Val::Unknown],
            Ty::Nothing => Vec::new(),
            Ty::External | Ty::Builtin(_) | Ty::ModulePath(_) => vec![Val::External],
            Ty::Scoped(..)
            | Ty::Name(..)
            | Ty::Attr(..)
            | Ty::Part(..)
            | Ty::Def(_)
            | Ty::Import(_) => {
                if let Ty::Attr(object, name) = g.file(file).ty(expr.ty) {
                    let special = self.builtin_member(at(*object), g.file(file).str(*name));
                    if !special.is_empty() {
                        return special;
                    }
                }
                let targets = self.targets(expr);
                if targets.is_empty() {
                    return vec![Val::Unknown];
                }
                targets.into_iter().flat_map(|t| self.value_of(t)).collect()
            }
            Ty::SelfInst(class) => vec![Val::Inst(self.receiver(this, own(*class)))],
            Ty::SelfClass(class) => vec![Val::Class(self.receiver(this, own(*class)))],
            Ty::Super(class) => {
                let class = own(*class);
                vec![Val::Super(self.receiver(this, class), class)]
            }
            Ty::Call(callee, args) => self.call_with(at(*callee), args),
            Ty::Applied(inner, types) => {
                let values = self.eval(at(*inner));
                // A project type can shadow a prelude smart pointer.
                if g.file(file).lang == Lang::Rust
                    && let Some(first) = types.first()
                    && crate::lang::TRANSPARENT.contains(&g.file(file).type_text(*inner).as_str())
                    && !values.iter().any(|v| matches!(v, Val::Inst(_)))
                {
                    return self.eval(at(*first)).to_vec();
                }
                values
                    .iter()
                    .map(|v| match v {
                        Val::Inst(id) if !g.def(*id).type_params.is_empty() => {
                            Val::Generic(*id, expr)
                        }
                        _ => v.clone(),
                    })
                    .collect()
            }
            Ty::Param(_, inner) => self.eval(at(*inner)).to_vec(),
            Ty::Mapped(callee, item) => self.mapped(at(*callee), at(*item)),
            Ty::Inst(class) => {
                let classes = self.eval(at(*class));
                classes.iter().flat_map(|v| self.instance(v)).collect()
            }
            Ty::Seq(item) => vec![Val::Seq(at(*item))],
            Ty::Map(key, value) => vec![Val::Map(at(*key), at(*value))],
            Ty::Tuple(_) => vec![Val::Tuple(expr)],
            Ty::Fn(..) => vec![Val::Fn(expr)],
            Ty::Elem(source) => {
                let source = self.eval(at(*source));
                source.iter().flat_map(|v| self.item(v)).collect()
            }
            Ty::Index(source) => {
                let source = self.eval(at(*source));
                source.iter().flat_map(|v| self.indexed(v)).collect()
            }
            Ty::Nth(source, n) => {
                let source = self.eval(at(*source));
                source.iter().flat_map(|v| self.nth(v, *n)).collect()
            }
            Ty::Unwrap(source) => {
                let source = self.eval(at(*source));
                let mut out = Vec::new();
                for value in source.iter() {
                    match value {
                        Val::Seq(item) => out.extend(self.eval(*item).iter().cloned()),
                        other => out.push(other.clone()),
                    }
                }
                out
            }
            Ty::Enter(source) => {
                let source = self.eval(at(*source));
                source.iter().flat_map(|v| self.entered(v)).collect()
            }
            Ty::Union(parts) => {
                let mut out = Vec::new();
                for part in parts.iter() {
                    out.extend(self.eval(at(*part)).iter().cloned());
                }
                out
            }
            Ty::ArgOf { callee, arg, param } => {
                let item = match *param {
                    u8::MAX => Vec::new(),
                    param => self.callback_item(at(*callee), param),
                };
                if !item.is_empty() {
                    return item;
                }
                let callees = self.eval(at(*callee));
                let mut out = Vec::new();
                for callee in callees.iter() {
                    out.extend(self.argument(callee, *arg, *param));
                }
                if out.is_empty() {
                    out.push(Val::Unknown);
                }
                out
            }
        }
    }

    /// What a container hands to a callback, as in `items.forEach(fn)`.
    fn callback_item(&mut self, callee: Expr, param: u8) -> Vec<Val> {
        let g = self.g;
        let facts = g.file(callee.file);
        let Ty::Attr(object, name) = facts.ty(callee.ty) else {
            return Vec::new();
        };
        let position = match facts.str(*name) {
            "reduce" | "reduceRight" | "fold" => 1,
            _ => 0,
        };
        let mut out = Vec::new();
        let object = Expr {
            ty: *object,
            ..callee
        };
        for value in self.eval(object).iter() {
            match value {
                Val::Seq(item) if param == position => out.extend(self.eval(*item).iter().cloned()),
                Val::Map(key, item) => {
                    let part = if param == 0 { item } else { key };
                    out.extend(self.eval(*part).iter().cloned());
                }
                // An optional that was already taken as its value.
                Val::Inst(_) if param == 0 && self.is_combinator(value, facts.str(*name)) => {
                    out.push(value.clone());
                }
                _ => {}
            }
        }
        out
    }

    /// Whether `name` is something only an optional or iterator has.
    fn is_combinator(&mut self, value: &Val, name: &str) -> bool {
        let known = matches!(
            name,
            "map"
                | "and_then"
                | "filter"
                | "is_some_and"
                | "is_none_or"
                | "map_or"
                | "map_or_else"
                | "inspect"
                | "flatMap"
                | "ifPresent"
        );
        match value {
            Val::Inst(id) if known => self.member(*id, name, None).defs.is_empty(),
            _ => false,
        }
    }

    /// `items.map(fn)` for containers, an ordinary call for the rest.
    fn mapped(&mut self, callee: Expr, item: Expr) -> Vec<Val> {
        let g = self.g;
        let facts = g.file(callee.file);
        if let Ty::Attr(object, name) = facts.ty(callee.ty) {
            let object = Expr {
                ty: *object,
                ..callee
            };
            let objects = self.eval(object);
            let is_container = objects
                .iter()
                .any(|v| matches!(v, Val::Seq(_) | Val::Entries(..)));
            let is_optional = |eval: &mut Self| {
                let name = facts.str(*name);
                objects.iter().any(|v| eval.is_combinator(v, name))
            };
            if matches!(facts.str(*name), "map" | "and_then" | "flatMap") && is_optional(self) {
                return self.eval(item).to_vec();
            }
            if is_container {
                match facts.str(*name) {
                    "map" => return vec![Val::Seq(item)],
                    "then" | "flatMap" | "flat_map" | "and_then" | "filter_map" => {
                        let items = self.eval(item);
                        let nested = items.iter().any(|v| matches!(v, Val::Seq(_)));
                        return if nested {
                            items.to_vec()
                        } else {
                            vec![Val::Seq(item)]
                        };
                    }
                    _ => {}
                }
            }
        }
        let callees = self.eval(callee);
        callees.iter().flat_map(|v| self.call(v)).collect()
    }

    /// The class a method runs on: the one it was called on, when that is the
    /// class it is written in or one below it.
    fn receiver(&mut self, this: Option<DefId>, class: DefId) -> DefId {
        match this {
            Some(actual) if actual != class && self.mro(actual).classes.contains(&class) => actual,
            _ => class,
        }
    }

    fn value_of(&mut self, target: Target) -> Vec<Val> {
        let (id, this) = match target {
            Target::Def(id, this) => (id, this),
            Target::Place(place) => return vec![Val::Place(place)],
            Target::External => return vec![Val::External],
            Target::Unknown => return vec![Val::Unknown],
        };
        let def = self.g.def(id);
        let at = |ty: TyId| Expr {
            file: id.file,
            ty,
            this,
        };
        match def.kind {
            Kind::Function | Kind::Method if def.has(flag::PROPERTY) => {
                self.eval(at(def.ty)).to_vec()
            }
            Kind::Function | Kind::Method => {
                if def.decorated != UNKNOWN && def.decorated != NOTHING {
                    // Trust a decorator only when it clearly makes an object.
                    let made = self.eval(at(def.decorated));
                    let made: Vec<Val> = made
                        .iter()
                        .filter(|v| matches!(v, Val::Inst(_)))
                        .cloned()
                        .collect();
                    if !made.is_empty() {
                        return made;
                    }
                }
                vec![Val::Func(id, this)]
            }
            k if k.is_type() => vec![Val::Class(id)],
            Kind::Module => vec![match self.module_file(id) {
                Some(file) => Val::Place(Place::File(file)),
                None => Val::Module(id),
            }],
            Kind::Field if def.has(flag::COMPONENT) => {
                // Inside the record the component is also an ordinary field.
                let mut values = self.eval(at(def.ty)).to_vec();
                values.push(Val::Gives(at(def.ty)));
                values
            }
            Kind::Macro | Kind::Test => vec![Val::Unknown],
            _ => self.eval(at(def.ty)).to_vec(),
        }
    }

    /// File of a Rust `mod name;`, or `None` when the module is inline.
    fn module_file(&self, id: DefId) -> Option<u32> {
        let def = self.g.def(id);
        if !def.has(flag::DECL) || self.g.file(id.file).lang != Lang::Rust {
            return None;
        }
        let file = self.g.file(id.file);
        let mut outer = Vec::new();
        let mut parent = def.parent;
        while let Some(p) = parent {
            outer.push(file.def_name(p));
            parent = file.defs[p as usize].parent;
        }
        outer.reverse();
        if let Ty::ModulePath(sym) = file.ty(def.ty) {
            return self.g.rust_path(id.file, &outer, file.str(*sym));
        }
        self.g
            .rust_submodule(id.file, &outer, file.def_name(id.def))
    }

    /// Calls the named special method, as `x[i]` calls `__getitem__`.
    fn call_method(&mut self, class: DefId, names: &[&str]) -> Option<Vec<Val>> {
        for name in names {
            let found = self.member(class, name, None);
            if !found.defs.is_empty() {
                let mut out = Vec::new();
                for def in found.defs {
                    out.extend(self.call(&Val::Func(def, Some(class))));
                }
                return Some(out);
            }
        }
        None
    }

    fn call(&mut self, callee: &Val) -> Vec<Val> {
        match callee {
            Val::Class(_) => self.instance(callee),
            Val::Func(id, this) => {
                let def = self.g.def(*id);
                let result = self.eval(Expr {
                    file: id.file,
                    ty: def.ty,
                    this: *this,
                });
                result.to_vec()
            }
            // `Variant(x)` makes a value of the enum.
            Val::Inst(class) if self.g.def(*class).kind == Kind::Enum => vec![callee.clone()],
            Val::Inst(class) | Val::Generic(class, _) => self
                .call_method(*class, &["__call__", "()"])
                .unwrap_or_else(|| vec![Val::Unknown]),
            Val::Fn(expr) => match self.g.file(expr.file).ty(expr.ty) {
                Ty::Fn(_, ret) => self.eval(Expr { ty: *ret, ..*expr }).to_vec(),
                _ => vec![Val::Unknown],
            },
            Val::Gives(expr) => self.eval(*expr).to_vec(),
            Val::GivesSeq(item) => vec![Val::Seq(*item)],
            Val::GivesEntries(k, v) => vec![Val::Entries(*k, *v)],
            Val::External | Val::Seq(_) | Val::Map(..) | Val::Tuple(_) => vec![Val::External],
            _ => vec![Val::Unknown],
        }
    }

    /// A call whose arguments may decide which overload runs and what its type
    /// parameters stand for.
    fn call_with(&mut self, callee: Expr, args: &[TyId]) -> Vec<Val> {
        let args: Vec<Expr> = args.iter().map(|ty| Expr { ty: *ty, ..callee }).collect();
        let applied: Vec<Expr> = match self.g.file(callee.file).ty(callee.ty) {
            Ty::Applied(_, types) => types.iter().map(|ty| Expr { ty: *ty, ..callee }).collect(),
            _ => Vec::new(),
        };
        let callees = self.eval(callee);
        let mut chosen: Vec<&Val> = callees.iter().collect();
        if self.g.file(callee.file).lang == Lang::Java
            && chosen.iter().any(|v| matches!(v, Val::Gives(_)))
        {
            chosen.retain(|v| matches!(v, Val::Gives(_)));
        }
        if chosen.len() > 1 && matches!(self.g.file(callee.file).lang, Lang::Java | Lang::Cpp) {
            let mut defs: Vec<_> = chosen
                .iter()
                .filter_map(|v| match v {
                    Val::Func(id, _) => Some(*id),
                    _ => None,
                })
                .collect();
            if !defs.is_empty() {
                self.select_arguments(&mut defs, args.len().min(254) as u8, &args);
                if let Some(first) = defs.first()
                    && defs.iter().any(|d| !self.g.same_overload(*first, *d))
                {
                    // An unresolved overload cannot certify a downstream receiver.
                    return vec![Val::Unknown];
                }
                chosen.retain(|v| matches!(v,Val::Func(id,_) if defs.contains(id)));
            }
        }
        if chosen.len() > 1 && !args.is_empty() {
            let accepts: Vec<bool> = chosen.iter().map(|v| self.accepts(v, &args)).collect();
            if accepts.contains(&true) {
                let mut keep = accepts.into_iter();
                chosen.retain(|_| keep.next().unwrap_or(true));
            }
        }
        // An implementation behind overloads only repeats them loosely.
        let is_overload = |v: &&Val| matches!(v, Val::Func(d, _) if self.g.def(*d).has(flag::DECL));
        if chosen.iter().any(is_overload) {
            chosen.retain(is_overload);
        }
        let mut out = Vec::new();
        for callee in chosen {
            let bound = match callee {
                Val::Func(id, this) => self.bind_types(*id, *this, &args, &applied),
                _ => Vec::new(),
            };
            match callee {
                Val::Func(id, this) if !bound.is_empty() => {
                    let ret = Expr {
                        file: id.file,
                        ty: self.g.def(*id).ty,
                        this: *this,
                    };
                    out.extend(self.substitute(ret, &bound));
                }
                _ => out.extend(self.call(callee)),
            }
        }
        out
    }

    fn matches_arguments(&mut self, id: DefId, args: &[Expr]) -> bool {
        let g = self.g;
        let mut known = false;
        for (&ty, arg) in g.def(id).params.iter().zip(args) {
            let param = Expr {
                file: id.file,
                ty,
                this: None,
            };
            let given = self.eval(*arg);
            let wanted = self.eval(param);
            match (&*given, &*wanted) {
                ([Val::Inst(a)], [Val::Inst(b)]) => {
                    if a != b {
                        return false;
                    }
                    known = true;
                }
                _ => {
                    let name = g.file(arg.file).type_text(arg.ty);
                    let expected = g.file(id.file).type_text(ty);
                    if name.is_empty() || expected.is_empty() {
                        continue;
                    }
                    if matches!(g.file(arg.file).ty(arg.ty), Ty::Inst(_) | Ty::Builtin(_)) {
                        if name != expected {
                            return false;
                        }
                        known = true;
                    }
                }
            }
        }
        known
    }

    /// Whether the known types of arguments are ones a function takes.
    fn accepts(&mut self, callee: &Val, args: &[Expr]) -> bool {
        let Val::Func(id, this) = callee else {
            return true;
        };
        for (i, arg) in args.iter().enumerate() {
            let Some(param) = self.parameter(*id, *this, i.min(254) as u8) else {
                return false;
            };
            let (wanted, given) = (self.eval(param), self.eval(*arg));
            let known = |v: &Val| matches!(v, Val::Class(_) | Val::Inst(_) | Val::Generic(..));
            if wanted.is_empty() || given.is_empty() {
                continue;
            }
            if !wanted.iter().all(known) || !given.iter().all(known) {
                continue;
            }
            let fits = given.iter().any(|g| {
                wanted.iter().any(|w| match (g, w) {
                    (Val::Class(a), Val::Class(b))
                    | (Val::Inst(a) | Val::Generic(a, _), Val::Inst(b) | Val::Generic(b, _)) => {
                        self.mro(*a).classes.contains(b)
                    }
                    _ => false,
                })
            });
            if !fits {
                return false;
            }
        }
        true
    }

    /// What a function's type parameters stand for in one call.
    fn bind_types(
        &mut self,
        id: DefId,
        this: Option<DefId>,
        args: &[Expr],
        applied: &[Expr],
    ) -> Vec<(TyId, Expr)> {
        let def = self.g.def(id);
        let mut bound: Vec<(TyId, Expr)> = Vec::new();
        for (param, given) in def.type_params.iter().zip(applied) {
            bound.push((*param, *given));
        }
        if !bound.is_empty() || !self.is_generic(id.file, def.ty, 0) {
            return bound;
        }
        for (i, arg) in args.iter().enumerate() {
            if let Some(param) = self.parameter(id, this, i.min(254) as u8) {
                self.unify(param, *arg, &mut bound, 0);
            }
        }
        bound
    }

    /// Whether a type is, or directly holds, a type parameter.
    fn is_generic(&mut self, file: u32, ty: TyId, depth: u8) -> bool {
        let g = self.g;
        if depth > 4 {
            return false;
        }
        match g.file(file).ty(ty) {
            Ty::Param(..) => true,
            Ty::Name(sym, 0) if g.file(file).lang == Lang::Python => {
                let mut named = g.named_in(file, 0, g.file(file).str(*sym));
                named.any(|d| g.def(d).signature.contains("TypeVar("))
                    || self.lookup(file, g.file(file).str(*sym), 0).iter().any(
                        |t| matches!(t, Target::Def(d, _) if g.def(*d).signature.contains("TypeVar(")),
                    )
            }
            Ty::Inst(inner) | Ty::Seq(inner) | Ty::Map(_, inner) => {
                self.is_generic(file, *inner, depth + 1)
            }
            Ty::Union(parts) => parts.iter().any(|p| self.is_generic(file, *p, depth + 1)),
            _ => false,
        }
    }

    fn unify(&mut self, param: Expr, arg: Expr, bound: &mut Vec<(TyId, Expr)>, depth: u8) {
        let g = self.g;
        if depth > 4
            || !matches!(g.file(param.file).ty(param.ty), Ty::Fn(..))
                && !self.is_generic(param.file, param.ty, 0)
        {
            return;
        }
        let inner = |ty: TyId| Expr { ty, ..param };
        match g.file(param.file).ty(param.ty) {
            Ty::Param(..) | Ty::Name(..) => bound.push((param.ty, arg)),
            Ty::Inst(name) if matches!(g.file(param.file).ty(*name), Ty::Name(..)) => {
                bound.push((param.ty, arg));
            }
            Ty::Seq(item) => {
                for value in self.eval(arg).iter() {
                    if let Val::Seq(given) = value {
                        self.unify(inner(*item), *given, bound, depth + 1);
                    }
                }
            }
            Ty::Map(_, item) => {
                for value in self.eval(arg).iter() {
                    if let Val::Map(_, given) = value {
                        self.unify(inner(*item), *given, bound, depth + 1);
                    }
                }
            }
            Ty::Fn(_, ret) => {
                for value in self.eval(arg).iter() {
                    match value {
                        Val::Fn(f) => {
                            if let Ty::Fn(_, given) = g.file(f.file).ty(f.ty) {
                                let given = Expr { ty: *given, ..*f };
                                self.unify(inner(*ret), given, bound, depth + 1);
                            }
                        }
                        // A constructor makes instances of its class.
                        Val::Class(_) => bound.push((*ret, arg)),
                        _ => {}
                    }
                }
            }
            Ty::Union(parts) => {
                for part in parts.iter() {
                    self.unify(inner(*part), arg, bound, depth + 1);
                }
            }
            _ => {}
        }
    }

    /// Value of a return type with its type parameters filled in.
    fn substitute(&mut self, ret: Expr, bound: &[(TyId, Expr)]) -> Vec<Val> {
        let g = self.g;
        let given = |ty: TyId| bound.iter().find(|(p, _)| *p == ty).map(|(_, e)| *e);
        if let Some(expr) = given(ret.ty) {
            // `new () => T` binds the class; what comes back is an instance.
            let values = self.eval(expr);
            return values.iter().flat_map(|v| self.instance(v)).collect();
        }
        match g.file(ret.file).ty(ret.ty) {
            Ty::Inst(class) if given(*class).is_some() => {
                let class = given(*class).map(|e| self.eval(e));
                let classes = class.iter().flat_map(|c| c.iter());
                classes.flat_map(|v| self.instance(v)).collect()
            }
            Ty::Seq(item) if given(*item).is_some() => {
                given(*item).map(Val::Seq).into_iter().collect()
            }
            Ty::Union(parts) => {
                let mut out = Vec::new();
                for part in parts.iter() {
                    out.extend(self.substitute(Expr { ty: *part, ..ret }, bound));
                }
                out
            }
            _ => self.eval(ret).to_vec(),
        }
    }

    fn instance(&mut self, class: &Val) -> Vec<Val> {
        match class {
            Val::Class(id) => {
                let def = self.g.def(*id);
                if def.kind != Kind::Type {
                    return vec![Val::Inst(*id)];
                }
                // An alias stands for what it is defined as.
                let same = self.g.file(id.file).ty(def.ty) == &Ty::SelfInst(id.def);
                if same {
                    return vec![Val::Inst(*id)];
                }
                self.eval(Expr {
                    file: id.file,
                    ty: def.ty,
                    this: None,
                })
                .to_vec()
            }
            // Members written on the class itself, as with namespaces.
            Val::Place(_) | Val::Module(_) | Val::Func(..) => vec![Val::Unknown],
            other => vec![other.clone()],
        }
    }

    fn item(&mut self, source: &Val) -> Vec<Val> {
        match source {
            Val::Seq(item) | Val::Map(item, _) => self.eval(*item).to_vec(),
            Val::Entries(k, v) => vec![Val::Entry(*k, *v)],
            Val::Tuple(expr) => self.tuple_items(*expr, None),
            Val::Inst(class) => match self.call_method(*class, &["__iter__", "__getitem__"]) {
                Some(iterators) => iterators
                    .iter()
                    .flat_map(|v| match v {
                        Val::Inst(iterator) => self
                            .call_method(*iterator, &["__next__"])
                            .unwrap_or_else(|| vec![Val::Unknown]),
                        other => self.item(other),
                    })
                    .collect(),
                None => vec![Val::Unknown],
            },
            Val::Class(class) if self.g.def(*class).kind == Kind::Class => {
                // Iterating over an enum class gives its members.
                vec![Val::Inst(*class)]
            }
            Val::External => vec![Val::External],
            _ => vec![Val::Unknown],
        }
    }

    fn tuple_items(&mut self, expr: Expr, only: Option<u8>) -> Vec<Val> {
        let g = self.g;
        let Ty::Tuple(items) = g.file(expr.file).ty(expr.ty) else {
            return vec![Val::Unknown];
        };
        let picked: Vec<TyId> = match only {
            Some(n) => items.get(n as usize).copied().into_iter().collect(),
            None => items.to_vec(),
        };
        let mut out = Vec::new();
        for ty in picked {
            out.extend(self.eval(Expr { ty, ..expr }).iter().cloned());
        }
        out
    }

    fn indexed(&mut self, source: &Val) -> Vec<Val> {
        match source {
            Val::Seq(item) | Val::Map(_, item) => self.eval(*item).to_vec(),
            Val::Tuple(expr) => self.tuple_items(*expr, None),
            // `Base[T]` is still Base.
            Val::Class(_) | Val::Func(..) => vec![source.clone()],
            Val::Inst(class) | Val::Generic(class, _) => self
                .call_method(*class, &["__getitem__"])
                .unwrap_or_else(|| vec![Val::Unknown]),
            Val::External => vec![Val::External],
            _ => vec![Val::Unknown],
        }
    }

    fn nth(&mut self, source: &Val, n: u8) -> Vec<Val> {
        match source {
            Val::Tuple(expr) => self.tuple_items(*expr, Some(n)),
            Val::Entry(k, v) | Val::Map(k, v) => match n {
                0 => self.eval(*k).to_vec(),
                _ => self.eval(*v).to_vec(),
            },
            Val::Seq(item) => self.eval(*item).to_vec(),
            Val::External => vec![Val::External],
            // `value, ok := m[key]`
            Val::Inst(class) if self.g.file(class.file).lang == Lang::Go => match n {
                0 => vec![source.clone()],
                _ => vec![Val::External],
            },
            _ => vec![Val::Unknown],
        }
    }

    fn entered(&mut self, source: &Val) -> Vec<Val> {
        match source {
            Val::Seq(item) => self.eval(*item).to_vec(),
            Val::Inst(class) => {
                let entered = self.call_method(*class, &["__enter__", "__aenter__"]);
                match entered {
                    Some(values) if !values.is_empty() && !values.contains(&Val::Unknown) => values,
                    _ => vec![source.clone()],
                }
            }
            other => vec![other.clone()],
        }
    }

    /// Type of parameter `param` of the function that `callee` expects as its
    /// argument `arg`.
    fn argument(&mut self, callee: &Val, arg: u8, param: u8) -> Vec<Val> {
        let expected: Vec<Expr> = match callee {
            Val::Func(id, this) => self.parameter(*id, *this, arg).into_iter().collect(),
            Val::Class(class) => {
                let found = self.member(*class, "constructor", None).defs;
                let found = if found.is_empty() {
                    self.member(*class, "__init__", None).defs
                } else {
                    found
                };
                found
                    .into_iter()
                    .filter_map(|d| self.parameter(d, Some(*class), arg))
                    .collect()
            }
            Val::Inst(class) | Val::Generic(class, _) if arg != u8::MAX => {
                let signatures = self.member(*class, "()", None).defs;
                signatures
                    .into_iter()
                    .filter_map(|d| self.parameter(d, Some(*class), arg))
                    .collect()
            }
            Val::Fn(expr) if arg == u8::MAX => vec![*expr],
            Val::Fn(expr) => match self.g.file(expr.file).ty(expr.ty) {
                Ty::Fn(params, _) => params
                    .get(arg as usize)
                    .map(|ty| Expr { ty: *ty, ..*expr })
                    .into_iter()
                    .collect(),
                _ => Vec::new(),
            },
            // Callbacks of `map`, `forEach` and the like get the items.
            Val::Gives(_) | Val::GivesSeq(_) | Val::External => return vec![Val::External],
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        for expr in expected {
            if param == u8::MAX {
                out.extend(self.eval(expr).iter().cloned());
                continue;
            }
            for value in self.eval(expr).iter() {
                match value {
                    Val::Fn(f) => {
                        if let Ty::Fn(params, _) = self.g.file(f.file).ty(f.ty)
                            && let Some(ty) = params.get(param as usize)
                        {
                            out.extend(self.eval(Expr { ty: *ty, ..*f }).iter().cloned());
                        }
                    }
                    Val::Inst(class) | Val::Generic(class, _) => {
                        for signature in self.member(*class, "()", None).defs {
                            if let Some(p) = self.parameter(signature, Some(*class), param) {
                                out.extend(self.eval(p).iter().cloned());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        out.retain(|v| *v != Val::Unknown);
        out
    }

    /// Declared type of a function's parameter, counting a variadic one for
    /// every argument from its position on.
    fn parameter(&mut self, id: DefId, this: Option<DefId>, arg: u8) -> Option<Expr> {
        let def = self.g.def(id);
        // Python methods list the receiver first.
        let method = self.g.file(id.file).lang == Lang::Python
            && def.kind == Kind::Method
            && !def.has(flag::STATIC);
        let arg = arg as usize + usize::from(method);
        let last = def.params.len().checked_sub(1)?;
        let expr = |ty: TyId| Expr {
            file: id.file,
            ty,
            this,
        };
        if def.has(flag::VARIADIC) && arg >= last {
            // The declared type is the list; what matters is one item of it.
            let list = self.eval(expr(def.params[last]));
            return list.iter().find_map(|v| match v {
                Val::Seq(item) => Some(*item),
                Val::Tuple(tuple) => match self.g.file(tuple.file).ty(tuple.ty) {
                    Ty::Tuple(items) => {
                        let item = items.get(arg - last).or(items.last())?;
                        Some(Expr {
                            ty: *item,
                            ..*tuple
                        })
                    }
                    _ => None,
                },
                _ => None,
            });
        }
        def.params.get(arg).map(|ty| expr(*ty))
    }

    /// Methods of built-in containers, which have no definition to point to.
    fn builtin_member(&mut self, object: Expr, name: &str) -> Vec<Val> {
        let mut out = Vec::new();
        for value in self.eval(object).iter() {
            match value {
                // The error side of a result was not kept.
                Val::Seq(_) if matches!(name, "unwrap_err" | "expect_err" | "err") => {
                    out.push(Val::Unknown);
                }
                Val::Seq(item) => out.push(match container_method(name) {
                    Container::Item => Val::Gives(*item),
                    Container::Same => match self.same_container(object) {
                        Some(expr) => Val::Gives(expr),
                        None => Val::External,
                    },
                    Container::Other => Val::External,
                }),
                Val::Map(key, item) => match name {
                    "values" | "itervalues" | "into_values" | "values_mut" => {
                        out.push(Val::GivesSeq(*item));
                    }
                    "keys" | "into_keys" | "keySet" => out.push(Val::GivesSeq(*key)),
                    "items" | "iter" | "entries" | "entrySet" | "iter_mut" | "into_iter" => {
                        out.push(Val::GivesEntries(*key, *item));
                    }
                    "copy" | "clone" => out.push(Val::Gives(object)),
                    "get" | "pop" | "setdefault" | "get_mut" | "remove" | "getOrDefault"
                    | "computeIfAbsent" => out.push(Val::Gives(*item)),
                    _ => out.push(Val::External),
                },
                Val::Generic(id, application) => {
                    let g = self.g;
                    let Ty::Applied(_, args) = g.file(application.file).ty(application.ty) else {
                        continue;
                    };
                    for member in self.member(*id, name, None).defs {
                        let def = g.def(member);
                        // An impl can rename and reorder the receiver's parameters.
                        let params = match def.owner.map(|ty| g.file(member.file).ty(ty)) {
                            Some(Ty::Applied(_, params)) => params.as_ref(),
                            _ if member.file == id.file => g.def(*id).type_params.as_slice(),
                            _ => continue,
                        };
                        if !def.type_params.contains(&def.ty)
                            && let Some(index) = params.iter().position(|p| *p == def.ty)
                            && let Some(ty) = args.get(index)
                        {
                            let arg = Expr {
                                ty: *ty,
                                ..*application
                            };
                            if def.kind.is_callable() || def.has(flag::COMPONENT) {
                                out.push(Val::Gives(arg));
                            }
                            if !def.kind.is_callable() {
                                out.extend(self.eval(arg).iter().cloned());
                            }
                        }
                    }
                }
                Val::Class(id) | Val::Inst(id)
                    if self.g.file(id.file).lang == Lang::Rust
                        && self.member(*id, name, None).defs.is_empty() =>
                {
                    out.extend(derived(value, object, name))
                }
                _ => {}
            }
        }
        out
    }

    /// The container itself, for methods that return another of its kind.
    fn same_container(&mut self, object: Expr) -> Option<Expr> {
        let values = self.eval(object);
        (values.len() == 1).then_some(object)
    }

    // --- names ---

    fn targets(&mut self, expr: Expr) -> Vec<Target> {
        if self.recursion >= MAX_DEPTH || self.steps >= MAX_STEPS {
            return vec![Target::Unknown];
        }
        self.recursion += 1;
        self.steps += 1;
        let result = self.targets_inner(expr);
        self.recursion -= 1;
        result
    }
    fn targets_inner(&mut self, expr: Expr) -> Vec<Target> {
        let Expr { file, this, .. } = expr;
        let g = self.g;
        let facts = g.file(file);
        match facts.ty(expr.ty) {
            Ty::Scoped(inner, spaces) => {
                let Ty::Name(sym, encl) = facts.ty(*inner) else {
                    return Vec::new();
                };
                let name = facts.str(*sym);
                let found = self.lookup(file, name, *encl);
                if found.iter().any(|t| matches!(t, Target::Def(..))) {
                    return found;
                }
                let mut local = Vec::new();
                for space in spaces {
                    for v in self.eval(Expr { ty: *space, ..expr }).iter() {
                        local.extend(self.member_targets(v, name));
                    }
                }
                if local.is_empty() { found } else { local }
            }
            Ty::Name(sym, encl) => self.lookup(file, facts.str(*sym), *encl),
            Ty::Attr(object, sym) => {
                let name = facts.str(*sym);
                let objects = self.eval(Expr {
                    ty: *object,
                    ..expr
                });
                let mut out = Vec::new();
                let mut seen = FxHashSet::default();
                for value in objects.iter() {
                    if facts.lang == Lang::Rust
                        && let Some((f, e)) = match value {
                            Val::Place(Place::File(f)) => Some((*f, 0)),
                            Val::Module(id) => Some(self.rust_scope(*id)),
                            _ => None,
                        }
                    {
                        if name == "super" {
                            out.extend(self.rust_keyword(f, name, e).unwrap_or_default());
                        } else {
                            let mut root = *object;
                            while let Ty::Attr(parent, _) = facts.ty(root) {
                                root = *parent;
                            }
                            let scope = match facts.ty(root) {
                                Ty::Name(_, scope) => *scope,
                                _ => 0,
                            };
                            out.extend(self.file_scope(f, e, name, Some((file, scope)), 0));
                        }
                        continue;
                    }
                    for target in self.member_targets(value, name) {
                        if seen.insert(target) {
                            out.push(target);
                        }
                    }
                }
                if objects.is_empty() {
                    out.push(Target::Unknown);
                }
                out
            }
            Ty::Part(path, sym) if facts.lang != Lang::Rust => {
                let name = facts.str(*sym);
                let objects = self.eval(Expr { ty: *path, ..expr });
                let found = objects.iter().flat_map(|v| self.member_targets(v, name));
                let found: Vec<Target> = found.collect();
                // Assigning `self.x` uses the parent's `x` if that is a property.
                let is_use = |t: &Target| {
                    facts.lang != Lang::Python
                        || matches!(t, Target::Def(d, _) if g.def(*d).has(flag::PROPERTY))
                };
                found.into_iter().filter(is_use).collect()
            }
            Ty::Part(path, sym) => {
                let name = facts.str(*sym);
                let holders = self.targets(Expr { ty: *path, ..expr });
                let mut out = Vec::new();
                for holder in holders {
                    match holder {
                        // Through an alias or `Self`, ask the type itself.
                        Target::Def(id, _) if g.def(id).kind == Kind::Type => {
                            for value in self.instance(&Val::Class(id)) {
                                out.extend(self.member_targets(&value, name));
                            }
                        }
                        Target::Def(id, _) => {
                            let found = g.members_named(id, name).into_iter();
                            out.extend(found.map(|d| Target::Def(d, None)));
                        }
                        other => out.push(other),
                    }
                }
                out
            }
            Ty::Def(def) | Ty::SelfClass(def) => {
                let id = DefId { file, def: *def };
                // A member reached by its own name keeps its class.
                let this = this.or_else(|| {
                    let parent = g.def(id).parent?;
                    let class = DefId { file, def: parent };
                    g.def(class).kind.is_type().then_some(class)
                });
                vec![Target::Def(id, this)]
            }
            Ty::Import(index) => self.import_targets(file, *index, 0),
            // `Foo[T]`, `&Foo` and similar still name Foo.
            Ty::Inst(inner) | Ty::Index(inner) | Ty::Applied(inner, _) => {
                self.targets(Expr { ty: *inner, ..expr })
            }
            _ => {
                let values = self.eval(expr);
                values
                    .iter()
                    .filter_map(|v| match v {
                        Val::Class(id)
                        | Val::Inst(id)
                        | Val::Generic(id, _)
                        | Val::Func(id, _)
                        | Val::Module(id) => Some(Target::Def(*id, None)),
                        Val::Place(place) => Some(Target::Place(*place)),
                        Val::Unknown => Some(Target::Unknown),
                        _ => None,
                    })
                    .collect()
            }
        }
    }

    fn member_targets(&mut self, value: &Val, name: &str) -> Vec<Target> {
        if self.recursion >= MAX_DEPTH || self.steps >= MAX_STEPS {
            return vec![Target::Unknown];
        }
        self.recursion += 1;
        self.steps += 1;
        let result = self.member_targets_inner(value, name);
        self.recursion -= 1;
        result
    }
    fn member_targets_inner(&mut self, value: &Val, name: &str) -> Vec<Target> {
        if let Val::Class(id) = value
            && self.g.def(*id).kind == Kind::Type
        {
            // An alias has the members of what it stands for.
            let behind = self.instance(value);
            if !behind.contains(&Val::Inst(*id)) {
                let classes = behind.iter().map(|v| match v {
                    Val::Inst(class) => Val::Class(*class),
                    other => other.clone(),
                });
                return classes
                    .flat_map(|v| self.member_targets(&v, name))
                    .collect();
            }
        }
        let (class, this, after) = match value {
            Val::Generic(id, _) | Val::Inst(id) | Val::Class(id) => (*id, *id, None),
            Val::Super(actual, class) => (*actual, *actual, Some(*class)),
            Val::Func(id, _) => {
                // Attributes hung on a function, as in `app.use = ...`.
                let found = self.g.members_named(*id, name);
                if found.is_empty() {
                    return vec![Target::External];
                }
                return found.into_iter().map(|d| Target::Def(d, None)).collect();
            }
            Val::Place(place) => return self.place_member(*place, name, 0),
            Val::Module(id) => return self.module_scope(*id, name, 0),
            Val::Unknown => return vec![Target::Unknown],
            _ => return vec![Target::External],
        };
        let found = self.member(class, name, after);
        if !found.defs.is_empty() {
            let defs = found.defs.into_iter();
            return defs.map(|d| Target::Def(d, Some(this))).collect();
        }
        if let (Val::Class(id), Lang::Python) = (value, self.g.file(class.file).lang) {
            let defs = self.metaclass_member(*id, name);
            if !defs.is_empty() {
                return defs;
            }
        }
        if found.unknown {
            vec![Target::Unknown]
        } else if found.external {
            vec![Target::External]
        } else {
            Vec::new()
        }
    }

    /// Attributes a class gets from the class that it is an instance of.
    fn metaclass_member(&mut self, class: DefId, name: &str) -> Vec<Target> {
        for class in self.mro(class).classes.iter() {
            let metaclass = self.eval(Expr {
                file: class.file,
                ty: self.g.def(*class).ty,
                this: None,
            });
            for value in metaclass.iter() {
                if let Val::Class(meta) = value {
                    let defs = self.member(*meta, name, None).defs.into_iter();
                    return defs.map(|d| Target::Def(d, Some(*class))).collect();
                }
            }
        }
        Vec::new()
    }

    /// Looks a member up through a class and its parents.
    fn member(&mut self, class: DefId, name: &str, after: Option<DefId>) -> Found {
        let mro = self.mro(class);
        let skip = match after {
            Some(class) => mro
                .classes
                .iter()
                .position(|c| *c == class)
                .map_or(1, |i| i + 1),
            None => 0,
        };
        for class in mro.classes.iter().skip(skip) {
            let defs = self.g.members_named(*class, name);
            if !defs.is_empty() {
                return Found {
                    defs,
                    external: false,
                    unknown: false,
                };
            }
        }
        Found {
            defs: Vec::new(),
            external: mro.external,
            unknown: mro.unknown,
        }
    }

    /// Members of classes below the receiver's class, for mixins that call
    /// what only their users define.
    fn below(&mut self, expr: Expr) -> Vec<DefId> {
        let g = self.g;
        let facts = g.file(expr.file);
        let Ty::Attr(object, name) = facts.ty(expr.ty) else {
            return Vec::new();
        };
        let name = facts.str(*name);
        if let Ty::Super(class) = facts.ty(*object) {
            let class = DefId {
                file: expr.file,
                def: *class,
            };
            return self.beside(class, name);
        }
        if !matches!(facts.ty(*object), Ty::SelfInst(_) | Ty::SelfClass(_)) {
            return Vec::new();
        }
        let classes: Vec<DefId> = self
            .eval(Expr {
                ty: *object,
                ..expr
            })
            .iter()
            .filter_map(|v| match v {
                Val::Inst(id) | Val::Generic(id, _) | Val::Class(id) => Some(*id),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        for def in g.defs_named(name, Some(facts.lang.family())) {
            let Some(parent) = g.def(def).parent else {
                continue;
            };
            let holder = DefId {
                file: def.file,
                def: parent,
            };
            if g.def(holder).kind.is_type()
                && self.mro(holder).classes.iter().any(|c| classes.contains(c))
            {
                out.push(def);
            }
        }
        out
    }

    /// What `super().name` in a mixin runs: the next class in line, for each
    /// class that the mixin is part of.
    fn beside(&mut self, mixin: DefId, name: &str) -> Vec<DefId> {
        let g = self.g;
        let mut out = Vec::new();
        for heir in g.heirs(mixin) {
            for def in self.member(*heir, name, Some(mixin)).defs {
                if !out.contains(&def) {
                    out.push(def);
                }
            }
        }
        out
    }

    fn mro(&mut self, class: DefId) -> Rc<Mro> {
        if let Some(known) = self.mros.get(&class) {
            return known.clone();
        }
        // Stands in while the parents are worked out, which ends cycles.
        let placeholder = Rc::new(Mro {
            cpp_bases: Vec::new(),
            classes: vec![class],
            external: false,
            unknown: false,
        });
        if self.recursion >= MAX_DEPTH || self.steps >= MAX_STEPS {
            return Rc::new(Mro {
                cpp_bases: Vec::new(),
                classes: vec![class],
                external: false,
                unknown: true,
            });
        }
        self.recursion += 1;
        self.steps += 1;
        self.mros.insert(class, placeholder);
        let g = self.g;
        let (mut external, mut unknown) = (false, false);
        let mut parents: Vec<DefId> = Vec::new();
        let written = g.def(class).bases.iter().map(|ty| (class.file, *ty));
        let elsewhere = g.extra_bases.get(&class).into_iter().flatten().copied();
        for (file, ty) in written.chain(elsewhere) {
            if parents.len() >= MAX_DEPTH || self.steps >= MAX_STEPS {
                unknown = true;
                break;
            }
            let values = self.eval(Expr {
                file,
                ty,
                this: None,
            });
            for value in values.iter() {
                let value = match value {
                    Val::Class(id) if g.def(*id).kind == Kind::Type => self.instance(value),
                    other => vec![other.clone()],
                };
                for value in value {
                    match value {
                        Val::Class(id) | Val::Inst(id) | Val::Generic(id, _) if id != class => {
                            if !parents.contains(&id) {
                                parents.push(id);
                            }
                        }
                        Val::External => external = true,
                        _ => unknown = true,
                    }
                }
            }
        }
        let mut lists: Vec<Vec<DefId>> = Vec::new();
        for parent in &parents {
            let mro = self.mro(*parent);
            external |= mro.external;
            unknown |= mro.unknown;
            lists.push(mro.classes.clone());
        }
        let cpp_bases = if g.file(class.file).lang == Lang::Cpp {
            parents.clone()
        } else {
            Vec::new()
        };
        lists.push(parents);
        let mut classes = vec![class];
        if lists.len() == 2 {
            classes.extend(
                lists[0]
                    .iter()
                    .copied()
                    .filter(|c| *c != class)
                    .take(MAX_DEPTH),
            );
            unknown |= lists[0].len() > MAX_DEPTH;
        } else {
            classes.extend(linearize(lists).into_iter().filter(|c| *c != class));
            unknown |= classes.len() > MAX_DEPTH;
        }
        self.recursion -= 1;
        let mro = Rc::new(Mro {
            cpp_bases,
            classes,
            external,
            unknown,
        });
        self.mros.insert(class, mro.clone());
        mro
    }

    /// Finds a plain name from the inside out.
    fn lookup(&mut self, file: u32, name: &str, encl: u32) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        if facts.lang == Lang::Rust
            && let Some(found) = self.rust_keyword(file, name, encl)
        {
            return found;
        }
        let mut scope = encl;
        while let Some(index) = scope.checked_sub(1) {
            let id = DefId { file, def: index };
            let def = g.def(id);
            if def.kind == Kind::Module {
                let mut found = self.file_scope(file, scope, name, Some((file, scope)), 0);
                if facts.lang == Lang::Cpp {
                    // All visible declarations contribute to a namespace overload set.
                    let mut path = vec![g.name(id)];
                    let mut outer = def.parent;
                    while let Some(p) = outer {
                        path.push(facts.def_name(p));
                        outer = facts.defs[p as usize].parent;
                    }
                    let mut scopes: Vec<_> = self.includes(file).iter().map(|f| (*f, 0)).collect();
                    for part in path.into_iter().rev() {
                        scopes = scopes
                            .into_iter()
                            .flat_map(|(f, encl)| g.named_in(f, encl, part))
                            .filter(|d| g.def(*d).kind == Kind::Module)
                            .map(|d| (d.file, d.def + 1))
                            .take(256)
                            .collect();
                    }
                    for (f, encl) in scopes {
                        if (f, encl) != (file, scope) {
                            found.extend(self.file_scope(f, encl, name, None, 0));
                        }
                    }
                }
                if !found.is_empty() {
                    return found;
                }
                if facts.lang == Lang::Rust {
                    return self.beyond(file, name);
                }
            } else if let Some(owner) = def.owner {
                // A C++ member written outside of its class.
                for class in self.targets(Expr {
                    file,
                    ty: owner,
                    this: None,
                }) {
                    let Target::Def(class, _) = class else {
                        continue;
                    };
                    let found = self.member(class, name, None);
                    if !found.defs.is_empty() {
                        let defs = found.defs.into_iter();
                        return defs.map(|d| Target::Def(d, Some(class))).collect();
                    }
                }
            } else if matches!(facts.lang, Lang::Java | Lang::Cpp) {
                if g.name(id) == name {
                    return vec![Target::Def(id, None)];
                }
                let found = self.member(id, name, None);
                if !found.defs.is_empty() {
                    let defs = found.defs.into_iter();
                    return defs.map(|d| Target::Def(d, Some(id))).collect();
                }
            }
            scope = def.parent.map_or(0, |p| p + 1);
        }
        let found = self.file_scope(file, 0, name, Some((file, 0)), 0);
        if !found.is_empty() {
            // A namespace reopened here also includes its blocks in headers.
            if facts.lang == Lang::Cpp
                && found
                    .iter()
                    .all(|t| matches!(t, Target::Def(d, _) if g.def(*d).kind == Kind::Module))
            {
                let mut spaces = found;
                for header in self.includes(file).iter().copied().filter(|f| *f != file) {
                    spaces.extend(
                        g.named_in(header, 0, name)
                            .filter(|d| g.def(*d).kind == Kind::Module)
                            .map(|d| Target::Def(d, None)),
                    );
                }
                return spaces;
            }
            return found;
        }
        self.beyond(file, name)
    }

    /// Names that are visible without being declared or imported.
    fn beyond(&mut self, file: u32, name: &str) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        match facts.lang {
            Lang::Go | Lang::Java => {
                let Some(package) = g.package_of(file) else {
                    return vec![Target::External];
                };
                let found = if facts.lang == Lang::Go && facts.path.ends_with("_test.go") {
                    g.packages[package as usize]
                        .iter()
                        .flat_map(|f| g.named_in(*f, 0, name))
                        .map(|d| Target::Def(d, None))
                        .collect()
                } else {
                    self.place_member(Place::Package(package), name, 0)
                };
                if found.is_empty() {
                    vec![Target::External]
                } else {
                    found
                }
            }
            Lang::C | Lang::Cpp => self.linked(file, name),
            Lang::Rust => {
                if let Some(root) = g.sibling_crate(file, name) {
                    return vec![Target::Place(Place::File(root))];
                }
                // Macros are visible across a crate without being imported.
                let named = g.defs_named(name, Some(Lang::Rust)).into_iter();
                let mut macros = named.filter(|d| g.def(*d).kind == Kind::Macro);
                match (macros.next(), macros.next()) {
                    (Some(only), None) => vec![Target::Def(only, None)],
                    (Some(_), Some(_)) => vec![Target::Unknown],
                    _ => vec![Target::External],
                }
            }
            _ => vec![Target::External],
        }
    }

    fn rust_keyword(&mut self, file: u32, name: &str, encl: u32) -> Option<Vec<Target>> {
        let g = self.g;
        let module = |encl: u32| match encl.checked_sub(1) {
            Some(def) => Target::Def(DefId { file, def }, None),
            None => Target::Place(Place::File(file)),
        };
        match name {
            "crate" => Some(vec![Target::Place(Place::File(g.crate_root(file)))]),
            "self" => Some(vec![module(encl)]),
            "super" => Some(match encl.checked_sub(1) {
                Some(def) => {
                    let parent = g.def(DefId { file, def }).parent;
                    vec![module(parent.map_or(0, |p| p + 1))]
                }
                None => match g.rust_parent(file) {
                    Some(parent) => vec![Target::Place(Place::File(parent))],
                    None => Vec::new(),
                },
            }),
            _ => None,
        }
    }

    /// C and C++ names from included headers.
    fn linked(&mut self, file: u32, name: &str) -> Vec<Target> {
        let g = self.g;
        let files = self.includes(file);
        let mut defs = Vec::new();
        for at in files.iter() {
            defs.extend(g.named_in(*at, 0, name).map(|d| Target::Def(d, None)));
        }
        if !defs.is_empty() {
            return defs;
        }
        // Used without a visible declaration, which C allows for functions.
        let mut anywhere = g.defs_named(name, Some(Lang::C)).into_iter();
        let possible = anywhere.any(|d| {
            let def = g.def(d);
            def.parent.is_none() && def.owner.is_none() && !def.has(flag::PRIVATE)
        });
        vec![if possible {
            Target::Unknown
        } else {
            Target::External
        }]
    }

    /// A file and everything it includes, directly or not.
    fn includes(&mut self, file: u32) -> Rc<[u32]> {
        if let Some(known) = self.included.get(&file) {
            return known.clone();
        }
        let g = self.g;
        let mut seen = FxHashSet::from_iter([file]);
        let mut files = vec![file];
        let mut next = 0;
        while let Some(&at) = files.get(next) {
            next += 1;
            for i in 0..g.file(at).imports.len() as u32 {
                for place in g.places(at, i) {
                    if let Place::File(target) = place
                        && seen.insert(*target)
                    {
                        files.push(*target);
                    }
                }
            }
        }
        let files: Rc<[u32]> = files.into();
        self.included.insert(file, files.clone());
        files
    }

    /// Types named by a dotted Java name, such as `com.example.Outer.Inner`.
    fn java_type(&mut self, name: &str) -> Vec<Target> {
        let g = self.g;
        for (dot, _) in name.rmatch_indices('.') {
            let Some(package) = g.package_at(Lang::Java, &name[..dot]) else {
                continue;
            };
            let mut parts = name[dot + 1..].split('.');
            let first = parts.next().unwrap_or("");
            let mut found = self.place_member(Place::Package(package), first, 0);
            for part in parts {
                let outer = found;
                found = Vec::new();
                for target in outer {
                    if let Target::Def(id, _) = target {
                        let inner = self.member(id, part, None).defs.into_iter();
                        found.extend(inner.map(|d| Target::Def(d, Some(id))));
                    }
                }
            }
            return found;
        }
        Vec::new()
    }

    /// Names inside an inline module or namespace.
    fn rust_scope(&self, id: DefId) -> (u32, u32) {
        self.module_file(id)
            .map_or((id.file, id.def + 1), |f| (f, 0))
    }

    fn module_scope(&mut self, id: DefId, name: &str, depth: u8) -> Vec<Target> {
        if let Some(file) = self.module_file(id) {
            return self.file_scope(file, 0, name, None, depth);
        }
        self.file_scope(id.file, id.def + 1, name, None, depth)
    }

    /// Names declared or imported at the top of a file or inline module.
    /// The origin distinguishes private, crate-visible and public Rust imports.
    fn file_scope(
        &mut self,
        file: u32,
        encl: u32,
        name: &str,
        origin: Option<(u32, u32)>,
        depth: u8,
    ) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        let mut out: Vec<Target> = g
            .named_in(file, encl, name)
            .map(|d| Target::Def(d, None))
            .collect();
        if depth > 12 {
            return out;
        }
        let visible = |import: &Import| {
            if import.local {
                return false;
            }
            let Some((from, scope)) = origin else {
                return import.reexport;
            };
            if facts.lang != Lang::Rust {
                return import.binds;
            }
            import.reexport
                || g.rust_descendant((from, scope), (file, encl))
                || (facts.str(import.module) == "pub(crate)"
                    && g.crate_root(from) == g.crate_root(file))
        };
        if let Some(sym) = facts.strings.find(name) {
            for (i, import) in facts.imports.iter().enumerate() {
                if self.steps >= MAX_STEPS {
                    return vec![Target::Unknown];
                }
                self.steps += 1;
                let alias = if facts.lang == Lang::Go && facts.str(import.alias).is_empty() {
                    g.places(file, i as u32).iter().any(|p| {
                        let Place::Package(id) = p else { return false };
                        g.packages[*id as usize]
                            .first()
                            .is_some_and(|f| g.file(*f).package == name)
                    })
                } else {
                    import.alias == sym
                };
                let applies =
                    alias && import.encl == encl && visible(import) && !import.what.is_star();
                if applies {
                    let targets = self.import_targets(file, i as u32, depth + 1);
                    if targets.is_empty() {
                        // Imported from a file that does not seem to have it.
                        out.push(Target::Unknown);
                    }
                    out.extend(targets);
                }
            }
        }
        if out.is_empty() {
            // The last star import to provide a name is the one that counts.
            for (i, import) in facts.imports.iter().enumerate().rev() {
                if self.steps >= MAX_STEPS {
                    return vec![Target::Unknown];
                }
                self.steps += 1;
                if import.what.is_star() && import.encl == encl && visible(import) {
                    let found = self.star(file, i as u32, name, depth + 1);
                    if facts.lang == Lang::Cpp {
                        out.extend(found);
                    } else if !found.is_empty() {
                        return found;
                    }
                }
            }
        }
        out
    }

    /// Looks for `name` behind `from x import *` or `use x::*`.
    fn star(&mut self, file: u32, index: u32, name: &str, depth: u8) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        let import = &facts.imports[index as usize];
        let places: Vec<Target> = match import.what {
            What::Glob(ty) => {
                let expr = Expr {
                    file,
                    ty,
                    this: None,
                };
                if self.stack.contains(&expr)
                    || self.stack.len() >= MAX_DEPTH
                    || self.steps >= MAX_STEPS
                {
                    return Vec::new();
                }
                self.steps += 1;
                self.stack.push(expr);
                let targets = self.targets(expr);
                self.stack.pop();
                targets
            }
            _ => {
                let places = g.places(file, index).iter();
                let mut found: Vec<Target> = places.map(|p| Target::Place(*p)).collect();
                if found.is_empty() && facts.lang == Lang::Java {
                    // `import static a.b.C.*`
                    found = self.java_type(facts.str(import.module));
                }
                found
            }
        };
        let mut out = Vec::new();
        for place in places {
            out.extend(match place {
                // Submodules are not brought in by a star.
                Target::Place(Place::File(file)) if facts.lang == Lang::Python => {
                    let source = g.file(file);
                    let listed = |name| source.exports.iter().any(|e| source.str(e.0) == name);
                    let open = source.exports.is_empty() || listed("*");
                    let public = listed(name) || (open && !name.starts_with('_'));
                    match public {
                        true => self.file_scope(file, 0, name, None, depth),
                        false => Vec::new(),
                    }
                }
                Target::Place(Place::File(f)) if facts.lang == Lang::Rust => {
                    self.file_scope(f, 0, name, Some((file, import.encl)), depth)
                }
                Target::Def(id, _)
                    if facts.lang == Lang::Rust && g.def(id).kind == Kind::Module =>
                {
                    let (f, e) = self.rust_scope(id);
                    self.file_scope(f, e, name, Some((file, import.encl)), depth)
                }
                Target::Place(place) => self.place_member(place, name, depth),
                // `use Enum::*`
                Target::Def(id, _) if g.def(id).kind != Kind::Module => g
                    .members_named(id, name)
                    .into_iter()
                    .map(|d| Target::Def(d, Some(id)))
                    .collect(),
                Target::Def(id, _) => self.module_scope(id, name, depth),
                _ => Vec::new(),
            });
        }
        out
    }

    /// Names that a file, directory or package offers to the outside.
    fn place_member(&mut self, place: Place, name: &str, depth: u8) -> Vec<Target> {
        let g = self.g;
        match place {
            Place::File(file) => {
                let facts = g.file(file);
                if facts.skipped.is_some() {
                    return vec![Target::External];
                }
                match facts.lang.family() {
                    Lang::JavaScript => return self.exported(file, name, depth),
                    Lang::Python => {}
                    _ => return self.file_scope(file, 0, name, None, depth),
                }
                let found = self.file_scope(file, 0, name, None, depth);
                if !found.is_empty() {
                    return found;
                }
                if let Some(dir) = facts
                    .path
                    .strip_suffix("/__init__.py")
                    .or(facts.path.strip_suffix("/__init__.pyi"))
                    && let Some(place) = g.python_at(&format!("{dir}/{name}"))
                {
                    return vec![Target::Place(place)];
                }
                Vec::new()
            }
            Place::Dir(dir) => {
                let dir = &g.dirs[dir as usize];
                let path = if dir.is_empty() {
                    name.to_string()
                } else {
                    format!("{dir}/{name}")
                };
                let found = g.python_at(&path).map(Target::Place);
                found.into_iter().collect()
            }
            Place::Package(package) => {
                let files = g.packages[package as usize].iter().filter(|f| {
                    g.file(**f).lang != Lang::Go || !g.file(**f).path.ends_with("_test.go")
                });
                files
                    .flat_map(|f| g.named_in(*f, 0, name))
                    .map(|d| Target::Def(d, None))
                    .collect()
            }
        }
    }

    /// What a JavaScript module exports under a name.
    fn exported(&mut self, file: u32, name: &str, depth: u8) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        if depth > 12 {
            return Vec::new();
        }
        let mut out: Vec<Target> = Vec::new();
        if name == "default" {
            for (i, def) in facts.defs.iter().enumerate() {
                if def.has(flag::DEFAULT) {
                    let def = i as u32;
                    out.push(Target::Def(DefId { file, def }, None));
                }
            }
        } else {
            let named = g.named_in(file, 0, name);
            let exported = named.filter(|d| g.def(*d).has(flag::EXPORTED));
            out.extend(exported.map(|d| Target::Def(d, None)));
        }
        let mut whole = None;
        for (key, ty) in &facts.exports {
            let key = facts.str(*key);
            let expr = Expr {
                file,
                ty: *ty,
                this: None,
            };
            if key == name {
                out.extend(self.targets(expr));
            } else if key == "export=" {
                whole = Some(expr);
            }
        }
        if let (true, Some(whole)) = (out.is_empty(), whole) {
            if name == "default" || name == "export=" {
                return self.targets(whole);
            }
            let values = self.eval(whole);
            for value in values.iter() {
                out.extend(self.member_targets(value, name));
            }
        }
        if out.is_empty()
            && let Some(sym) = facts.strings.find(name)
        {
            for (i, import) in facts.imports.iter().enumerate() {
                if self.steps >= MAX_STEPS {
                    return vec![Target::Unknown];
                }
                self.steps += 1;
                if import.reexport && import.alias == sym && !import.what.is_star() {
                    out.extend(self.import_targets(file, i as u32, depth + 1));
                }
            }
        }
        if out.is_empty() && name != "default" {
            for (i, import) in facts.imports.iter().enumerate() {
                if self.steps >= MAX_STEPS {
                    return vec![Target::Unknown];
                }
                self.steps += 1;
                if import.reexport && import.what.is_star() {
                    for place in g.places(file, i as u32) {
                        out.extend(self.place_member(*place, name, depth + 1));
                    }
                }
            }
        }
        // `import x from "./commonjs"` gives the module itself.
        if out.is_empty()
            && name == "default"
            && facts.exports.iter().all(|e| facts.str(e.0) != "default")
        {
            let has_modules = facts.imports.iter().any(|i| i.reexport);
            if !has_modules && facts.defs.iter().any(|d| d.has(flag::EXPORTED)) {
                return vec![Target::Place(Place::File(file))];
            }
        }
        out
    }

    fn import_targets(&mut self, file: u32, index: u32, depth: u8) -> Vec<Target> {
        let g = self.g;
        let facts = g.file(file);
        let Some(import) = facts.imports.get(index as usize) else {
            return Vec::new();
        };
        if let What::Path(ty) = import.what {
            // A path may start with a name this very `use` binds.
            let expr = Expr {
                file,
                ty,
                this: None,
            };
            if self.stack.contains(&expr) || self.stack.len() >= MAX_DEPTH {
                return vec![Target::External];
            }
            self.stack.push(expr);
            let targets = self.targets(expr);
            self.stack.pop();
            return targets;
        }
        let places = g.places(file, index);
        if places.is_empty() && facts.lang == Lang::Java {
            let name = format!("{}.{}", facts.str(import.module), facts.str(import.alias));
            let found = self.java_type(&name);
            return match found.is_empty() {
                true => vec![Target::External],
                false => found,
            };
        }
        if places.is_empty() {
            // A relative import that leads nowhere is broken, not external.
            let relative = import.level > 0 || facts.str(import.module).starts_with('.');
            return vec![if relative {
                Target::Unknown
            } else {
                Target::External
            }];
        }
        let mut out = Vec::new();
        for place in places {
            // `from . import x` inside `__init__.py` means the submodule.
            if let (What::Item(name), Place::File(target)) = (import.what, place)
                && *target == file
                && facts.lang == Lang::Python
            {
                let dir = parent_dir(&facts.path);
                let path = format!("{dir}/{}", facts.str(name));
                let found = g.python_at(path.trim_start_matches('/'));
                out.extend(found.map(Target::Place));
                continue;
            }
            match import.what {
                What::Module | What::All => {
                    // `require` gives whatever the file assigned to exports.
                    if let Place::File(target) = place
                        && g.file(*target).lang.family() == Lang::JavaScript
                    {
                        let target = g.file(*target);
                        if target.exports.iter().any(|e| target.str(e.0) == "export=") {
                            out.extend(self.place_member(*place, "export=", depth));
                        }
                    }
                    out.push(Target::Place(*place));
                }
                What::Item(name) => {
                    out.extend(self.place_member(*place, facts.str(name), depth));
                }
                What::Path(_) | What::Glob(_) => {}
            }
        }
        if out.is_empty() {
            out.push(Target::Unknown);
        }
        out
    }

    /// Keeps the overloads that accept this many arguments, and tells a Java
    /// field from a method of the same name.
    fn pick_overload(&mut self, defs: &mut Vec<DefId>, r: &Ref, file: u32) {
        let g = self.g;
        if !matches!(g.file(defs[0].file).lang, Lang::Java | Lang::Cpp) {
            return;
        }
        let args = match g.file(file).ty(r.target) {
            Ty::Call(_, args) => args
                .iter()
                .map(|ty| Expr {
                    file,
                    ty: *ty,
                    this: None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        self.select_arguments(defs, r.args, &args);
    }

    fn select_arguments(&mut self, defs: &mut Vec<DefId>, count: u8, args: &[Expr]) {
        let fits = |id: &DefId| {
            let def = self.g.def(*id);
            if count == NO_ARGS {
                return !def.kind.is_callable();
            }
            if !def.kind.is_callable() {
                return def.kind.is_type();
            }
            def.min_args <= count && (count as usize <= def.params.len() || def.has(flag::VARIADIC))
        };
        if defs.iter().any(fits) {
            defs.retain(fits);
        }
        if defs.len() > 1 && !args.is_empty() {
            let matches: Vec<_> = defs
                .iter()
                .copied()
                .filter(|d| self.matches_arguments(*d, args))
                .collect();
            if !matches.is_empty() {
                *defs = matches;
            }
        }
    }
}

/// Methods that Rust types get from the standard traits without writing them.
fn derived(value: &Val, object: Expr, name: &str) -> Option<Val> {
    match (value, name) {
        // Calling a class gives an instance of it.
        (Val::Class(_), "default" | "from" | "try_from" | "from_str" | "from_iter") => {
            Some(value.clone())
        }
        (
            Val::Inst(_),
            "clone" | "as_ref" | "as_mut" | "borrow" | "borrow_mut" | "to_owned" | "by_ref"
            | "deref" | "deref_mut" | "get_mut" | "get_ref" | "project" | "min" | "max",
        ) => Some(Val::Gives(object)),
        _ => None,
    }
}

struct Found {
    defs: Vec<DefId>,
    external: bool,
    unknown: bool,
}

/// Python's method resolution order: every class before its parents, parents in
/// the order they are listed. Inconsistent hierarchies fall back to listing
/// order.
fn linearize(mut lists: Vec<Vec<DefId>>) -> Vec<DefId> {
    let mut out: Vec<DefId> = Vec::new();
    while out.len() < MAX_DEPTH {
        lists.retain(|l| !l.is_empty());
        let Some(first) = lists.first() else {
            return out;
        };
        let next = lists
            .iter()
            .map(|l| l[0])
            .find(|c| !lists.iter().any(|l| l[1..].contains(c)))
            .unwrap_or(first[0]);
        if !out.contains(&next) {
            out.push(next);
        }
        for list in &mut lists {
            list.retain(|c| *c != next);
        }
    }
    out
}
