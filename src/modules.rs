//! Finds the files that an import statement refers to.

use crate::facts::*;
use crate::graph::{Graph, Place, parent_dir};

const JS_EXTENSIONS: &[&str] = &[
    ".ts", ".tsx", ".mts", ".cts", ".d.ts", ".js", ".jsx", ".mjs", ".cjs",
];

/// Joins a relative path onto a directory. `None` when it leaves the root.
pub(crate) fn join(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

pub(crate) fn within(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// `dir` and every directory above it, ending with the root.
pub(crate) fn ancestors(dir: &str) -> impl Iterator<Item = &str> {
    let mut next = Some(dir);
    std::iter::from_fn(move || {
        let dir = next?;
        next = (!dir.is_empty()).then(|| parent_dir(dir));
        Some(dir)
    })
}

impl Graph {
    /// Where import `index` of a file leads. Empty when it is not in the repo.
    pub fn places(&self, file: u32, index: u32) -> &[Place] {
        let all = self.import_places[file as usize].get_or_init(|| {
            let facts = self.file(file);
            facts
                .imports
                .iter()
                .map(|import| self.locate(facts, import))
                .collect()
        });
        all.get(index as usize).map_or(&[], Vec::as_slice)
    }

    fn locate(&self, file: &FileFacts, import: &Import) -> Vec<Place> {
        let module = file.str(import.module);
        match file.lang {
            Lang::Python => self.python_module(&file.path, module, import.level),
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx => self.js_module(&file.path, module),
            Lang::Go => self.go_package(module),
            Lang::Java => self.package_at(Lang::Java, module).map(Place::Package),
            Lang::C | Lang::Cpp => return self.include(&file.path, module),
            Lang::Rust | Lang::Config => None,
        }
        .into_iter()
        .collect()
    }

    pub fn python_module(&self, from: &str, module: &str, level: u8) -> Option<Place> {
        let own_dir = parent_dir(from);
        let path = module.replace('.', "/");
        if level > 0 {
            let mut dir = own_dir;
            for _ in 1..level {
                if dir.is_empty() {
                    return None;
                }
                dir = parent_dir(dir);
            }
            return self.python_at(&within(dir, &path));
        }
        // Scripts see their neighbours; modules inside a package do not.
        let in_package = self.file_at(&within(own_dir, "__init__.py")).is_some();
        let near = ancestors(own_dir).skip(usize::from(in_package));
        let mut namespace = None;
        for root in near.chain(self.python_roots.iter().map(String::as_str)) {
            match self.python_at(&within(root, &path)) {
                // A bare directory is only a package if nothing better exists.
                Some(Place::Dir(dir)) => namespace = namespace.or(Some(Place::Dir(dir))),
                Some(place) => return Some(place),
                None => {}
            }
        }
        namespace
    }

    pub fn python_at(&self, path: &str) -> Option<Place> {
        let path = path.trim_end_matches('/');
        [".py", "/__init__.py", ".pyi", "/__init__.pyi"]
            .iter()
            .find_map(|end| self.file_at(&format!("{path}{end}")))
            .map(Place::File)
            .or_else(|| self.dir_at(path).map(Place::Dir))
    }

    fn js_module(&self, from: &str, module: &str) -> Option<Place> {
        let dir = parent_dir(from);
        if module.starts_with('.') {
            return self.js_at(&join(dir, module)?);
        }
        self.js_alias(dir, module)
            .or_else(|| self.js_workspace(module))
    }

    /// A module path with its extension or `index` file left out.
    fn js_at(&self, path: &str) -> Option<Place> {
        if let Some(file) = self.file_at(path) {
            return Some(Place::File(file));
        }
        // Compiled names are written in imports, sources are what exists.
        for (written, sources) in [
            (".js", [".ts", ".tsx", ".d.ts"].as_slice()),
            (".jsx", &[".tsx"]),
            (".mjs", &[".mts"]),
            (".cjs", &[".cts"]),
        ] {
            if let Some(stem) = path.strip_suffix(written)
                && let Some(file) = sources
                    .iter()
                    .find_map(|s| self.file_at(&format!("{stem}{s}")))
            {
                return Some(Place::File(file));
            }
        }
        JS_EXTENSIONS
            .iter()
            .find_map(|ext| self.file_at(&format!("{path}{ext}")))
            .or_else(|| {
                JS_EXTENSIONS
                    .iter()
                    .find_map(|ext| self.file_at(&within(path, &format!("index{ext}"))))
            })
            .map(Place::File)
    }

    /// Path aliases and base directories from the nearest tsconfig.
    fn js_alias(&self, dir: &str, module: &str) -> Option<Place> {
        for dir in ancestors(dir) {
            for name in ["tsconfig.json", "jsconfig.json"] {
                let Some(config) = self.file_at(&within(dir, name)) else {
                    continue;
                };
                if let Some(place) =
                    self.js_alias_in(config, module, 0, &mut rustc_hash::FxHashSet::default())
                {
                    return Some(place);
                }
            }
        }
        None
    }

    fn js_alias_in(
        &self,
        config: u32,
        module: &str,
        depth: u8,
        seen: &mut rustc_hash::FxHashSet<u32>,
    ) -> Option<Place> {
        if !seen.insert(config) {
            return None;
        }
        let facts = self.file(config);
        let Config::TsConfig {
            extends,
            base_url,
            paths,
        } = &facts.config
        else {
            return None;
        };
        let dir = parent_dir(&facts.path);
        let base = match base_url {
            Some(url) => join(dir, url)?,
            None => dir.to_string(),
        };
        for (pattern, targets) in paths {
            let matched = match pattern.split_once('*') {
                Some((head, tail)) => module
                    .strip_prefix(head)
                    .and_then(|rest| rest.strip_suffix(tail)),
                None => (pattern == module).then_some(""),
            };
            let Some(matched) = matched else { continue };
            for target in targets {
                let path = join(&base, &target.replacen('*', matched, 1));
                if let Some(place) = path.and_then(|p| self.js_at(&p)) {
                    return Some(place);
                }
            }
        }
        if base_url.is_some()
            && let Some(place) = join(&base, module).and_then(|p| self.js_at(&p))
        {
            return Some(place);
        }
        if depth > 5 {
            return None;
        }
        extends.iter().find_map(|parent| {
            let path = join(dir, parent)?;
            let parent = self
                .file_at(&path)
                .or_else(|| self.file_at(&format!("{path}.json")))?;
            self.js_alias_in(parent, module, depth + 1, seen)
        })
    }

    /// Another package of the same repository, by its published name.
    fn js_workspace(&self, module: &str) -> Option<Place> {
        self.configs.iter().find_map(|c| {
            let facts = self.file(*c);
            let Config::Npm { name, entry } = &facts.config else {
                return None;
            };
            let rest = module.strip_prefix(name.as_str())?;
            let dir = parent_dir(&facts.path);
            if let Some(sub) = rest.strip_prefix('/') {
                return self
                    .js_at(&within(dir, sub))
                    .or_else(|| self.js_at(&within(dir, &format!("src/{sub}"))));
            }
            if !rest.is_empty() {
                return None;
            }
            entry
                .iter()
                .find_map(|e| self.js_entry(dir, e))
                .or_else(|| self.js_at(&within(dir, "src/index")))
                .or_else(|| self.js_at(&within(dir, "index")))
        })
    }

    /// The source behind a package entry point, which is often a build output.
    fn js_entry(&self, dir: &str, entry: &str) -> Option<Place> {
        let path = join("", entry)?;
        if let Some(place) = self.js_at(&within(dir, &path)) {
            return Some(place);
        }
        let (_, rest) = path.split_once('/')?;
        let stem = JS_EXTENSIONS
            .iter()
            .find_map(|ext| rest.strip_suffix(ext))
            .unwrap_or(rest);
        self.js_at(&within(dir, &format!("src/{stem}")))
    }

    fn go_package(&self, path: &str) -> Option<Place> {
        let mut best: Option<(usize, String)> = None;
        for c in &self.configs {
            let facts = self.file(*c);
            let Config::GoMod { module } = &facts.config else {
                continue;
            };
            let Some(rest) = path.strip_prefix(module.as_str()) else {
                continue;
            };
            if !(rest.is_empty() || rest.starts_with('/')) {
                continue;
            }
            if best.as_ref().is_none_or(|(len, _)| *len < module.len()) {
                let dir = join(parent_dir(&facts.path), rest)?;
                best = Some((module.len(), dir));
            }
        }
        let (_, dir) = best?;
        self.package_at(Lang::Go, &dir).map(Place::Package)
    }

    /// A header: beside the file first, then anywhere it is unambiguous.
    fn include(&self, from: &str, header: &str) -> Vec<Place> {
        let near = ancestors(parent_dir(from)).flat_map(|dir| {
            [dir.to_string(), within(dir, "include"), within(dir, "src")]
                .into_iter()
                .filter_map(|d| join(&d, header))
        });
        for path in near {
            if let Some(file) = self.file_at(&path) {
                return vec![Place::File(file)];
            }
        }
        let tail = format!("/{}", header.trim_start_matches("./"));
        let mut matches = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.lang.family() == Lang::C && f.path.ends_with(&tail));
        match (matches.next(), matches.next()) {
            (Some((file, _)), None) => vec![Place::File(file as u32)],
            _ => Vec::new(),
        }
    }

    // --- Rust ---

    /// File holding the crate root for a file: `lib.rs`, `main.rs` or a target
    /// of its own such as `tests/x.rs`.
    pub fn crate_root(&self, file: u32) -> u32 {
        let path = &self.file(file).path;
        for dir in ancestors(parent_dir(path)) {
            let Some(manifest) = self.file_at(&within(dir, "Cargo.toml")) else {
                continue;
            };
            let inside = path[dir.len()..].trim_start_matches('/');
            let mut parts = inside.split('/');
            let (first, second, third) = (parts.next(), parts.next(), parts.next());
            match (first, second, third) {
                (Some("tests" | "examples" | "benches"), Some(_), None) => return file,
                (Some("tests" | "examples" | "benches"), Some(sub), _) => {
                    let main = within(dir, &format!("{}/{sub}/main.rs", first.unwrap_or("")));
                    if let Some(root) = self.file_at(&main) {
                        return root;
                    }
                    // Follow `mod` files up; a helper that several targets
                    // share ends at itself.
                    return self.module_root(file);
                }
                (Some("src"), Some("bin"), Some(name)) => {
                    let main = within(dir, &format!("src/bin/{name}/main.rs"));
                    return self.file_at(&main).unwrap_or(file);
                }
                (Some("src"), Some("main.rs"), None) | (Some("build.rs"), None, None) => {
                    return file;
                }
                _ => {}
            }
            let root = self.module_root(file);
            if root != file && self.is_crate_root_file(root) {
                return root;
            }
            if let Some(root) = self.library_of(manifest) {
                return root;
            }
            return self.file_at(&within(dir, "src/main.rs")).unwrap_or(file);
        }
        self.module_root(file)
    }

    fn is_crate_root_file(&self, file: u32) -> bool {
        let path = &self.file(file).path;
        if matches!(path.rsplit('/').next(), Some("lib.rs" | "main.rs")) {
            return true;
        }
        for dir in ancestors(parent_dir(path)) {
            let Some(manifest) = self.file_at(&within(dir, "Cargo.toml")) else {
                continue;
            };
            if self.library_of(manifest) == Some(file) {
                return true;
            }
            let inside = path[dir.len()..].trim_start_matches('/');
            let mut parts = inside.split('/');
            return match (parts.next(), parts.next(), parts.next()) {
                (Some("tests" | "examples" | "benches"), Some(_), None)
                | (Some("build.rs"), None, None) => true,
                (Some("src"), Some("bin"), Some(name)) => {
                    name.ends_with(".rs") || inside == format!("src/bin/{name}/main.rs")
                }
                _ => false,
            };
        }
        false
    }

    fn module_root(&self, mut file: u32) -> u32 {
        let mut seen = rustc_hash::FxHashSet::from_iter([file]);
        for _ in 0..400 {
            let Some(parent) = self.rust_parent(file) else {
                break;
            };
            if !seen.insert(parent) {
                break;
            }
            file = parent;
        }
        file
    }

    /// File of a `mod name;` declaration, or `None` when the module is inline.
    pub(crate) fn rust_module_file(&self, file: u32, def: u32) -> Option<u32> {
        let facts = self.file(file);
        let d = facts.defs.get(def as usize)?;
        if d.kind != Kind::Module || !d.has(flag::DECL) || facts.lang != Lang::Rust {
            return None;
        }
        let mut outer = Vec::new();
        let mut parent = d.parent;
        while let Some(p) = parent {
            outer.push(facts.def_name(p));
            parent = facts.defs.get(p as usize)?.parent;
        }
        outer.reverse();
        if let Ty::ModulePath(sym) = facts.ty(d.ty) {
            return self.rust_path(file, &outer, facts.str(*sym));
        }
        self.rust_submodule(file, &outer, facts.def_name(def))
    }

    fn declares_rust_module(&self, cand: u32, target: u32) -> bool {
        let facts = self.file(cand);
        if facts.lang != Lang::Rust {
            return false;
        }
        facts.defs.iter().enumerate().any(|(i, d)| {
            d.kind == Kind::Module
                && d.has(flag::DECL)
                && self.rust_module_file(cand, i as u32) == Some(target)
        })
    }

    fn library_of(&self, manifest: u32) -> Option<u32> {
        let facts = self.file(manifest);
        let Config::Cargo { lib, .. } = &facts.config else {
            return None;
        };
        let path = lib.as_deref().unwrap_or("src/lib.rs");
        self.file_at(&join(parent_dir(&facts.path), path)?)
    }

    /// Another crate of the workspace, by the name code uses for it.
    pub fn sibling_crate(&self, from: u32, name: &str) -> Option<u32> {
        let own = ancestors(parent_dir(&self.file(from).path))
            .find_map(|dir| self.file_at(&within(dir, "Cargo.toml")))
            .map(|c| &self.file(c).config);
        let renamed = match own {
            Some(Config::Cargo { deps, .. }) => deps
                .iter()
                .find(|(alias, _)| alias == name)
                .map(|(_, package)| package.as_str()),
            _ => None,
        };
        let wanted = renamed.unwrap_or(name);
        self.configs
            .iter()
            .find_map(|c| match &self.file(*c).config {
                Config::Cargo { name, .. } if name == wanted => self.library_of(*c),
                _ => None,
            })
    }

    /// Root files of the crates here with this name, libraries before programs.
    pub fn crates_named(&self, name: &str) -> Vec<u32> {
        let named = self.configs.iter().filter(
            |c| matches!(&self.file(**c).config, Config::Cargo { name: own, .. } if own == name),
        );
        let roots = |c: &u32| {
            let main = within(parent_dir(&self.file(*c).path), "src/main.rs");
            [self.library_of(*c), self.file_at(&main)]
        };
        named.flat_map(roots).flatten().collect()
    }

    /// File of the module declared by `mod name;` in `file`, below the inline
    /// modules in `outer`.
    pub fn rust_submodule(&self, file: u32, outer: &[&str], name: &str) -> Option<u32> {
        let path = &self.file(file).path;
        let dir = parent_dir(path);
        let stem = path[dir.len()..].trim_start_matches('/');
        let stem = stem.strip_suffix(".rs").unwrap_or(stem);
        let is_root = matches!(stem, "mod" | "lib" | "main") || self.is_crate_root_file(file);
        let mut base = if is_root {
            dir.to_string()
        } else {
            within(dir, stem)
        };
        for part in outer {
            base = within(&base, part);
        }
        self.file_at(&within(&base, &format!("{name}.rs")))
            .or_else(|| self.file_at(&within(&base, &format!("{name}/mod.rs"))))
    }

    pub(crate) fn rust_descendant(&self, mut origin: (u32, u32), ancestor: (u32, u32)) -> bool {
        for _ in 0..400 {
            if origin == ancestor {
                return true;
            }
            if let Some(def) = origin.1.checked_sub(1) {
                origin.1 = self.file(origin.0).defs[def as usize]
                    .parent
                    .map_or(0, |p| p + 1);
            } else if let Some(parent) = self.rust_parent(origin.0) {
                origin = (parent, 0);
            } else {
                break;
            }
        }
        false
    }

    pub(crate) fn rust_path(&self, file: u32, outer: &[&str], path: &str) -> Option<u32> {
        let mut base = parent_dir(&self.file(file).path).to_string();
        for part in outer {
            base = within(&base, part);
        }
        self.file_at(&join(&base, path)?)
    }

    /// File that declares the module held in `file`.
    pub fn rust_parent(&self, file: u32) -> Option<u32> {
        if self.is_crate_root_file(file) {
            return None;
        }
        let path = &self.file(file).path;
        let dir = parent_dir(path);
        let dir = if path.ends_with("/mod.rs") {
            parent_dir(dir)
        } else {
            dir
        };
        let mut candidates: Vec<u32> = [
            within(dir, "mod.rs"),
            format!("{dir}.rs"),
            within(dir, "lib.rs"),
            within(dir, "main.rs"),
        ]
        .iter()
        .filter(|p| *p != path)
        .filter_map(|p| self.file_at(p))
        .collect();
        if let Some(manifest) = ancestors(dir).find_map(|d| self.file_at(&within(d, "Cargo.toml")))
            && let Some(lib) = self.library_of(manifest)
            && lib != file
            && parent_dir(&self.file(lib).path) == dir
            && !candidates.contains(&lib)
        {
            candidates.push(lib);
        }
        let mut declarers = candidates
            .iter()
            .copied()
            .filter(|c| self.declares_rust_module(*c, file));
        match (declarers.next(), declarers.next()) {
            (Some(only), None) => Some(only),
            (Some(_), Some(_)) => None,
            (None, _) => candidates.into_iter().next(),
        }
    }
}
