//! The files of a project seen as one: lookups that cross file boundaries.

use crate::facts::*;
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::{Arc, OnceLock};

/// A definition: file index and definition index inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DefId {
    pub file: u32,
    pub def: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Confidence {
    /// Found through scope, import, class or a known receiver type.
    Exact,
    /// Only the name matches, or the target depends on what runs.
    Guess,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Confidence::Exact => "exact",
            Confidence::Guess => "guess",
        }
    }
}

/// A place where a definition is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Edge {
    pub file: u32,
    pub line: u32,
    pub kind: RefKind,
    pub confidence: Confidence,
    /// Definition that the use sits in.
    pub from: Option<u32>,
    /// How many definitions the name could mean; 1 unless it is a guess.
    pub candidates: u32,
    /// The parent's member that is called, when this one may run instead.
    pub through: Option<DefId>,
}

/// Something an import can lead to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    File(u32),
    /// A directory of Python modules without an `__init__.py`.
    Dir(u32),
    /// Files that share one namespace: a Go or Java package.
    Package(u32),
}

/// Definitions of a file by enclosing definition (plus one) and name.
type Scope = FxHashMap<(u32, Sym), Vec<u32>>;

pub struct Graph {
    pub files: Vec<Arc<FileFacts>>,
    by_path: FxHashMap<String, u32>,
    pub(crate) dirs: Vec<String>,
    dir_ids: FxHashMap<String, u32>,
    pub(crate) packages: Vec<Vec<u32>>,
    package_ids: FxHashMap<(Lang, String), u32>,
    scopes: Vec<OnceLock<Scope>>,
    pub(crate) import_places: Vec<OnceLock<Vec<Vec<Place>>>>,
    /// Members written outside of the type they belong to.
    attached: FxHashMap<DefId, Vec<DefId>>,
    holders: FxHashMap<DefId, DefId>,
    /// C/C++ declarations and direct typedefs redirect to a unique record.
    records: FxHashMap<DefId, DefId>,
    record_names: FxHashMap<DefId, Vec<DefId>>,
    /// `.h` files parsed as C that participate in C++ overloading.
    cpp_headers: FxHashSet<u32>,
    /// Parents declared outside of the type, by file and type expression.
    pub(crate) extra_bases: FxHashMap<DefId, Vec<(u32, TyId)>>,
    heirs: OnceLock<FxHashMap<DefId, Vec<DefId>>>,
    pub(crate) python_roots: Vec<String>,
    pub(crate) configs: Vec<u32>,
}

/// Directory part of a path; empty for a file at the root.
pub fn parent_dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

impl Graph {
    pub fn new(files: Vec<Arc<FileFacts>>) -> Graph {
        let mut by_path = FxHashMap::default();
        let mut dirs: Vec<String> = Vec::new();
        let mut dir_ids: FxHashMap<String, u32> = FxHashMap::default();
        let mut packages: Vec<Vec<u32>> = Vec::new();
        let mut package_ids = FxHashMap::default();
        let mut configs = Vec::new();
        for (i, file) in files.iter().enumerate() {
            let i = i as u32;
            by_path.insert(file.path.clone(), i);
            let key = match file.lang {
                Lang::Config => {
                    configs.push(i);
                    continue;
                }
                Lang::Go => {
                    if file.package.is_empty() {
                        continue;
                    }
                    format!("{}\0{}", parent_dir(&file.path), file.package)
                }
                Lang::Java => file.package.clone(),
                _ => {
                    let mut dir = parent_dir(&file.path);
                    while !dir_ids.contains_key(dir) {
                        dir_ids.insert(dir.to_string(), dirs.len() as u32);
                        dirs.push(dir.to_string());
                        dir = parent_dir(dir);
                    }
                    continue;
                }
            };
            let id = *package_ids.entry((file.lang, key)).or_insert_with(|| {
                packages.push(Vec::new());
                packages.len() as u32 - 1
            });
            packages[id as usize].push(i);
            if file.lang == Lang::Go
                && file.package != "main"
                && !file.package.ends_with("_test")
                && !file.path.ends_with("_test.go")
            {
                package_ids.insert((Lang::Go, parent_dir(&file.path).to_string()), id);
            }
        }
        let python_roots = python_roots(&files, &by_path);
        let mut graph = Graph {
            scopes: files.iter().map(|_| OnceLock::new()).collect(),
            import_places: files.iter().map(|_| OnceLock::new()).collect(),
            files,
            by_path,
            dirs,
            dir_ids,
            packages,
            package_ids,
            attached: FxHashMap::default(),
            holders: FxHashMap::default(),
            records: FxHashMap::default(),
            record_names: FxHashMap::default(),
            cpp_headers: FxHashSet::default(),
            extra_bases: FxHashMap::default(),
            heirs: OnceLock::new(),
            python_roots,
            configs,
        };
        graph.cpp_headers = graph.find_cpp_headers();
        graph.index_records();
        graph.attached = graph.attach();
        for (&owner, members) in &graph.attached {
            for &member in members {
                graph
                    .holders
                    .entry(member)
                    .and_modify(|h| *h = owner.min(*h))
                    .or_insert(owner);
            }
        }
        graph.extra_bases = graph.implementations();
        graph
    }

