//! Turns source text into [`FileFacts`]. Each language has its own walker; the
//! shared state for scopes, names and symbolic values is [`Cx`].

mod c;
mod config;
mod endpoints;
mod go;
mod java;
mod js;
mod python;
mod rust;
pub(crate) use rust::TRANSPARENT;

use crate::facts::*;
use crate::secrets::redact;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::OnceLock;
use tree_sitter::{Node, Parser, Range, Tree};

/// Nesting beyond this is skipped, so hostile input cannot exhaust the stack.
const MAX_DEPTH: u32 = 1000;
/// Smaller limit used when the deep-stack worker pool could not be created.
const SHALLOW_DEPTH: u32 = 100;
/// Room for that many nested calls, reserved but only used by deep files.
const STACK: usize = 64 << 20;
const MAX_THREADS: usize = 16;
const MAX_NODES: usize = 2_500_000;
/// Bytes that may be read to parse one file. Some grammars look past every
/// comment for the next statement, which takes the square of a file's size. A
/// count, unlike a time limit, gives the same result on every machine.
const MAX_READ: usize = 512 << 20;
const CHUNK: usize = 1024;
const MAX_SIGNATURE: usize = 240;
const MAX_SIGN_RAW: usize = 4096;
pub(crate) const MAX_UNION: usize = 8;

thread_local! {
    static DEEP_STACK: Cell<bool> = const { Cell::new(false) };
}

fn depth_limit() -> u32 {
    if DEEP_STACK.get() {
        MAX_DEPTH
    } else {
        SHALLOW_DEPTH
    }
}

pub fn language_of(path: &str) -> Option<Lang> {
    let name = path.rsplit('/').next().unwrap_or(path);
    if config::is_config(name) {
        return Some(Lang::Config);
    }
    Some(match name.rsplit_once('.')?.1 {
        "rs" => Lang::Rust,
        "py" | "pyi" | "pyw" => Lang::Python,
        "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
        "ts" | "mts" | "cts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        "java" => Lang::Java,
        "c" | "h" => Lang::C,
        "cc" | "cpp" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "ipp" | "inl" | "tpp"
        | "ixx" | "cppm" => Lang::Cpp,
        _ => return None,
    })
}

pub(crate) fn grammar(lang: Lang) -> tree_sitter::Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python | Lang::Config => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
        Lang::Java => tree_sitter_java::LANGUAGE.into(),
        Lang::C => tree_sitter_c::LANGUAGE.into(),
        Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
    }
}

thread_local! {
    static PARSERS: RefCell<FxHashMap<Lang, Parser>> = RefCell::default();
}

/// Parses text, or only the part of it inside `range`.
pub(crate) fn parse(lang: Lang, text: &str, range: Option<Range>) -> Option<Tree> {
    PARSERS.with_borrow_mut(|parsers| {
        let parser = parsers.entry(lang).or_insert_with(|| {
            let mut parser = Parser::new();
            // A mismatch leaves the parser without a language and it then
            // returns no tree, which callers handle.
            let _ = parser.set_language(&grammar(lang));
            parser
        });
        parser.set_included_ranges(range.as_slice()).ok()?;
        // Count parser progress even during error recovery where the input
        // offset may stop advancing. A cancelled parser must not resume on
        // the next file handled by this worker.
        let mut remaining = 200_000_u32;
        let read = Cell::new(0);
        let mut progress = |_: &tree_sitter::ParseState| {
            remaining -= 1;
            if remaining == 0 || read.get() > MAX_READ {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        };
        let mut next = 0;
        let options = tree_sitter::ParseOptions::new().progress_callback(&mut progress);
        let tree = parser.parse_with_options(
            &mut |i, _| {
                let rest = text.as_bytes().get(i..).unwrap_or_default();
                // Going on from the last chunk means that it was read whole.
                // Jumps back by a token are common and cost next to nothing.
                if i == next {
                    read.set(read.get() + CHUNK);
                }
                next = i + CHUNK;
                &rest[..rest.len().min(CHUNK)]
            },
            None,
            Some(options),
        );
        if tree.is_none() {
            parser.reset();
        }
        tree.filter(|tree| bounded(tree.root_node()))
    })
}

/// A single iterative check protects every recursive helper, including
/// reparsed annotations and macros. Skip subtrees too small to reach the limit.
fn bounded(root: Node) -> bool {
    let limit = depth_limit();
    if root.descendant_count() > MAX_NODES {
        return false;
    }
    let mut cursor = root.walk();
    loop {
        let depth = cursor.depth();
        if depth >= limit {
            return false;
        }
        if cursor.node().descendant_count() > (limit - depth) as usize && cursor.goto_first_child()
        {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return true;
            }
        }
    }
}

