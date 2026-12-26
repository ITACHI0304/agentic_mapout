//! Decides whether a value is certain to have nothing to do with a symbol.
//!
//! That a value could not be followed proves nothing: `queue.get()` or a
//! variable of type `any` may well give an instance of the class in question.
//! So everything counts as possible unless its type speaks against it.

use crate::eval::{Eval, Resolution};
use crate::facts::*;
use crate::graph::{DefId, Graph};

/// How far a value is followed through names and calls.
const MAX_DEPTH: u8 = 12;

/// Builtin functions of Python whose result is a builtin type.
const PLAIN: &[&str] = &[
    "bool",
    "bytearray",
    "bytes",
    "float",
    "format",
    "hash",
    "id",
    "int",
    "len",
    "open",
    "ord",
    "range",
    "repr",
    "round",
    "str",
];
/// Types whose methods only give builtin types.
const TEXT: &[&str] = &[
    "str",
    "bytes",
    "bytearray",
    "int",
    "float",
    "bool",
    "String",
];
/// Types that say nothing about the class of a value.
const OPEN: &[&str] = &["Any", "Object", "Protocol", "Self", "any", "object", "type"];

pub struct Proof<'g> {
    g: &'g Graph,
    eval: Eval<'g>,
    /// Classes from outside may be parents of the symbol's class.
    has_outer_parent: bool,
    is_member: bool,
    /// Any type may have the member, through `impl<T> Trait for T`.
    is_anywhere: bool,
}

impl<'g> Proof<'g> {
    pub fn new(g: &'g Graph, symbol: DefId) -> Self {
        let holder = g.holder(symbol);
        let mut proof = Proof {
            g,
            eval: Eval::new(g),
            has_outer_parent: false,
            is_member: g.is_member(symbol),
            is_anywhere: g.file(symbol.file).lang == Lang::Rust
                && holder.is_some_and(|h| g.def(h).kind == Kind::Trait),
        };
        proof.has_outer_parent = holder.is_some_and(|class| {
            let mut classes = proof.eval.ancestors(class);
            classes.push(class);
            // Another parent of a class below may stand for it as well.
            classes.extend(g.heirs(class));
            classes.into_iter().any(|c| proof.extends_outer(c))
        });
        proof
    }

    fn extends_outer(&mut self, class: DefId) -> bool {
        let g = self.g;
        let facts = g.file(class.file);
        g.def(class).bases.iter().any(|base| {
            let is_open = match facts.ty(*base) {
                Ty::Name(name, _) | Ty::Attr(_, name) => OPEN.contains(&facts.str(*name)),
                _ => false,
            };
            !is_open && self.leads_to(class.file, *base).is_empty()
        })
    }

    pub fn resolve(&mut self, file: u32, r: &Ref) -> Resolution {
        self.eval.resolve(file, r)
    }

    pub fn imported(&mut self, file: u32, index: u32) -> Vec<DefId> {
        self.eval.imported(file, index)
    }

    /// Definitions that an expression names.
    pub fn leads_to(&mut self, file: u32, ty: TyId) -> Vec<DefId> {
        let r = Ref {
            name: 0,
            target: ty,
            kind: RefKind::Value,
            line: 0,
            from: None,
            args: NO_ARGS,
        };
        match self.eval.resolve(file, &r) {
            Resolution::Defs(defs) => defs,
            _ => Vec::new(),
        }
    }

    /// Whether `object.name` cannot mean the symbol, given that nothing was
    /// found for it.
    pub fn is_unrelated(&mut self, file: u32, object: TyId) -> bool {
        match self.is_member {
            true => !self.is_anywhere && self.excludes(file, object, 0),
            // Macros can hide from the parser that a function is in a class.
            false if self.g.file(file).lang == Lang::Cpp => false,
            // Only modules hold anything else.
            false => !self.is_loaded(file, object),
        }
    }

    /// Whether a value may be a module that is loaded at run time.
    fn is_loaded(&mut self, mut file: u32, mut ty: TyId) -> bool {
        let g = self.g;
        for _ in 0..MAX_DEPTH {
            let facts = g.file(file);
            let name = match facts.ty(ty) {
                Ty::Call(callee, _) => match facts.ty(*callee) {
                    Ty::Name(name, _) | Ty::Attr(_, name) => facts.str(*name),
                    Ty::Import(i) => facts
                        .imports
                        .get(*i as usize)
                        .map_or("", |i| facts.str(i.alias)),
                    _ => return false,
                },
                Ty::Unwrap(inner) => {
                    ty = *inner;
                    continue;
                }
                Ty::Name(..) => match self.leads_to(file, ty).as_slice() {
                    [only] if g.def(*only).kind.is_value() => {
                        (file, ty) = (only.file, g.def(*only).ty);
                        continue;
                    }
                    _ => return false,
                },
                _ => return false,
            };
            return ["import", "require", "reload"]
                .iter()
                .any(|w| name.contains(w));
        }
        true
    }