    /// Headers parsed as C that are included from C++ or overload a function name.
    fn find_cpp_headers(&self) -> FxHashSet<u32> {
        let mut headers = FxHashSet::default();
        let mut queue: Vec<u32> = (0..self.files.len() as u32)
            .filter(|f| self.file(*f).lang == Lang::Cpp)
            .collect();
        let mut seen: FxHashSet<u32> = queue.iter().copied().collect();
        while let Some(f) = queue.pop() {
            for i in 0..self.file(f).imports.len() as u32 {
                for place in self.places(f, i) {
                    if let Place::File(target) = *place
                        && seen.insert(target)
                    {
                        if self.file(target).lang == Lang::C {
                            headers.insert(target);
                        }
                        queue.push(target);
                    }
                }
            }
        }
        for (i, f) in self.files.iter().enumerate() {
            let file = i as u32;
            if f.lang != Lang::C || !f.path.ends_with(".h") || headers.contains(&file) {
                continue;
            }
            let mut funcs: FxHashMap<(Option<u32>, Sym), Vec<String>> = FxHashMap::default();
            for def in &f.defs {
                if def.kind != Kind::Function || def.owner.is_some() {
                    continue;
                }
                let shape: Vec<String> = def.params.iter().map(|p| f.type_text(*p)).collect();
                if let Some(prev) = funcs.get(&(def.parent, def.name)) {
                    if *prev != shape {
                        headers.insert(file);
                        break;
                    }
                } else {
                    funcs.insert((def.parent, def.name), shape);
                }
            }
        }
        headers
    }