/// Runs work that parses on threads whose stack fits the deepest allowed file.
pub(crate) fn on_deep_stack<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    static WORKERS: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    let build = || {
        let mut threads = std::thread::available_parallelism()
            .map_or(1, usize::from)
            .min(MAX_THREADS);
        loop {
            let built = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .stack_size(STACK)
                .start_handler(|_| DEEP_STACK.set(true))
                .build();
            if let Ok(pool) = built {
                return Some(pool);
            }
            if threads <= 1 {
                return None;
            }
            threads /= 2;
        }
    };
    match WORKERS.get_or_init(build) {
        Some(workers) => workers.install(work),
        None => work(),
    }
}

/// Reads one file's facts. Text that does not parse still gives what it can.
pub fn extract(path: &str, lang: Lang, bytes: &[u8]) -> FileFacts {
    on_deep_stack(|| extract_here(path, lang, bytes))
}

/// The text and tree that a file's facts are read from, and the language it
/// was read as. Masking keeps every byte offset. No tree means too complex.
pub(crate) fn syntax<'t>(
    path: &str,
    lang: Lang,
    text: &'t str,
) -> (Cow<'t, str>, Lang, Option<Tree>) {
    let text = match lang.family() {
        Lang::C => c::without_linkage(text),
        Lang::JavaScript if lang == Lang::TypeScript => js::separated(text),
        _ => Cow::Borrowed(text),
    };
    // C++ headers usually end in .h too.
    let header = lang == Lang::C && path.ends_with(".h");
    let (input, cpp) = if lang.family() == Lang::C {
        c::prepared(&text, header)
    } else {
        (Cow::Borrowed(&*text), false)
    };
    let lang = match lang {
        Lang::C if header && (cpp || c::looks_like_cpp(&text)) => Lang::Cpp,
        other => other,
    };
    // Flow annotations can cause the JS grammar to swallow whole functions.
    // Try the compatible typed syntax for explicit Flow headers only. Keep
    // JavaScript file identity for import resolution and language counts.
    let flow = lang == Lang::JavaScript
        && text.lines().take(20).any(|line| {
            let line = line.trim_start();
            (line.starts_with("//") || line.starts_with("/*") || line.starts_with('*'))
                && line.split_whitespace().any(|word| word == "@flow")
        });
    let tree = if flow {
        parse(Lang::Tsx, &input, None).or_else(|| parse(lang, &input, None))
    } else {
        parse(lang, &input, None)
    };
    drop(input);
    (text, lang, tree)
}

fn extract_here(path: &str, lang: Lang, bytes: &[u8]) -> FileFacts {
    let text = String::from_utf8_lossy(bytes);
    if lang == Lang::Config {
        let config = config::parse(path, &text);
        let mut facts = Cx::new(path, lang, &text).finish(path);
        facts.config = config;
        return facts;
    }
    let (text, lang, tree) = syntax(path, lang, &text);
    let mut cx = Cx::new(path, lang, &text);
    let Some(tree) = tree else {
        let mut facts = cx.finish(path);
        facts.skipped = Some(Skip::Complex);
        return facts;
    };
    let root = tree.root_node();
    endpoints::declarations(&mut cx, root, path);
    match lang {
        Lang::Rust => rust::walk(&mut cx, root),
        Lang::Python => python::walk(&mut cx, root),
        Lang::JavaScript | Lang::TypeScript | Lang::Tsx => js::walk(&mut cx, root),
        Lang::Go => go::walk(&mut cx, root),
        Lang::Java => java::walk(&mut cx, root),
        Lang::C | Lang::Cpp => c::walk(&mut cx, root),
        Lang::Config => {}
    }
    cx.finish(path)
}