    /// Whether some possible value of `object` is not known, although others
    /// have led to a definition.
    pub fn is_mixed(&mut self, file: u32, object: TyId) -> bool {
        let g = self.g;
        let (mut file, mut ty) = (file, object);
        for _ in 0..MAX_DEPTH {
            match g.file(file).ty(ty) {
                Ty::Union(parts) => {
                    let mut parts = parts.iter();
                    return self.is_member
                        && !parts.all(|part| self.is_empty_or_excluded(file, *part, 0));
                }
                Ty::Name(..) => match self.leads_to(file, ty).as_slice() {
                    [only] if g.def(*only).kind.is_value() => {
                        (file, ty) = (only.file, g.def(*only).ty);
                    }
                    _ => return false,
                },
                _ => return false,
            }
        }
        false
    }

    /// Whether a value is certain not to be an instance of the symbol's class.
    /// Classes of this project are, as their members would have been found.
    fn excludes(&mut self, file: u32, ty: TyId, depth: u8) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        let depth = depth + 1;
        let facts = self.g.file(file);
        match facts.ty(ty) {
            // In TypeScript this is `any` too, in C++ all of `std`.
            Ty::External => facts.lang == Lang::Python,
            Ty::Builtin(name) => !OPEN.contains(&facts.str(*name)),
            Ty::SelfInst(_) | Ty::SelfClass(_) | Ty::Super(_) | Ty::Fn(..) | Ty::ModulePath(_) => {
                true
            }
            Ty::Def(def) => self.excludes_def(DefId { file, def: *def }, depth),
            Ty::Import(index) => self.excludes_import(file, *index, ty, depth),
            Ty::Name(..) | Ty::Attr(..) | Ty::Scoped(..) => {
                let defs = self.leads_to(file, ty);
                if let (Ty::Name(name, _), true) = (facts.ty(ty), defs.is_empty()) {
                    let imports = facts.imports.iter().zip(0..);
                    let mut named = imports.filter(|(i, _)| i.alias == *name).peekable();
                    return named.peek().is_some()
                        && named.all(|(_, i)| self.excludes_import(file, i, ty, depth));
                }
                !defs.is_empty() && defs.into_iter().all(|d| self.excludes_def(d, depth))
            }
            Ty::Inst(class) => self.excludes_type(file, *class, depth),
            Ty::Call(callee, _) => self.excludes_result(file, *callee, depth),
            Ty::Seq(inner) => self.is_empty_or_excluded(file, *inner, depth),
            Ty::Map(key, value) => {
                self.is_empty_or_excluded(file, *key, depth)
                    && self.is_empty_or_excluded(file, *value, depth)
            }
            Ty::Tuple(parts) => {
                let mut parts = parts.iter();
                parts.all(|t| self.is_empty_or_excluded(file, *t, depth))
            }
            Ty::Union(parts) => {
                let is_nothing = |t: &TyId| matches!(facts.ty(*t), Ty::Nothing);
                !parts.iter().all(is_nothing)
                    && parts
                        .iter()
                        .all(|t| self.is_empty_or_excluded(file, *t, depth))
            }
            // What comes out of something is known if its whole content is.
            Ty::Elem(inner) | Ty::Index(inner) | Ty::Nth(inner, _) | Ty::Unwrap(inner) => {
                self.has_known_content(file, *inner, depth)
            }
            _ => false,
        }
    }

    /// `None` in an optional and the content of `[]` say nothing against it.
    fn is_empty_or_excluded(&mut self, file: u32, ty: TyId, depth: u8) -> bool {
        matches!(self.g.file(file).ty(ty), Ty::Nothing) || self.excludes(file, ty, depth)
    }

    fn has_known_content(&mut self, file: u32, ty: TyId, depth: u8) -> bool {
        match self.g.file(file).ty(ty) {
            Ty::Seq(inner) => self.excludes(file, *inner, depth),
            Ty::Map(key, value) => {
                self.excludes(file, *key, depth) && self.excludes(file, *value, depth)
            }
            Ty::Tuple(parts) => {
                !parts.is_empty() && parts.iter().all(|t| self.excludes(file, *t, depth))
            }
            _ => self.is_text(file, ty),
        }
    }

    fn excludes_def(&mut self, id: DefId, depth: u8) -> bool {
        let def = self.g.def(id);
        // Read like a field, a property gives what its function returns.
        if def.kind.is_value() || def.has(flag::PROPERTY) {
            return self.excludes(id.file, def.ty, depth);
        }
        def.kind != Kind::Type && self.is_plain(id)
    }

    /// Whether a class only has the members that are written down.
    fn is_plain(&mut self, id: DefId) -> bool {
        // The last ones stand for another object, in Rust and C++.
        let dynamic = ["__getattr__", "__getattribute__", "deref", "operator->"];
        !self.g.def(id).kind.is_type() || !dynamic.iter().any(|m| self.eval.has_member(id, m))
    }

    fn excludes_import(&mut self, file: u32, index: u32, ty: TyId, depth: u8) -> bool {
        let defs = self.leads_to(file, ty);
        if !defs.is_empty() {
            return defs.into_iter().all(|d| self.excludes_def(d, depth));
        }
        let facts = self.g.file(file);
        match facts.imports.get(index as usize).map(|i| i.what) {
            Some(What::Module) => true,
            // By its capital a class. Anything else is a value, and it may hand
            // out what this project has put in.
            Some(What::Item(name)) => {
                facts.str(name).starts_with(char::is_uppercase)
                    && self.excludes_type(file, ty, depth)
            }
            _ => false,
        }
    }

    /// Whether an instance of the type that an expression names is excluded.
    fn excludes_type(&mut self, file: u32, ty: TyId, depth: u8) -> bool {
        let facts = self.g.file(file);
        let defs = self.leads_to(file, ty);
        if !defs.is_empty() {
            return defs.into_iter().all(|d| match self.g.def(d).kind {
                Kind::Type => self.excludes(d.file, self.g.def(d).ty, depth),
                kind => kind.is_type() && self.is_plain(d),
            });
        }
        // In these a type from outside may be an interface that the class
        // satisfies without naming it.
        let is_structural = matches!(
            facts.lang,
            Lang::Go | Lang::Rust | Lang::JavaScript | Lang::TypeScript | Lang::Tsx
        );
        let name = match facts.ty(ty) {
            Ty::Name(name, _) | Ty::Attr(_, name) => facts.str(*name),
            Ty::Import(index) => match facts.imports.get(*index as usize).map(|i| i.what) {
                Some(What::Item(name)) => facts.str(name),
                _ => return false,
            },
            Ty::SelfClass(_) => return true,
            Ty::Builtin(name) => return !OPEN.contains(&facts.str(*name)),
            _ => return false,
        };
        let is_open = OPEN.contains(&name) || name.starts_with("Supports");
        let is_param = name.chars().count() == 1;
        !is_structural && !self.has_outer_parent && !is_open && !is_param
    }

    fn excludes_result(&mut self, file: u32, callee: TyId, depth: u8) -> bool {
        let g = self.g;
        let defs = self.leads_to(file, callee);
        if !defs.is_empty() {
            return defs.into_iter().all(|d| {
                let def = g.def(d);
                let is_plain = matches!(g.file(d.file).ty(def.decorated), Ty::Unknown);
                match def.kind {
                    kind if kind.is_callable() => is_plain && self.excludes(d.file, def.ty, depth),
                    kind => kind.is_type() && kind != Kind::Type && self.is_plain(d),
                }
            });
        }
        let facts = g.file(file);
        match facts.ty(callee) {
            Ty::Name(name, _) => facts.lang == Lang::Python && PLAIN.contains(&facts.str(*name)),
            Ty::Attr(object, _) => self.is_text(file, *object),
            _ => false,
        }
    }

    /// Whether a value is a string or number, whose methods only give more of
    /// those.
    fn is_text(&mut self, file: u32, ty: TyId) -> bool {
        let facts = self.g.file(file);
        match facts.ty(ty) {
            Ty::External => facts.lang == Lang::Python,
            Ty::Builtin(name) => TEXT.contains(&facts.str(*name)),
            Ty::Inst(class) => {
                matches!(facts.ty(*class), Ty::Name(name, _) if TEXT.contains(&facts.str(*name)))
                    && self.leads_to(file, *class).is_empty()
            }
            Ty::Call(callee, _) => match facts.ty(*callee) {
                Ty::Attr(object, _) => self.is_text(file, *object),
                _ => false,
            },
            _ => false,
        }
    }
}
