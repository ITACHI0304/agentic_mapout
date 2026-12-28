//! What is known about one file on its own, before files are linked together.
//!
//! Expressions that matter for resolution are kept as small symbolic values
//! ([`Ty`]), so a receiver's type can be worked out later across files without
//! parsing again.

use serde::{Deserialize, Serialize};

/// Index into [`FileFacts::strings`].
pub type Sym = u32;
/// Index into [`FileFacts::tys`].
pub type TyId = u32;

pub const UNKNOWN: TyId = 0;
pub const NOTHING: TyId = 1;
pub const EXTERNAL: TyId = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
    Java,
    C,
    Cpp,
    /// Project configuration that affects import resolution.
    Config,
}

impl Lang {
    /// Languages whose files can refer to each other's symbols.
    pub fn family(self) -> Lang {
        match self {
            Lang::TypeScript | Lang::Tsx => Lang::JavaScript,
            Lang::Cpp => Lang::C,
            other => other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    Function,
    Method,
    Class,
    Struct,
    Interface,
    Trait,
    Enum,
    Member,
    Type,
    Const,
    Var,
    Field,
    Module,
    Macro,
    /// A test that has a title instead of a name, as in `it("works", ...)`.
    Test,
}

impl Kind {
    pub fn is_type(self) -> bool {
        use Kind::*;
        matches!(self, Class | Struct | Interface | Trait | Enum | Type)
    }
    pub fn is_callable(self) -> bool {
        matches!(self, Kind::Function | Kind::Method | Kind::Macro)
    }
    pub fn is_value(self) -> bool {
        matches!(self, Kind::Const | Kind::Var | Kind::Field | Kind::Member)
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Function => "function",
            Kind::Method => "method",
            Kind::Class => "class",
            Kind::Struct => "struct",
            Kind::Interface => "interface",
            Kind::Trait => "trait",
            Kind::Enum => "enum",
            Kind::Member => "enum member",
            Kind::Type => "type",
            Kind::Const => "const",
            Kind::Var => "variable",
            Kind::Field => "field",
            Kind::Module => "module",
            Kind::Macro => "macro",
            Kind::Test => "test",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RefKind {
    Call,
    Inherit,
    Import,
    Type,
    Value,
}

impl RefKind {
    pub fn label(self) -> &'static str {
        match self {
            RefKind::Call => "call",
            RefKind::Inherit => "inherit",
            RefKind::Import => "import",
            RefKind::Type => "type",
            RefKind::Value => "value",
        }
    }
}

/// A symbolic value. Children always have a smaller index than their parent.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ty {
    /// Could be anything, including something defined in this repo.
    Unknown,
    /// Carries no information, like `None` or a missing annotation.
    Nothing,
    /// A literal or builtin: known not to be defined in this repo.
    External,
    /// A name looked up outwards from definition `encl - 1` (0: the file).
    Name(Sym, u32),
    Attr(TyId, Sym),
    /// A field of the struct or enum variant that a path names.
    Part(TyId, Sym),
    /// What calling the value with these arguments returns. Arguments are only
    /// kept up to the last informative one unless arity affects overloads.
    Call(
        TyId,
        #[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>,
    ),
    /// A generic with its type arguments written out, as in `f<Foo>`.
    Applied(
        TyId,
        #[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>,
    ),
    /// A type parameter, with what its constraint says.
    Param(Sym, TyId),
    /// What a call returns when it is handed a function: a container of what
    /// that function returns if the callee is a container's method.
    Mapped(TyId, TyId),
    /// An instance of the type that this expression names.
    Inst(TyId),
    /// An instance of the class with this definition index.
    SelfInst(u32),
    SelfClass(u32),
    /// The class's parents, as `super()` sees them.
    Super(u32),
    /// A definition in the same file.
    Def(u32),
    Import(u32),
    /// A container, optional or wrapper around a value.
    Seq(TyId),
    Map(TyId, TyId),
    Tuple(#[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>),
    /// What iterating over the value gives.
    Elem(TyId),
    /// What subscripting the value gives.
    Index(TyId),
    Nth(TyId, u8),
    /// The value inside an awaitable, optional or result.
    Unwrap(TyId),
    /// What `with value as x` binds.
    Enter(TyId),
    Union(#[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>),
    Fn(
        #[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>,
        TyId,
    ),
    /// Parameter `param` of a function literal passed as argument `arg`, or
    /// what the argument itself should be when `param` is `u8::MAX`.
    ArgOf {
        callee: TyId,
        arg: u8,
        param: u8,
    },
    Builtin(Sym),
    ModulePath(Sym),
    /// Unqualified C++ name with active block using-directives.
    Scoped(
        TyId,
        #[serde(deserialize_with = "bounded::boxed")] Box<[TyId]>,
    ),
}

pub mod flag {
    pub const TEST: u16 = 1;
    /// Visible to other files.
    pub const EXPORTED: u16 = 1 << 1;
    /// Reading the member calls it.
    pub const PROPERTY: u16 = 1 << 2;
    pub const STATIC: u16 = 1 << 3;
    /// A declaration whose body is elsewhere.
    pub const DECL: u16 = 1 << 4;
    /// The file's default export.
    pub const DEFAULT: u16 = 1 << 5;
    /// Its type was written down rather than inferred.
    pub const TYPED: u16 = 1 << 6;
    /// The last parameter takes any number of arguments.
    pub const VARIADIC: u16 = 1 << 7;
    /// Only visible inside its own file, as `static` in C.
    pub const PRIVATE: u16 = 1 << 8;
    /// Java record field with an implicit accessor.
    pub const COMPONENT: u16 = 1 << 9;
    /// A C++ method declared virtual or explicitly overridden.
    pub const VIRTUAL: u16 = 1 << 10;
    /// A direct typedef of the record defined in the same statement.
    pub const TAG_ALIAS: u16 = 1 << 11;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Def {
    pub name: Sym,
    pub kind: Kind,
    pub parent: Option<u32>,
    /// The type this member belongs to when it is written outside of it.
    pub owner: Option<TyId>,
    pub signature: String,
    /// Line of the name itself, 1-based like all lines here.
    pub line: u32,
    /// First line, including decorators and attributes.
    pub start_line: u32,
    pub end_line: u32,
    pub sig_end_line: u32,
    pub flags: u16,
    #[serde(deserialize_with = "bounded::vec")]
    pub bases: Vec<TyId>,
    /// Return type of a function, value of a variable, target of an alias,
    /// metaclass of a class.
    pub ty: TyId,
    #[serde(deserialize_with = "bounded::vec")]
    pub params: Vec<TyId>,
    #[serde(deserialize_with = "bounded::vec")]
    pub type_params: Vec<TyId>,
    /// What a decorated definition becomes, when a decorator replaces it.
    pub decorated: TyId,
    /// Fewest arguments a call needs.
    pub min_args: u8,
}

impl Def {
    pub fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ref {
    pub name: Sym,
    /// A symbolic target, optionally wrapped in a call for overload resolution.
    pub target: TyId,
    pub kind: RefKind,
    pub line: u32,
    pub from: Option<u32>,
    /// Number of arguments when it is a call, or [`NO_ARGS`].
    pub args: u8,
}

pub const NO_ARGS: u8 = u8::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    /// The module itself.
    Module,
    /// Every public name in it.
    All,
    Item(Sym),
    /// A path expression, as in Rust.
    Path(TyId),
    /// Everything behind a path expression.
    Glob(TyId),
}

impl What {
    pub fn is_star(self) -> bool {
        matches!(self, What::All | What::Glob(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    pub module: Sym,
    /// Leading dots of a Python relative import.
    pub level: u8,
    pub what: What,
    /// The name it is bound to here; for a re-export, the name others see.
    pub alias: Sym,
    /// Definition whose module scope it belongs to, plus one.
    pub encl: u32,
    /// Bound inside a function, so not part of the module.
    pub local: bool,
    /// Visible to files that import this one.
    pub reexport: bool,
    /// Binds a name in this file.
    pub binds: bool,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fact {
    Port(String),
    /// Host and port of a listening socket, as written.
    Listen {
        host: Option<String>,
        port: Option<String>,
    },
    Env(String),
    /// A route on router `router`; `handler` names the function.
    Route {
        method: String,
        path: Option<String>,
        router: TyId,
        handler: String,
    },
    /// `child` is served under `prefix` of `parent`.
    Mount {
        parent: TyId,
        prefix: Option<String>,
        child: TyId,
        /// Module path when the child is named by text, as in Django.
        module: Option<String>,
    },
    /// A prefix given where the router is created or declared.
    Prefix {
        router: TyId,
        prefix: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceFact {
    pub line: u32,
    pub fact: Fact,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Config {
    #[default]
    None,
    GoMod {
        module: String,
    },
    Cargo {
        name: String,
        lib: Option<String>,
        #[serde(deserialize_with = "bounded::vec")]
        deps: Vec<(String, String)>,
    },
    TsConfig {
        #[serde(deserialize_with = "bounded::vec")]
        extends: Vec<String>,
        base_url: Option<String>,
        #[serde(deserialize_with = "bounded::path_list")]
        paths: Vec<(String, Vec<String>)>,
    },
    Npm {
        name: String,
        #[serde(deserialize_with = "bounded::vec")]
        entry: Vec<String>,
    },
}

/// How a file looked when it was last read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub mtime: i64,
    /// Time of the last metadata change, which cannot be set back by a tool.
    pub ctime: i64,
    pub inode: u64,
}

/// Why a file was left out of the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Skip {
    TooLarge,
    Binary,
    Minified,
    Generated,
    Unreadable,
    Complex,
}

impl Skip {
    pub fn label(self) -> &'static str {
        match self {
            Skip::TooLarge => "over 1 MB",
            Skip::Binary => "binary",
            Skip::Minified => "minified",
            Skip::Generated => "generated",
            Skip::Unreadable => "unreadable",
            Skip::Complex => "too complex",
        }
    }
}

/// All strings of one file in one buffer, sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Strings {
    text: String,
    #[serde(deserialize_with = "bounded::vec")]
    ends: Vec<u32>,
}

impl Strings {
    pub(crate) fn contains_id(&self, id: Sym) -> bool {
        (id as usize) < self.ends.len()
    }
    pub fn from_sorted<'a>(items: impl Iterator<Item = &'a str>) -> Strings {
        let mut out = Strings::default();
        for item in items {
            out.text.push_str(item);
            out.ends.push(out.text.len() as u32);
        }
        out
    }

    pub fn get(&self, sym: Sym) -> &str {
        let i = sym as usize;
        let start = match i {
            0 => 0,
            _ => self.ends.get(i - 1).copied().unwrap_or(0) as usize,
        };
        let end = self.ends.get(i).copied().unwrap_or(0) as usize;
        self.text.get(start..end).unwrap_or("")
    }

    pub fn find(&self, text: &str) -> Option<Sym> {
        let (mut lo, mut hi) = (0, self.ends.len() as u32);
        while lo < hi {
            let mid = (lo + hi) / 2;
            match self.get(mid).cmp(text) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileFacts {
    /// Relative to the root, with forward slashes.
    pub path: String,
    pub lang: Lang,
    pub stamp: Stamp,
    /// When the content was read, in the clock of `stamp`.
    pub read_at: i64,
    pub hash: [u8; 32],
    pub skipped: Option<Skip>,
    /// Declared package, for languages where it matters.
    pub package: String,
    pub strings: Strings,
    #[serde(deserialize_with = "bounded::vec")]
    pub defs: Vec<Def>,
    #[serde(deserialize_with = "bounded::vec")]
    pub imports: Vec<Import>,
    /// Types and the interfaces they are declared to have somewhere else, as
    /// with `impl Trait for Type`.
    #[serde(deserialize_with = "bounded::vec")]
    pub impls: Vec<(TyId, TyId)>,
    /// Names that other JavaScript modules see, and what they stand for. In
    /// Python, the names listed in `__all__`.
    #[serde(deserialize_with = "bounded::vec")]
    pub exports: Vec<(Sym, TyId)>,
    #[serde(deserialize_with = "bounded::vec")]
    pub surface: Vec<SurfaceFact>,
    pub config: Config,
    // Keep these last. The on-disk directory stores the preceding fields.
    pub tys: crate::tables::Table<Ty>,
    pub refs: crate::tables::Table<Ref>,
}

impl FileFacts {
    pub fn str(&self, sym: Sym) -> &str {
        self.strings.get(sym)
    }
    pub fn ty(&self, id: TyId) -> &Ty {
        self.tys.get(id as usize).unwrap_or(&Ty::Unknown)
    }
    /// Name or member that a reference calls, before evaluating the result.
    pub(crate) fn ref_target(&self, r: &Ref) -> TyId {
        match self.ty(r.target) {
            Ty::Call(callee, _) if matches!(self.lang, Lang::Cpp | Lang::Java) => *callee,
            _ => r.target,
        }
    }
    pub fn def_name(&self, def: u32) -> &str {
        self.defs
            .get(def as usize)
            .map_or("", |d| self.strings.get(d.name))
    }
    /// `Outer.inner` name of a definition inside this file.
    pub fn qualified(&self, def: u32) -> String {
        let mut parts = Vec::new();
        let mut current = Some(def);
        while let Some(d) = current.and_then(|i| self.defs.get(i as usize)) {
            let name = self.str(d.name);
            if !name.is_empty() {
                parts.push(name);
            }
            if let Some(owner) = d.owner {
                let outer = self.type_name(owner);
                if !outer.is_empty() {
                    parts.push(outer);
                }
                break;
            }
            current = d.parent.filter(|p| Some(*p) < current);
        }
        parts.reverse();
        parts.join(".")
    }
    /// Last name in a type expression.
    pub fn type_text(&self, ty: TyId) -> String {
        self.type_name(ty).to_owned()
    }
    pub(crate) fn type_name(&self, mut ty: TyId) -> &str {
        loop {
            match self.ty(ty) {
                Ty::Builtin(sym) | Ty::Name(sym, _) | Ty::Attr(_, sym) => return self.str(*sym),
                Ty::Inst(inner) | Ty::Seq(inner) | Ty::Applied(inner, _) if *inner < ty => {
                    ty = *inner
                }
                Ty::Def(def) | Ty::SelfClass(def) | Ty::SelfInst(def) => {
                    return self.def_name(*def);
                }
                _ => return "",
            }
        }
    }
}

impl FileFacts {
    /// The writer numbers definitions and types in construction order. Requiring
    /// earlier parents and operands also rules out cycles without recursion.
    pub(crate) fn valid(&self) -> bool {
        self.valid_with(None)
    }

    fn valid_with(&self, deferred: Option<usize>) -> bool {
        let strings = &self.strings;
        let mut prev = 0;
        for &end in &strings.ends {
            if end < prev || !strings.text.is_char_boundary(end as usize) {
                return false;
            }
            prev = end;
        }
        if prev as usize != strings.text.len()
            || (1..strings.ends.len() as u32).any(|i| self.str(i - 1) > self.str(i))
            || self.path.is_empty()
            || self.path.len() > 4096
            || self.path.contains('\0')
            || self.path.split('/').any(|c| matches!(c, "" | "." | ".."))
            || std::path::Path::new(&self.path)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return false;
        }
        let sym = |s: Sym| (s as usize) < strings.ends.len();
        let def = |d: u32| (d as usize) < self.defs.len();
        let scope = |e: u32| e == 0 || def(e - 1);
        let ty = |t: TyId| (t as usize) < deferred.unwrap_or_else(|| self.tys.len());
        if deferred.is_none() && !Bounds::new(self).valid(&self.tys, &self.refs) {
            return false;
        }
        let line = |n: u32| (1..=1_000_001).contains(&n);
        self.defs.iter().enumerate().all(|(i, d)| {
            sym(d.name)
                && d.parent.is_none_or(|p| (p as usize) < i)
                && d.owner.is_none_or(ty)
                && ty(d.ty)
                && ty(d.decorated)
                && [d.line, d.start_line, d.end_line, d.sig_end_line]
                    .into_iter()
                    .all(line)
                && d.start_line <= d.end_line
                && d.bases
                    .iter()
                    .chain(&d.params)
                    .chain(&d.type_params)
                    .copied()
                    .all(ty)
        }) && self.imports.iter().all(|i| {
            line(i.line)
                && scope(i.encl)
                && sym(i.alias)
                && sym(i.module)
                && match i.what {
                    What::Item(s) => sym(s),
                    What::Path(t) | What::Glob(t) => ty(t),
                    _ => true,
                }
        }) && self.impls.iter().all(|&(a, b)| ty(a) && ty(b))
            && self.exports.iter().all(|&(s, t)| sym(s) && ty(t))
            && self.surface.iter().all(|s| {
                line(s.line)
                    && match s.fact {
                        Fact::Route { router, .. } | Fact::Prefix { router, .. } => ty(router),
                        Fact::Mount { parent, child, .. } => ty(parent) && ty(child),
                        _ => true,
                    }
            })
    }
}

/// Everything a table page needs to validate links into its directory record.
#[derive(Debug, Clone)]
pub(crate) struct Bounds {
    symbols: usize,
    definitions: usize,
    imports: Box<[Option<TyId>]>,
}

impl Bounds {
    pub(crate) fn new(f: &FileFacts) -> Self {
        Self {
            symbols: f.strings.ends.len(),
            definitions: f.defs.len(),
            imports: f
                .imports
                .iter()
                .map(|import| match import.what {
                    What::Path(t) | What::Glob(t) => Some(t),
                    _ => None,
                })
                .collect(),
        }
    }
    pub(crate) fn valid(&self, tys: &[Ty], refs: &[Ref]) -> bool {
        if !tys.starts_with(&[Ty::Unknown, Ty::Nothing, Ty::External]) {
            return false;
        }
        let sym = |s: Sym| (s as usize) < self.symbols;
        let def = |d: u32| (d as usize) < self.definitions;
        let scope = |e: u32| e == 0 || def(e - 1);
        for (i, t) in tys.iter().enumerate().skip(3) {
            let child = |c: TyId| (c as usize) < i;
            let ok = match t {
                Ty::Unknown | Ty::Nothing | Ty::External => false,
                Ty::Name(s, e) => sym(*s) && scope(*e),
                Ty::Builtin(s) | Ty::ModulePath(s) => sym(*s),
                Ty::Attr(c, s) | Ty::Part(c, s) | Ty::Param(s, c) => child(*c) && sym(*s),
                Ty::Call(c, a) | Ty::Applied(c, a) | Ty::Scoped(c, a) | Ty::Fn(a, c) => {
                    child(*c) && a.iter().copied().all(child)
                }
                Ty::Tuple(a) => a.iter().copied().all(child),
                // The extractor always flattens unions before interning.
                Ty::Union(a) => {
                    a.len() <= crate::lang::MAX_UNION + 1
                        && a.iter()
                            .all(|&c| child(c) && !matches!(tys[c as usize], Ty::Union(_)))
                }
                Ty::Mapped(a, b) | Ty::Map(a, b) => child(*a) && child(*b),
                Ty::SelfInst(d) | Ty::SelfClass(d) | Ty::Super(d) | Ty::Def(d) => def(*d),
                Ty::Import(j) => self
                    .imports
                    .get(*j as usize)
                    .is_some_and(|t| t.is_none_or(child)),
                Ty::Inst(c)
                | Ty::Seq(c)
                | Ty::Elem(c)
                | Ty::Index(c)
                | Ty::Nth(c, _)
                | Ty::Unwrap(c)
                | Ty::Enter(c)
                | Ty::ArgOf { callee: c, .. } => child(*c),
            };
            if !ok {
                return false;
            }
        }
        refs.iter().all(|r| {
            (1..=1_000_001).contains(&r.line)
                && sym(r.name)
                && (r.target as usize) < tys.len()
                && r.from.is_none_or(def)
        })
    }
}

/// The empty table placeholders make this a valid FileFacts wire record.
/// Validate the directory now, then validate every link when reading its page.
pub(crate) fn directory(blob: &[u8], count: usize) -> Option<FileFacts> {
    if !(3..=2_000_000).contains(&count) {
        return None;
    }
    let (facts, rest) = bounded::with_budget(blob.len(), || {
        postcard::take_from_bytes::<FileFacts>(blob).ok()
    })?;
    (rest.is_empty()
        && facts.tys.is_empty()
        && facts.refs.is_empty()
        && facts.valid_with(Some(count)))
    .then_some(facts)
}

/// Decodes one file's facts with bounded sequence expansion and validates it.
pub(crate) fn decode(blob: &[u8], ranking: bool) -> Option<FileFacts> {
    let (mut facts, rest) = bounded::with_budget(blob.len(), || {
        postcard::take_from_bytes::<FileFacts>(blob).ok()
    })?;
    if !rest.is_empty() || !facts.valid() {
        return None;
    }
    facts.tys.defer();
    // Inline records have no frequency summary. Keep their references for ranking.
    if ranking {
        facts.refs.keep_decoded();
    } else {
        facts.refs.defer();
    }

    Some(facts)
}

pub(crate) mod bounded {
    use serde::de::{self, Deserialize, Deserializer, SeqAccess, Visitor};
    use std::cell::Cell;
    use std::marker::PhantomData;

    /// Most sequence items allowed while decoding one file's facts.
    const MAX_ITEMS: usize = 2_000_000;
    /// Most in-memory sequence bytes allowed for one decoded file.
    const MAX_BYTES: usize = 32 << 20;
    /// Maximum ratio of decoded sequence bytes to encoded blob bytes.
    const EXPANSION: usize = 12;
    const FLOOR_BYTES: usize = 64 << 10;

    thread_local! {
        static BUDGET: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    }

    struct Reset(Option<(usize, usize)>);

    impl Drop for Reset {
        fn drop(&mut self) {
            BUDGET.set(self.0);
        }
    }

    pub(crate) fn with_budget<R>(blob_len: usize, work: impl FnOnce() -> R) -> R {
        measured(blob_len, work).0
    }

    // Sequence charges include nested boxed argument lists. The cache
    // reuses these checked lengths instead of guessing from compressed size.
    pub(crate) fn measured<R>(blob_len: usize, work: impl FnOnce() -> R) -> (R, usize) {
        let space = blob_len
            .saturating_mul(EXPANSION)
            .saturating_add(FLOOR_BYTES)
            .min(MAX_BYTES);
        let previous = BUDGET.replace(Some((MAX_ITEMS, space)));
        let _reset = Reset(previous);
        let result = work();
        let remaining = BUDGET.get().unwrap().1;
        (result, space - remaining)
    }

    fn reserve<E: de::Error>(count: usize, elem_size: usize) -> Result<(), E> {
        let bytes = count
            .checked_mul(elem_size)
            .ok_or_else(|| E::custom("sequence too large"))?;
        let Some((items, space)) = BUDGET.get() else {
            return if count <= MAX_ITEMS {
                Ok(())
            } else {
                Err(E::custom("sequence too long"))
            };
        };
        if count > items || bytes > space {
            return Err(E::custom("blob expands too far"));
        }
        BUDGET.set(Some((items - count, space - bytes)));
        Ok(())
    }

    pub(crate) fn vec<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        struct BoundedVec<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for BoundedVec<T> {
            type Value = Vec<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a sequence")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
                let elem_size = std::mem::size_of::<T>();
                let known = seq.size_hint();
                if let Some(len) = known {
                    reserve::<A::Error>(len, elem_size)?;
                }
                // Postcard gives an exact length. Only preallocate it after
                // reserve validated the per-blob byte and item budgets above.
                let cap = match (known, BUDGET.get()) {
                    (Some(n), Some(_)) => n,
                    (Some(n), None) => n.min(4096 / elem_size.max(1)),
                    (None, _) => 0,
                };
                let mut out = Vec::with_capacity(cap);
                let mut seen = 0usize;
                while let Some(item) = seq.next_element::<T>()? {
                    seen += 1;
                    if known.is_none_or(|len| seen > len) {
                        reserve::<A::Error>(1, elem_size)?;
                    }
                    out.push(item);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_seq(BoundedVec(PhantomData))
    }

    pub(crate) fn boxed<'de, D, T>(deserializer: D) -> Result<Box<[T]>, D::Error>
    where
        D: Deserializer<'de>,
        T: Deserialize<'de>,
    {
        vec(deserializer).map(Vec::into_boxed_slice)
    }

    struct BoundedStrings(Vec<String>);

    impl<'de> Deserialize<'de> for BoundedStrings {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            vec(deserializer).map(Self)
        }
    }

    pub(crate) fn path_list<'de, D>(deserializer: D) -> Result<Vec<(String, Vec<String>)>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let items: Vec<(String, BoundedStrings)> = vec(deserializer)?;
        Ok(items.into_iter().map(|(k, v)| (k, v.0)).collect())
    }
}