/// Whether a file holds tests, going by the usual naming conventions.
pub fn is_test_path(path: &str) -> bool {
    let p = Path::new(path);
    let in_dir = p.parent().is_some_and(|dir| {
        dir.components().any(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some("test" | "tests" | "__tests__" | "spec" | "e2e" | "testing")
            )
        })
    });
    let stem = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    in_dir
        || stem.starts_with("test_")
        || [".test.", ".spec.", "_test.", "_tests.", "_spec."]
            .iter()
            .any(|m| stem.contains(m))
        || ["Test.java", "Tests.java"]
            .iter()
            .any(|m| stem.ends_with(m))
}

/// Bindings inside one function body.
#[derive(Default)]
struct Frame {
    env: FxHashMap<Sym, TyId>,
    /// Every value a name was given, for closures that run later.
    seen: FxHashMap<Sym, Vec<TyId>>,
    /// What to restore when each open block ends.
    blocks: Vec<Vec<(Sym, Option<TyId>)>>,
    returns: Vec<TyId>,
    yields: Vec<TyId>,
}

type Env = FxHashMap<Sym, TyId>;

pub(crate) struct Cx<'s> {
    src: &'s str,
    lang: Lang,
    names: FxHashMap<String, Sym>,
    list: Vec<String>,
    tys: Vec<Ty>,
    ty_ids: FxHashMap<Ty, TyId>,
    defs: Vec<Def>,
    indexed_defs: usize,
    members: FxHashMap<(u32, Sym), u32>,
    snapshot_budget: usize,
    signature_budget: usize,
    refs: Vec<Ref>,
    imports: Vec<Import>,
    impls: Vec<(TyId, TyId)>,
    exports: Vec<(Sym, TyId)>,
    surface: Vec<SurfaceFact>,
    routers: endpoints::Routers,
    package: String,
    frames: Vec<Frame>,
    /// Innermost definition being walked.
    cur: Option<u32>,
    /// Innermost class or inline module, plus one.
    encl: u32,
    depth: u32,
    test_file: bool,
    /// Some path has been narrowed, so member reads have to check.
    narrowed_paths: bool,
}

impl<'s> Cx<'s> {
    fn new(path: &str, lang: Lang, src: &'s str) -> Cx<'s> {
        let mut cx = Cx {
            src,
            lang,
            names: FxHashMap::default(),
            list: Vec::new(),
            tys: Vec::new(),
            ty_ids: FxHashMap::default(),
            defs: Vec::new(),
            indexed_defs: 0,
            members: FxHashMap::default(),
            snapshot_budget: 1_000_000,
            signature_budget: 8_000_000,
            refs: Vec::new(),
            imports: Vec::new(),
            impls: Vec::new(),
            exports: Vec::new(),
            surface: Vec::new(),
            routers: endpoints::Routers::default(),
            package: String::new(),
            frames: vec![Frame::default()],
            cur: None,
            encl: 0,
            depth: MAX_DEPTH - depth_limit(),
            test_file: is_test_path(path),
            narrowed_paths: false,
        };
        for ty in [Ty::Unknown, Ty::Nothing, Ty::External] {
            cx.ty(ty);
        }
        cx
    }

    fn text(&self, node: Node) -> &'s str {
        self.src.get(node.byte_range()).unwrap_or("")
    }

    fn sym(&mut self, text: &str) -> Sym {
        if let Some(&sym) = self.names.get(text) {
            return sym;
        }
        let sym = self.list.len() as Sym;
        self.list.push(redact(text).into_owned());
        self.names.insert(text.to_string(), sym);
        sym
    }

    fn node_sym(&mut self, node: Node) -> Sym {
        let text = self.text(node);
        self.sym(text)
    }

    fn sym_text(&self, sym: Sym) -> &str {
        self.list.get(sym as usize).map_or("", String::as_str)
    }

    fn ty(&mut self, ty: Ty) -> TyId {
        if let Some(&id) = self.ty_ids.get(&ty) {
            return id;
        }
        let id = self.tys.len() as TyId;
        self.tys.push(ty.clone());
        self.ty_ids.insert(ty, id);
        id
    }

    fn ty_of(&self, id: TyId) -> &Ty {
        self.tys.get(id as usize).unwrap_or(&Ty::Unknown)
    }