    /// Intern one scope component at a time, so repeated namespace blocks
    /// share a key without copying qualified paths for each declaration.
    fn index_records(&mut self) {
        let mut paths = FxHashMap::default();
        let mut groups = FxHashMap::default();
        let mut aliases = Vec::new();
        for (file, f) in self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.lang.family() == Lang::C)
        {
            let mut scopes = Vec::new();
            for (i, d) in f.defs.iter().enumerate() {
                let id = DefId {
                    file: file as u32,
                    def: i as u32,
                };
                let outer = d.parent.map_or(Some(0), |p| scopes[p as usize]);
                let record = matches!(d.kind, Kind::Class | Kind::Struct | Kind::Enum);
                let scope = outer
                    .filter(|_| record || d.kind == Kind::Module)
                    .map(|parent| {
                        let priv_file = d.has(flag::PRIVATE).then_some(file);
                        let next = paths.len() + 1;
                        *paths
                            .entry((parent, f.str(d.name), priv_file))
                            .or_insert(next)
                    });
                scopes.push(scope);
                if record && let Some(key) = scope {
                    groups
                        .entry((key, d.kind == Kind::Enum))
                        .or_insert_with(Vec::new)
                        .push(id);
                }
                if d.has(flag::TAG_ALIAS)
                    && let Ty::SelfInst(tag) = f.ty(d.ty)
                {
                    aliases.push((
                        id,
                        DefId {
                            file: id.file,
                            def: *tag,
                        },
                    ));
                }
            }
        }
        for mut group in groups.into_values().filter(|v| v.len() > 1) {
            let mut bodies = group
                .iter()
                .copied()
                .filter(|id| !self.def(*id).has(flag::DECL));
            let primary = bodies.next().unwrap_or(group[0]);
            if bodies.next().is_some() {
                continue;
            }
            for id in &group {
                self.records.insert(*id, primary);
            }
            if let Some(index) = group.iter().position(|id| *id == primary) {
                group.swap(0, index);
            }
            self.record_names.insert(primary, group);
        }
        for (alias, tag) in aliases {
            let tag = self.records.get(&tag).copied().unwrap_or(tag);
            self.records.insert(alias, tag);
            self.record_names
                .entry(tag)
                .or_insert_with(|| vec![tag])
                .push(alias);
        }
    }

    /// Links members such as Go methods to their types.
    fn attach(&self) -> FxHashMap<DefId, Vec<DefId>> {
        let found: Vec<(DefId, DefId)> = (0..self.files.len() as u32)
            .into_par_iter()
            .filter(|f| {
                self.files[*f as usize]
                    .defs
                    .iter()
                    .any(|d| d.owner.is_some())
            })
            .flat_map_iter(|f| {
                let mut eval = crate::eval::Eval::new(self);
                let mut out = Vec::new();
                for (i, def) in self.files[f as usize].defs.iter().enumerate() {
                    let member = DefId {
                        file: f,
                        def: i as u32,
                    };
                    if def.kind != Kind::Test
                        && let Some(owner) = def.owner
                    {
                        let owners = eval.owners(f, owner);
                        out.extend(owners.into_iter().map(|o| (o, member)));
                    }
                }
                out
            })
            .collect();
        let mut attached: FxHashMap<DefId, Vec<DefId>> = FxHashMap::default();
        for (owner, member) in found {
            attached.entry(owner).or_default().push(member);
        }
        attached
    }

    fn implementations(&self) -> FxHashMap<DefId, Vec<(u32, TyId)>> {
        let mut out: FxHashMap<DefId, Vec<(u32, TyId)>> = FxHashMap::default();
        for (i, file) in self.files.iter().enumerate() {
            if file.impls.is_empty() {
                continue;
            }
            let mut eval = crate::eval::Eval::new(self);
            for (ty, interface) in &file.impls {
                for owner in eval.owners(i as u32, *ty) {
                    out.entry(owner).or_default().push((i as u32, *interface));
                }
            }
        }
        out
    }

    /// Resolve ancestry only for classes declaring the requested member.
    /// Out-of-line members can have names absent from their owner's file.
    pub fn implementing_members(&self, parent: DefId, name: &str) -> Vec<DefId> {
        if let Some(all) = self.heirs.get() {
            return all
                .get(&parent)
                .into_iter()
                .flatten()
                .flat_map(|h| self.members_named(*h, name))
                .collect();
        }
        self.files
            .par_iter()
            .enumerate()
            .flat_map_iter(|(file, facts)| {
                let mut out = Vec::new();
                let mut eval = crate::eval::Eval::new(self);
                let local = facts.strings.find(name).is_some();
                for (i, def) in facts.defs.iter().enumerate() {
                    let id = DefId {
                        file: file as u32,
                        def: i as u32,
                    };
                    if (def.bases.is_empty() && !self.extra_bases.contains_key(&id))
                        || (!local && !self.attached.contains_key(&id))
                    {
                        continue;
                    }
                    let members = self.members_named(id, name);
                    if !members.is_empty() && eval.ancestors(id).contains(&parent) {
                        out.extend(members);
                    }
                }
                out
            })
            .collect()
    }

    /// Every class below another one.
    pub fn heirs(&self, class: DefId) -> &[DefId] {
        // No parallel work in here: a thread waiting for the lock could be
        // handed a piece of it and wait forever.
        let all = self.heirs.get_or_init(|| {
            let files = 0..self.files.len() as u32;
            by_parent(files.flat_map(|f| self.parents_in(f)).collect())
        });
        all.get(&class).map_or(&[], Vec::as_slice)
    }

    /// Works out [`Graph::heirs`] on all cores, before a parallel search that
    /// will ask for it.
    pub fn prepare_heirs(&self) {
        if self.heirs.get().is_none() {
            let files = (0..self.files.len() as u32).into_par_iter();
            let pairs = files.flat_map_iter(|f| self.parents_in(f)).collect();
            // Losing a race to another caller leaves an equal value in place.
            let _ = self.heirs.set(by_parent(pairs));
        }
    }

    /// Each class of a file paired with every class above it, parent first.
    fn parents_in(&self, file: u32) -> Vec<(DefId, DefId)> {
        let mut eval = crate::eval::Eval::new(self);
        let mut out = Vec::new();
        for (i, def) in self.file(file).defs.iter().enumerate() {
            let id = DefId {
                file,
                def: i as u32,
            };
            if !def.bases.is_empty() || self.extra_bases.contains_key(&id) {
                out.extend(eval.ancestors(id).into_iter().map(|a| (a, id)));
            }
        }
        out
    }

    /// The type that a member belongs to.
    pub fn holder(&self, id: DefId) -> Option<DefId> {
        let def = self.def(id);
        if def.owner.is_some() {
            return self.holders.get(&id).copied();
        }
        def.parent.map(|def| DefId { file: id.file, def })
    }

    pub fn file(&self, index: u32) -> &FileFacts {
        &self.files[index as usize]
    }

    pub fn def(&self, id: DefId) -> &Def {
        &self.files[id.file as usize].defs[id.def as usize]
    }

    pub fn name(&self, id: DefId) -> &str {
        self.file(id.file).def_name(id.def)
    }

    pub fn file_at(&self, path: &str) -> Option<u32> {
        self.by_path.get(path).copied()
    }

    pub fn dir_at(&self, path: &str) -> Option<u32> {
        self.dir_ids.get(path).copied()
    }

    pub fn package_at(&self, lang: Lang, key: &str) -> Option<u32> {
        self.package_ids.get(&(lang, key.to_string())).copied()
    }

    /// The package a file belongs to, in languages that have them.
    pub fn package_of(&self, file: u32) -> Option<u32> {
        let f = self.file(file);
        match f.lang {
            Lang::Go => {
                self.package_at(Lang::Go, &format!("{}\0{}", parent_dir(&f.path), f.package))
            }
            Lang::Java => self.package_at(Lang::Java, &f.package),
            _ => None,
        }
    }

    /// Bound derived per-file caches separately from the disk page cache.
    /// Rebuilding a slot is safe between MCP requests.
    pub(crate) fn trim_lookups(&mut self) {
        let mut left = 16usize << 20;
        for (file, (scopes, imports)) in self
            .scopes
            .iter_mut()
            .zip(&mut self.import_places)
            .enumerate()
        {
            if let Some(scope) = scopes.get() {
                let cost = scope.capacity() * size_of::<((u32, Sym), Vec<u32>)>()
                    + self.files[file].defs.len() * 16;
                if cost > left {
                    scopes.take();
                } else {
                    left -= cost;
                }
            }
            if let Some(places) = imports.get() {
                let cost = places.capacity() * size_of::<Vec<Place>>()
                    + places
                        .iter()
                        .map(|v| v.capacity() * size_of::<Place>())
                        .sum::<usize>();
                if cost > left {
                    imports.take();
                } else {
                    left -= cost;
                }
            }
        }
    }

    fn scope(&self, file: u32) -> &Scope {
        self.scopes[file as usize].get_or_init(|| {
            let mut scope = Scope::default();
            for (i, def) in self.file(file).defs.iter().enumerate() {
                if def.kind != Kind::Test && def.owner.is_none() {
                    let key = (def.parent.map_or(0, |p| p + 1), def.name);
                    scope.entry(key).or_default().push(i as u32);
                }
            }
            scope
        })
    }

    /// Definitions directly inside `encl - 1`, or at the top for zero.
    pub fn named_in(&self, file: u32, encl: u32, name: &str) -> impl Iterator<Item = DefId> + '_ {
        let sym = self.file(file).strings.find(name);
        sym.and_then(|sym| self.scope(file).get(&(encl, sym)))
            .into_iter()
            .flatten()
            .map(move |def| {
                let id = DefId { file, def: *def };
                self.records.get(&id).copied().unwrap_or(id)
            })
    }

    /// Members of a type, wherever they are written.
    pub fn members_named(&self, class: DefId, name: &str) -> Vec<DefId> {
        let mut out: Vec<DefId> = self.named_in(class.file, class.def + 1, name).collect();
        if let Some(extra) = self.attached.get(&class) {
            out.extend(extra.iter().filter(|m| self.name(**m) == name));
        }
        out
    }

    pub fn members(&self, class: DefId) -> Vec<DefId> {
        let own = self.file(class.file).defs.iter().enumerate();
        let mut out: Vec<DefId> = own
            .filter(|(_, d)| d.parent == Some(class.def) && d.owner.is_none())
            .map(|(i, _)| DefId {
                file: class.file,
                def: i as u32,
            })
            .collect();
        out.extend(self.attached.get(&class).into_iter().flatten());
        out
    }

    /// Whether a definition is reached through a value rather than by scope.
    pub fn is_member(&self, id: DefId) -> bool {
        let def = self.def(id);
        def.owner.is_some()
            || def.parent.is_some_and(|p| {
                let parent = &self.file(id.file).defs[p as usize];
                parent.kind.is_type() || parent.kind.is_value()
            })
    }

    /// Every definition with this exact name in one family of languages.
    pub fn defs_named(&self, name: &str, family: Option<Lang>) -> Vec<DefId> {
        let mut out = Vec::new();
        for (i, file) in self.files.iter().enumerate() {
            if family.is_some_and(|f| f != file.lang.family()) {
                continue;
            }
            let Some(sym) = file.strings.find(name) else {
                continue;
            };
            for (d, def) in file.defs.iter().enumerate() {
                if def.name == sym && def.kind != Kind::Test {
                    out.push(DefId {
                        file: i as u32,
                        def: d as u32,
                    });
                }
            }
        }
        out
    }

    /// Definitions that are one symbol to a reader: overloads, a property and
    /// its setter, a C prototype and its body.
    pub fn same_symbol(&self, id: DefId) -> Vec<DefId> {
        let primary = self.records.get(&id).unwrap_or(&id);
        if let Some(names) = self.record_names.get(primary) {
            return names.clone();
        }
        let def = self.def(id);
        let name = self.name(id);
        let mut out: Vec<DefId> = match self.holder(id) {
            Some(class) => self.members_named(class, name),
            None if def.owner.is_some() => vec![id],
            None => self.named_in(id.file, 0, name).collect(),
        };
        out.extend(self.other_halves(id));
        // Rust lets a module share its name with a function.
        if self.file(id.file).lang == Lang::Rust {
            let is_module = |d: &Def| d.kind == Kind::Module;
            out.retain(|o| is_module(self.def(*o)) == is_module(def));
        }
        if self.file(id.file).lang == Lang::Rust && def.owner.is_some() {
            let is_trait = def.decorated != UNKNOWN;
            let trait_name = is_trait.then(|| self.file(id.file).type_text(def.decorated));
            out.retain(|o| {
                let d = self.def(*o);
                let o_trait = d.decorated != UNKNOWN;
                o_trait == is_trait
                    && (!is_trait
                        || trait_name.as_deref()
                            == Some(self.file(o.file).type_text(d.decorated).as_str()))
            });
        }
        if self.has_overloads(id) {
            out.retain(|o| self.same_overload(*o, id));
        }
        if !out.contains(&id) {
            out.push(id);
        }
        out
    }

    /// The declarations of a C function's body, or the bodies of a declaration.
    pub fn other_halves(&self, id: DefId) -> Vec<DefId> {
        let def = self.def(id);
        let file = self.file(id.file);
        let is_shared = |def: &Def| !def.has(flag::PRIVATE) && def.owner.is_none();
        if file.lang.family() != Lang::C
            || def.kind.is_type()
            || !is_shared(def)
            || self.is_member(id)
        {
            return Vec::new();
        }
        let name = file.qualified(id.def);
        let mut out = self.defs_named(self.name(id), Some(Lang::C));
        out.retain(|other| {
            let d = self.def(*other);
            d.has(flag::DECL) != def.has(flag::DECL)
                && d.kind == def.kind
                && is_shared(d)
                && self.file(other.file).qualified(other.def) == name
                && self.same_overload(id, *other)
        });
        out
    }

    pub(crate) fn is_cpp(&self, file: u32) -> bool {
        self.file(file).lang == Lang::Cpp || self.cpp_headers.contains(&file)
    }

    /// Whether one name can stand for several members here, told apart by what
    /// they take. Java also lets a field share its name with a method.
    fn has_overloads(&self, id: DefId) -> bool {
        self.file(id.file).lang == Lang::Java || self.is_cpp(id.file)
    }

    /// Whether two members of one name are the same one, or one overrides the
    /// other.
    pub fn same_overload(&self, a: DefId, b: DefId) -> bool {
        if a == b || !(self.has_overloads(a) || self.has_overloads(b)) {
            return true;
        }
        let callable = |id| self.def(id).kind.is_callable();
        if callable(a) != callable(b) {
            return false;
        }
        if (self.is_cpp(a.file) || self.is_cpp(b.file))
            && self.def(a).kind != Kind::Method
            && self.file(a.file).qualified(a.def) != self.file(b.file).qualified(b.def)
        {
            return false;
        }
        // Distinct declarations in one overload set may have the same
        // simplified parameter types (for instance T and T*).
        if (callable(a) || self.def(a).kind.is_value())
            && a.file == b.file
            && self.def(a).parent == self.def(b).parent
            && self.def(a).owner == self.def(b).owner
            && self.def(a).has(flag::DECL) == self.def(b).has(flag::DECL)
        {
            return false;
        }
        let shape = |id: DefId| -> Vec<String> {
            let file = self.file(id.file);
            let params = self.def(id).params.iter();
            params.map(|p| file.type_text(*p)).collect()
        };
        shape(a) == shape(b)
    }
}

fn by_parent(pairs: Vec<(DefId, DefId)>) -> FxHashMap<DefId, Vec<DefId>> {
    let mut heirs: FxHashMap<DefId, Vec<DefId>> = FxHashMap::default();
    for (parent, heir) in pairs {
        heirs.entry(parent).or_default().push(heir);
    }
    heirs
}

/// Directories that absolute Python imports start from, nearest the root first.
fn python_roots(files: &[Arc<FileFacts>], by_path: &FxHashMap<String, u32>) -> Vec<String> {
    let mut roots: FxHashSet<&str> = FxHashSet::default();
    for file in files.iter().filter(|f| f.lang == Lang::Python) {
        let mut dir = parent_dir(&file.path);
        while !dir.is_empty() && by_path.contains_key(&format!("{dir}/__init__.py")) {
            dir = parent_dir(dir);
        }
        roots.insert(dir);
    }
    let mut roots: Vec<String> = roots.into_iter().map(String::from).collect();
    roots.sort_by_key(|r| {
        (
            r.matches('/').count() + usize::from(!r.is_empty()),
            r.clone(),
        )
    });
    roots
}