    /// Wraps a value, keeping the ones that say nothing as they are.
    fn wrap(&mut self, inner: TyId, make: impl FnOnce(TyId) -> Ty) -> TyId {
        match inner {
            UNKNOWN | NOTHING | EXTERNAL => inner,
            _ => self.ty(make(inner)),
        }
    }

    fn attr(&mut self, object: TyId, name: Sym) -> TyId {
        if object == EXTERNAL {
            return EXTERNAL;
        }
        self.ty(Ty::Attr(object, name))
    }

    fn call(&mut self, callee: TyId, args: &[TyId]) -> TyId {
        let silent = |a: &&TyId| matches!(**a, UNKNOWN | EXTERNAL | NOTHING);
        let kept = if matches!(self.lang, Lang::Java | Lang::Cpp) {
            args.len()
        } else {
            args.len() - args.iter().rev().take_while(silent).count()
        };
        self.wrap(callee, |callee| Ty::Call(callee, args[..kept].into()))
    }

    /// Result of a call whose first argument may be a callback.
    fn call_with(&mut self, callee: TyId, args: &[TyId]) -> TyId {
        let callback = args.first().and_then(|a| match self.ty_of(*a) {
            Ty::Fn(_, ret) => Some(*ret),
            _ => None,
        });
        match (callback, self.ty_of(callee)) {
            (Some(ret), Ty::Attr(..)) => self.ty(Ty::Mapped(callee, ret)),
            _ => self.call(callee, args),
        }
    }

    fn seq(&mut self, inner: TyId) -> TyId {
        self.ty(Ty::Seq(inner))
    }

    fn union(&mut self, parts: impl IntoIterator<Item = TyId>) -> TyId {
        let mut flat: Vec<TyId> = Vec::new();
        for part in parts {
            match self.ty_of(part) {
                Ty::Union(inner) => flat.extend(inner.iter()),
                Ty::Nothing => {}
                _ => flat.push(part),
            }
        }
        let mut unique: Vec<TyId> = Vec::new();
        for part in flat {
            if !unique.contains(&part) {
                unique.push(part);
                if unique.len() > MAX_UNION {
                    break;
                }
            }
        }
        if unique.len() > MAX_UNION {
            unique.truncate(MAX_UNION);
            unique.push(UNKNOWN);
        }
        match unique.as_slice() {
            [] => NOTHING,
            [one] => *one,
            _ => self.ty(Ty::Union(unique.into_boxed_slice())),
        }
    }

    // --- scopes ---

    fn top(&mut self) -> &mut Frame {
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        let last = self.frames.len() - 1;
        &mut self.frames[last]
    }

    fn in_function(&self) -> bool {
        self.frames.len() > 1
    }

    /// Outside of every function and block, where names belong to the module.
    fn at_top(&self) -> bool {
        self.frames.len() == 1 && self.frames[0].blocks.is_empty()
    }

    fn enter_function(&mut self) {
        self.frames.push(Frame::default());
    }

    fn leave_function(&mut self) -> Frame {
        self.frames.pop().unwrap_or_default()
    }

    fn enter_block(&mut self) {
        self.top().blocks.push(Vec::new());
    }

    fn leave_block(&mut self) {
        let frame = self.top();
        for (sym, old) in frame.blocks.pop().unwrap_or_default().into_iter().rev() {
            match old {
                Some(ty) => frame.env.insert(sym, ty),
                None => frame.env.remove(&sym),
            };
        }
    }

    /// Introduces a name in the innermost block.
    fn declare(&mut self, sym: Sym, ty: TyId) {
        let frame = self.top();
        let old = frame.env.insert(sym, ty);
        if let Some(block) = frame.blocks.last_mut() {
            block.push((sym, old));
        }
        frame.seen.entry(sym).or_default().push(ty);
    }

    /// Gives an existing local name a new value.
    fn assign(&mut self, sym: Sym, ty: TyId) {
        let frame = self.top();
        frame.env.insert(sym, ty);
        frame.seen.entry(sym).or_default().push(ty);
    }

    /// Value of a local name, or `None` when it is not local.
    fn local(&mut self, sym: Sym) -> Option<TyId> {
        let last = self.frames.len().saturating_sub(1);
        if let Some(&ty) = self.frames.get(last).and_then(|f| f.env.get(&sym)) {
            return Some(ty);
        }
        for i in (0..last).rev() {
            let frame = &self.frames[i];
            if self.lang == Lang::Python
                && let Some(all) = frame.seen.get(&sym)
            {
                let all = all.clone();
                return Some(self.union(all));
            }
            if let Some(&ty) = frame.env.get(&sym) {
                return Some(ty);
            }
        }
        None
    }

    fn name_ty(&mut self, sym: Sym) -> TyId {
        match self.local(sym) {
            Some(ty) => ty,
            None => {
                let encl = self.encl;
                self.ty(Ty::Name(sym, encl))
            }
        }
    }

    /// Records that a name, or a path such as `self.x`, has a known type for
    /// the code that follows.
    fn narrow_to(&mut self, subject: Node, ty: TyId) {
        let sym = self.node_sym(subject);
        match subject.kind() {
            "identifier" => {
                if self.local(sym).is_some() {
                    self.assign(sym, ty);
                }
            }
            "attribute" | "member_expression" => {
                self.top().env.insert(sym, ty);
                self.narrowed_paths = true;
            }
            _ => {}
        }
    }

    fn narrowed(&mut self, path: Node) -> Option<TyId> {
        if !self.narrowed_paths {
            return None;
        }
        let sym = *self.names.get(self.text(path))?;
        self.top().env.get(&sym).copied()
    }

    /// Forgets what was known about a path that is assigned to.
    fn widen(&mut self, path: Node) {
        if self.narrowed_paths
            && let Some(&sym) = self.names.get(self.text(path))
        {
            self.top().env.remove(&sym);
        }
    }

    fn snapshot(&mut self) -> Env {
        let cost = self.top().env.capacity();
        self.snapshot_budget = self.snapshot_budget.saturating_sub(cost);
        if self.snapshot_budget == 0 {
            return Env::default();
        }
        self.top().env.clone()
    }

    fn restore(&mut self, env: Env) {
        self.top().env = env;
    }

    /// Joins the bindings of another path through the code into this one.
    fn join(&mut self, other: Env) {
        if self.narrowed_paths {
            // A path is only known if both ways of getting here agree on it.
            let list = std::mem::take(&mut self.list);
            let is_path = |sym: &Sym| list[*sym as usize].contains('.');
            self.top()
                .env
                .retain(|sym, _| !is_path(sym) || other.contains_key(sym));
            self.list = list;
        }
        for (sym, theirs) in other {
            let ours = self.top().env.get(&sym).copied();
            let joined = match ours {
                Some(ours) if ours == theirs => continue,
                Some(ours) => self.union([ours, theirs]),
                None if self.sym_text(sym).contains('.') => continue,
                None => theirs,
            };
            self.top().env.insert(sym, joined);
        }
    }

    // --- output ---

    fn refer(&mut self, sym: Sym, target: TyId, kind: RefKind, node: Node, args: u8) {
        let line = line_of(node);
        self.refs.push(Ref {
            name: sym,
            target,
            kind,
            line,
            from: self.cur,
            args,
        });
    }

    /// Records the use of a plain name and gives its value.
    fn use_name(&mut self, node: Node, kind: RefKind, args: u8) -> TyId {
        let sym = self.node_sym(node);
        let ty = self.name_ty(sym);
        if matches!(self.ty_of(ty), Ty::Name(s, _) if *s == sym)
            || matches!(
                self.ty_of(ty),
                Ty::Def(_) | Ty::Import(_) | Ty::SelfClass(_)
            )
        {
            self.refer(sym, ty, kind, node, args);
        }
        ty
    }

    /// Records the use of `object.name` and gives its value.
    fn use_attr(&mut self, object: TyId, name: Node, kind: RefKind, args: u8) -> TyId {
        let sym = self.node_sym(name);
        let ty = self.attr(object, sym);
        if ty != EXTERNAL {
            self.refer(sym, ty, kind, name, args);
        }
        ty
    }

    /// Adds a definition named by `name` that spans `node`.
    fn define(&mut self, kind: Kind, name: Node, node: Node) -> u32 {
        let sym = self.node_sym(name);
        self.define_as(kind, sym, name, node)
    }

    /// Defines a name that ignores the scope it is written in, like a macro.
    fn define_as_top(&mut self, kind: Kind, name: Node, node: Node) -> u32 {
        let def = self.define(kind, name, node);
        self.def_mut(def).parent = None;
        def
    }

    fn define_as(&mut self, kind: Kind, name: Sym, at: Node, node: Node) -> u32 {
        let index = self.defs.len() as u32;
        let flags = if self.test_file { flag::TEST } else { 0 };
        self.defs.push(Def {
            name,
            kind,
            parent: self.cur,
            owner: None,
            signature: String::new(),
            line: line_of(at),
            start_line: line_of(node),
            end_line: end_line_of(node),
            sig_end_line: line_of(at),
            flags,
            bases: Vec::new(),
            ty: UNKNOWN,
            params: Vec::new(),
            type_params: Vec::new(),
            decorated: UNKNOWN,
            min_args: 0,
        });
        index
    }

    /// Index completed definitions only when member assignments need them.
    fn existing_member(&mut self, class: u32, name: Sym) -> Option<u32> {
        for i in self.indexed_defs..self.defs.len() {
            let d = &self.defs[i];
            if let Some(parent) = d.parent {
                self.members.entry((parent, d.name)).or_insert(i as u32);
            }
        }
        self.indexed_defs = self.defs.len();
        self.members.get(&(class, name)).copied()
    }

    fn def_mut(&mut self, def: u32) -> &mut Def {
        &mut self.defs[def as usize]
    }

    fn flag(&mut self, def: u32, flag: u16) {
        self.def_mut(def).flags |= flag;
    }

    /// Stores the text from `start` up to byte `end` as the signature.
    fn sign(&mut self, def: u32, start: Node, end: usize) {
        let end = end.max(start.start_byte());
        let mut raw = self.src.get(start.start_byte()..end).unwrap_or("");
        if raw.len() > MAX_SIGN_RAW {
            let mut cut = MAX_SIGN_RAW;
            while !raw.is_char_boundary(cut) {
                cut -= 1;
            }
            raw = &raw[..cut];
        }
        self.signature_budget = self.signature_budget.saturating_sub(raw.len());
        if self.signature_budget == 0 {
            return;
        }
        let trimmed = raw.trim_end();
        let lines = trimmed.bytes().filter(|b| *b == b'\n').count() as u32;
        // Long literals add nothing, and cutting before redaction could leave
        // half a credential, so redact first.
        let signature = endpoints::signature(self, trimmed);
        let line = line_of(start) + lines;
        let d = self.def_mut(def);
        d.signature = signature;
        d.sig_end_line = line;
    }

    fn builtin(&mut self, name: &str) -> TyId {
        let sym = self.sym(name);
        self.ty(Ty::Builtin(sym))
    }

    /// Retain arguments on the reference as well as on the result expression.
    fn call_ref(&mut self, end: usize, callee: TyId, args: &[TyId]) {
        if let Some(i) = end.checked_sub(1)
            && self
                .refs
                .get(i)
                .is_some_and(|r| r.target == callee && r.kind == RefKind::Call)
        {
            let call = self.call(callee, args);
            self.refs[i].target = call;
        }
    }

    fn constructor(&mut self, ty: TyId, node: Node, args: &[TyId], count: u8) {
        let base = match *self.ty_of(ty) {
            Ty::Applied(base, _) => base,
            _ => ty,
        };
        let class = match *self.ty_of(base) {
            Ty::Inst(c) => c,
            _ => base,
        };
        if let Ty::Name(sym, _) | Ty::Attr(_, sym) = *self.ty_of(class) {
            let made = self.attr(class, sym);
            let call = self.call(made, args);
            self.refer(sym, call, RefKind::Call, node, count);
        }
    }

    fn fact(&mut self, node: Node, fact: Fact) {
        self.surface.push(SurfaceFact {
            line: line_of(node),
            fact,
        });
    }

    fn finish(mut self, path: &str) -> FileFacts {
        if self.snapshot_budget == 0 || self.signature_budget == 0 {
            let mut facts = Cx::new(path, self.lang, "").finish(path);
            facts.skipped = Some(Skip::Complex);
            return facts;
        }
        let mut order: Vec<Sym> = (0..self.list.len() as Sym).collect();
        order.sort_unstable_by(|a, b| self.list[*a as usize].cmp(&self.list[*b as usize]));
        let mut place = vec![0; order.len()];
        for (new, old) in order.iter().enumerate() {
            place[*old as usize] = new as Sym;
        }
        let strings = Strings::from_sorted(order.iter().map(|s| self.list[*s as usize].as_str()));
        let fix = |sym: &mut Sym| *sym = place.get(*sym as usize).copied().unwrap_or(0);
        for ty in &mut self.tys {
            if let Ty::ModulePath(sym)
            | Ty::Builtin(sym)
            | Ty::Name(sym, _)
            | Ty::Attr(_, sym)
            | Ty::Part(_, sym)
            | Ty::Param(sym, _) = ty
            {
                fix(sym);
            }
        }
        self.defs.iter_mut().for_each(|d| fix(&mut d.name));
        self.refs.iter_mut().for_each(|r| fix(&mut r.name));
        self.exports.iter_mut().for_each(|e| fix(&mut e.0));
        for import in &mut self.imports {
            fix(&mut import.module);
            fix(&mut import.alias);
            if let What::Item(sym) = &mut import.what {
                fix(sym);
            }
        }
        // These arrays stay resident for the life of the graph.
        self.tys.shrink_to_fit();
        self.defs.shrink_to_fit();
        self.refs.shrink_to_fit();
        FileFacts {
            path: path.to_string(),
            lang: self.lang,
            stamp: Stamp::default(),
            read_at: 0,
            hash: [0; 32],
            skipped: None,
            package: self.package,
            strings,
            tys: self.tys.into(),
            defs: self.defs,
            refs: self.refs.into(),
            imports: self.imports,
            impls: self.impls,
            exports: self.exports,
            surface: self.surface,
            config: Config::None,
        }
    }
}

fn line_of(node: Node) -> u32 {
    node.start_position().row as u32 + 1
}

fn end_line_of(node: Node) -> u32 {
    let end = node.end_position();
    // A node that ends at the start of a line does not occupy that line.
    if end.column == 0 && end.row > node.start_position().row {
        end.row as u32
    } else {
        end.row as u32 + 1
    }
}

fn children<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    // What did not parse also counts as an extra, but may hold good code.
    node.named_children(&mut cursor)
        .filter(|n| !n.is_extra() || n.is_error())
        .collect()
}

fn field<'t>(node: Node<'t>, name: &str) -> Option<Node<'t>> {
    node.child_by_field_name(name)
}

fn fields<'t>(node: Node<'t>, name: &str) -> Vec<Node<'t>> {
    let mut cursor = node.walk();
    node.children_by_field_name(name, &mut cursor).collect()
}

fn child_of<'t>(node: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut cursor = node.walk();
    node.children(&mut cursor).find(|c| c.kind() == kind)
}

/// Collapses runs of whitespace, and the padding they leave inside brackets.
fn squash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        let tight = out.ends_with(['(', '[']) || word.starts_with([')', ']', ',']);
        if !out.is_empty() && !tight {
            out.push(' ');
        }
        if word.starts_with([')', ']']) && out.ends_with(',') {
            out.pop();
        }
        out.push_str(word);
    }
    out
}

/// Cuts text to at most `max` bytes at a character boundary.
pub(crate) fn shorten(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max.saturating_sub(3);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", text[..end].trim_end())
}

/// The text inside a plain string literal, if it has no interpolation.
fn literal(text: &str) -> Option<&str> {
    let start = text.find(['"', '\'', '`'])?;
    if start > 2 {
        return None;
    }
    let quote = text[start..].chars().next()?;
    let inner = text[start..].trim_matches(quote);
    (!inner.contains("${")).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_depth_limit_applies_outside_pool() {
        let deep = format!(
            "def f():\n return {}1{}\n",
            "g(".repeat(150),
            ")".repeat(150)
        );
        let shallow = format!("def f():\n return {}1{}\n", "g(".repeat(20), ")".repeat(20));
        assert_eq!(
            extract_here("a.py", Lang::Python, deep.as_bytes()).skipped,
            Some(Skip::Complex)
        );
        assert_eq!(
            extract_here("a.py", Lang::Python, shallow.as_bytes()).skipped,
            None
        );
        assert_eq!(extract("a.py", Lang::Python, deep.as_bytes()).skipped, None);
    }
}
