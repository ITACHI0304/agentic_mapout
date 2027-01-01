//! mapout answers questions about a repository in few tokens.

pub mod facts;
pub mod git;
pub mod graph;
pub mod init;
pub mod lang;
pub mod mcp;
pub mod render;
pub mod secrets;

mod context;
pub use context::Request;
mod edit;
/// Estimated tokens for batched source and supporting examples.
pub const PACK_LIMIT: usize = 2200;
mod eval;
mod find;
mod impact;
mod links;
mod map;
mod mentions;
mod modules;
pub mod nav;
mod proof;
mod query;
mod session;
mod store;
mod surface;
mod tables;
mod walk;

use anyhow::{Context, Result, bail};
use facts::FileFacts;
pub use find::FindOptions;
use graph::{DefId, Edge, Graph};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
pub use store::RefreshStats;

/// Answers questions about one project folder.
pub struct Engine {
    root: PathBuf,
    graph: Graph,
    load_on_refresh: bool,
    reopen_after_call: bool,
    listing: walk::Listing,
    ranks: OnceLock<map::Ranks>,
    matches: std::sync::Mutex<context::Cache>,
    /// A file no longer had its indexed content while an answer was made.
    changed: AtomicBool,
    /// Folder that paths may also be relative to, itself relative to the root.
    folder: String,
}

/// Most tokens in an answer unless the caller asks for another limit.
pub const MAP_LIMIT: usize = 1200;
pub const IMPACT_LIMIT: usize = 800;
pub const SURFACE_LIMIT: usize = 800;

/// Skipped files that are searched for a name before saying it has no uses.
const SEARCHED: usize = 200;

impl Engine {
    pub fn open(root: &Path) -> Result<Engine> {
        Self::open_inner(root, false)
    }

    /// For single-command clients whose first operation is a query. The first
    /// refresh reads the index and lists the working tree concurrently.
    pub fn for_command(root: &Path) -> Result<Engine> {
        Self::open_inner(root, true)
    }

    fn open_inner(root: &Path, load_on_refresh: bool) -> Result<Engine> {
        let root = root
            .canonicalize()
            .with_context(|| format!("no such folder: {}", root.display()))?;
        let files = if load_on_refresh {
            Vec::new()
        } else {
            store::load(&root)
        };
        Ok(Engine {
            root,
            graph: Graph::new(files),
            load_on_refresh,
            reopen_after_call: false,
            listing: walk::Listing::default(),
            ranks: OnceLock::new(),
            matches: Default::default(),
            changed: AtomicBool::new(false),
            folder: String::new(),
        })
    }

    /// Lets paths be relative to a folder of the project as well. One that
    /// also exists from the root means that.
    pub fn set_folder(&mut self, folder: &Path) {
        let folder = folder.canonicalize().ok();
        let inside = folder.and_then(|f| {
            f.strip_prefix(&self.root)
                .ok()?
                .to_str()
                .map(normalize_path)
        });
        self.folder = inside.unwrap_or_default();
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Brings the index up to date with the files. Every query does this first.
    pub fn refresh(&mut self) -> Result<RefreshStats> {
        self.refresh_for(false)
    }

    fn refresh_for(&mut self, ranking: bool) -> Result<RefreshStats> {
        let initial = self.load_on_refresh;
        let loaded;
        let previous = if initial {
            let (files, listing) = rayon::join(
                || store::load_for(&self.root, ranking),
                || walk::list(&self.root),
            );
            self.listing = listing?;
            loaded = files;
            &loaded
        } else {
            self.listing = walk::list(&self.root)?;
            &self.graph.files
        };
        let (files, stats, dirty) = store::refresh(previous, &self.listing);
        if dirty {
            // An index that cannot be saved only costs time on the next run.
            if store::save(&self.root, &files).is_ok() {
                // A cold parse or rewrite can retain expanded files or old file
                // handles. Reopen a large snapshot once on the next MCP call.
                self.reopen_after_call = files.len() > 512;
            }
        }
        if initial || stats.parsed > 0 || stats.removed > 0 {
            self.load_on_refresh = false;
            self.graph = Graph::new(files);
            self.ranks = OnceLock::new();
        } else {
            self.graph.files = files;
        }
        Ok(stats)
    }

    pub fn files(&self) -> &[Arc<FileFacts>] {
        &self.graph.files
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// The most important files and symbols, or an outline of one file.
    pub fn map(&mut self, path: Option<&str>, limit: usize) -> Result<String> {
        self.settled_for(path.is_none(), |engine| map::map(engine, path, limit))
    }

    /// Where symbols are and what uses them. Names may be separated by spaces
    /// or commas.
    pub fn find(&mut self, names: &str, options: FindOptions) -> Result<String> {
        self.find_all(&[names.to_string()], options)
    }

    pub fn find_all(&mut self, names: &[String], options: FindOptions) -> Result<String> {
        self.settled(|engine| find::find(engine, names, options))
    }

    /// Source blocks and a few related locations for an edit.
    pub fn find_edit(&mut self, names: &[String], limit: usize) -> Result<String> {
        self.find_edit_matching(names, None, limit)
    }

    /// Optionally filter the non-test call lines by literal text.
    pub fn find_edit_matching(
        &mut self,
        names: &[String],
        needle: Option<&str>,
        limit: usize,
    ) -> Result<String> {
        self.settled(|engine| edit::find_edit(engine, names, needle, limit, edit::Mode::Edit, None))
            .map(render::Page::finish)
    }

    /// Source with a bounded sample of imports and test context.
    pub fn find_pack(&mut self, names: &[String], limit: usize) -> Result<String> {
        self.settled(|engine| edit::find_edit(engine, names, None, limit, edit::Mode::Pack, None))
            .map(render::Page::finish)
    }

    /// Return only source lines not yet delivered for this session and file version.
    pub fn find_session(
        &mut self,
        names: &[String],
        session: &str,
        limit: usize,
    ) -> Result<String> {
        session::find(self, names, session, limit, false, None)
    }

    /// Include packed edit context and share delivered definitions with session reads.
    pub fn find_pack_session(
        &mut self,
        names: &[String],
        session: &str,
        limit: usize,
    ) -> Result<String> {
        session::find(self, names, session, limit, true, None)
    }

    /// Set or reuse a cumulative output budget across serial session reads.
    pub fn find_with_brake(
        &mut self,
        names: &[String],
        session: &str,
        limit: usize,
        pack: bool,
        brake: Option<u32>,
    ) -> Result<String> {
        session::find(self, names, session, limit, pack, brake)
    }

    /// The same for scripts: an object for one name, a list for several.
    pub fn find_json(&mut self, names: &[String]) -> Result<Value> {
        self.settled(|engine| find::find_json(engine, names))
    }

    fn discard_graph(&mut self) {
        self.graph = Graph::new(Vec::new());
        self.ranks = OnceLock::new();
        self.reopen_after_call = false;
    }

    /// Answers from one state of the files, starting over if they change.
    fn settled<T>(&mut self, answer: impl Fn(&Engine) -> Result<T>) -> Result<T> {
        self.settled_for(false, answer)
    }

    fn settled_for<T>(
        &mut self,
        ranking: bool,
        answer: impl Fn(&Engine) -> Result<T>,
    ) -> Result<T> {
        for _ in 0..3 {
            self.refresh_for(ranking)?;
            self.changed = AtomicBool::new(false);
            let result = answer(self);
            if store::damaged(self.files()) {
                // Never return partial links from a failed disk read. Reparse
                // the tree without consulting the suspect cache.
                self.discard_graph();
                self.load_on_refresh = false;
                continue;
            }
            if !self.changed.load(Ordering::Relaxed) {
                return result;
            }
        }
        // Files that change this fast are left out of the answer.
        self.refresh_for(ranking)?;
        let result = answer(self);
        if store::damaged(self.files()) {
            bail!("index changed during query, retry")
        }
        result
    }

    /// What symbols reach, or without a name, what git says has changed. Names
    /// may be separated by spaces or commas.
    pub fn impact(
        &mut self,
        name: Option<&str>,
        base: Option<&str>,
        limit: usize,
    ) -> Result<String> {
        match name {
            Some(name) => self.impact_all(&[name.to_string()], limit),
            None => self.settled(|engine| impact::of_changes(engine, base, limit)),
        }
    }

    pub fn impact_all(&mut self, names: &[String], limit: usize) -> Result<String> {
        self.settled(|engine| impact::of_symbols(engine, names, limit))
    }

    /// Ports, routes and names of environment variables.
    pub fn surface(&mut self, limit: usize) -> Result<String> {
        self.settled(|engine| surface::surface(engine, limit))
    }

    /// Answers MCP requests on stdin until it closes.
    pub fn serve(&mut self) -> Result<()> {
        mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), self)
    }

    fn answer(&mut self, tool: &str, args: &Map<String, Value>) -> Result<String> {
        let text = |key: &str| args.get(key).and_then(Value::as_str);
        let is_set = |key: &str| args.get(key).and_then(Value::as_bool) == Some(true);
        let budget = args.get("budget").and_then(Value::as_u64);
        let budget = |default: usize| budget.map_or(default, |b| b.try_into().unwrap_or(default));
        match tool {
            "map" => self.query(
                Request::Map(text("path")),
                text("session"),
                budget(MAP_LIMIT),
                None,
            ),
            "find" => {
                if let Some(mode) = text("mode") {
                    if ["nav", "body", "pack", "guesses"].into_iter().any(is_set)
                        || text("lines").is_some()
                    {
                        bail!("mode excludes nav, lines, body, pack and guesses")
                    }
                    let name = text("name").unwrap_or_default();
                    let (request, default) = match mode {
                        "context" => (Request::Context(name), PACK_LIMIT),
                        "local" => (Request::Local(name), PACK_LIMIT),
                        "hybrid" => (Request::Hybrid(name), 1000),
                        _ => bail!("mode must be context, local or hybrid"),
                    };
                    return self.query(
                        request,
                        text("session"),
                        budget(default),
                        args.get("brake").and_then(Value::as_u64).map(|n| n as u32),
                    );
                }
                if is_set("nav") || text("lines").is_some() {
                    if is_set("pack")
                        || is_set("guesses")
                        || text("session").is_some()
                        || (is_set("body") && text("lines").is_some())
                    {
                        bail!("nav excludes pack, guesses and session. Choose body or lines");
                    }
                    let names = text("name")
                        .unwrap_or("")
                        .split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect::<Vec<_>>();
                    return nav::find(
                        &self.root,
                        &names,
                        is_set("body"),
                        text("lines"),
                        budget(800),
                    );
                }
                if let Some(session) = text("session") {
                    if is_set("body") || is_set("guesses") {
                        bail!("session cannot be combined with body or guesses");
                    }
                    return session::find(
                        self,
                        &[text("name").unwrap_or("").to_owned()],
                        session,
                        budget(PACK_LIMIT),
                        is_set("pack"),
                        args.get("brake").and_then(Value::as_u64).map(|n| n as u32),
                    );
                }
                if is_set("pack") {
                    if is_set("body") || is_set("guesses") {
                        bail!("pack cannot be combined with body or guesses");
                    }
                    return self
                        .find_pack(&[text("name").unwrap_or("").to_owned()], budget(PACK_LIMIT));
                }
                let body = is_set("body");
                let options = FindOptions {
                    body,
                    guesses: is_set("guesses"),
                    limit: budget(FindOptions::default_limit(body)),
                };
                self.find(text("name").unwrap_or(""), options)
            }
            "impact" => self.query(
                Request::Impact(
                    &text("name")
                        .map(str::to_owned)
                        .into_iter()
                        .collect::<Vec<_>>(),
                    text("base"),
                ),
                text("session"),
                budget(IMPACT_LIMIT),
                None,
            ),
            "surface" => self.query(
                Request::Surface,
                text("session"),
                budget(SURFACE_LIMIT),
                None,
            ),
            _ => bail!("unknown tool {tool}"),
        }
    }

    fn ranks(&self) -> &map::Ranks {
        self.ranks.get_or_init(|| map::rank(&self.graph))
    }

    /// A path as the index has it, from one that may be absolute.
    fn relative(&self, path: &str) -> String {
        let root = self.root.to_string_lossy();
        // On Unix a backslash can be part of a real file name.
        if cfg!(unix) && path.contains('\\') {
            let literal = strip_root(&root, path);
            if self.graph.file_at(literal).is_some() || self.graph.dir_at(literal).is_some() {
                return literal.to_string();
            }
        }
        let relative = relative_to(&root, path);
        if self.folder.is_empty() || self.is_known(&relative) {
            return relative;
        }
        let inner = modules::join(&self.folder, &relative);
        inner.filter(|p| self.is_known(p)).unwrap_or(relative)
    }

    /// Whether a path is an indexed file or a folder of some.
    fn is_known(&self, path: &str) -> bool {
        let is_in = |file: &str| file.strip_prefix(path).is_some_and(|r| r.starts_with('/'));
        self.graph.file_at(path).is_some() || self.graph.files.iter().any(|f| is_in(&f.path))
    }

    /// Current text of a file in the project.
    fn source(&self, path: &str) -> Result<String> {
        let text = store::read_text(&self.root, path);
        text.with_context(|| format!("cannot read {path}"))
    }

    /// Text of an indexed file, matching the lines in the index.
    fn current(&self, file: u32) -> Option<String> {
        let text = store::read_indexed(&self.root, self.graph.file(file));
        if text.is_none() {
            self.changed.store(true, Ordering::Relaxed);
        }
        text
    }

    /// Says which files that were not indexed contain a name, if any do.
    fn skipped_mentioning(&self, name: &str) -> Option<String> {
        if let Some(note) = self.listing.closed_note() {
            return Some(note);
        }
        let skipped = self.graph.files.iter().filter(|f| f.skipped.is_some());
        let found: Vec<String> = skipped
            .take(SEARCHED)
            .filter(|f| match self.source(&f.path) {
                Ok(text) => text.contains(name),
                Err(_) if f.skipped == Some(facts::Skip::TooLarge) => {
                    store::large_file_contains(&self.root, &f.path, name)
                }
                Err(_) => true,
            })
            .map(|f| {
                let reason = f.skipped.map_or("", facts::Skip::label);
                format!("{} ({reason})", render::shown(&f.path))
            })
            .take(3)
            .collect();
        (!found.is_empty()).then(|| format!("not indexed: {}", found.join(", ")))
    }

    /// The definition that a line names, or has in its decorators or signature.
    pub fn definition_at(&self, path: &str, line: u32) -> Option<DefId> {
        let id = self.definition_around(path, line)?;
        let def = self.graph.def(id);
        (def.line == line || (def.start_line..=def.sig_end_line).contains(&line)).then_some(id)
    }

    /// The definition named on a line, else the innermost one around it.
    pub fn definition_around(&self, path: &str, line: u32) -> Option<DefId> {
        let file = self
            .graph
            .file_at(path)
            .or_else(|| self.graph.file_at(&self.relative(path)))?;
        let facts = self.graph.file(file);
        let around = facts.defs.iter().enumerate().filter(|(_, d)| {
            let is_here = d.line == line || (d.start_line..=d.end_line).contains(&line);
            is_here && !facts.str(d.name).is_empty()
        });
        let best = around.min_by_key(|(i, d)| match d.line == line {
            true => (0, *i as u32),
            false => (1 + d.end_line - d.start_line, *i as u32),
        });
        best.map(|(i, _)| DefId {
            file,
            def: i as u32,
        })
    }

    /// Every use of the definition at `path:line`.
    pub fn references(&mut self, path: &str, line: u32) -> Result<Vec<Edge>> {
        self.settled(|engine| {
            let id = engine
                .definition_at(path, line)
                .with_context(|| format!("no definition at {path}:{line}"))?;
            Ok(links::references(
                &engine.graph,
                &engine.graph.same_symbol(id),
            ))
        })
    }
}

impl mcp::Tools for Engine {
    fn call(&mut self, name: &str, args: &Map<String, Value>) -> Result<String> {
        let result = self.answer(name, args);
        if self.reopen_after_call {
            self.discard_graph();
            self.load_on_refresh = true;
        } else {
            store::trim(&mut self.graph.files, 32 << 20);
            self.graph.trim_lookups();
        }
        match result {
            Ok(text) => Ok(render::emit(&text)),
            Err(error) => bail!(render::emit(&format!("{error:#}"))),
        }
    }
}

/// Strips Windows verbatim prefixes and normalises separators to `/`.
fn normalize_path(path: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!("//{rest}"))
        .unwrap_or_else(|| path.strip_prefix(r"\\?\").unwrap_or(path).to_string());
    path.replace('\\', "/")
}

fn relative_to(root: &str, path: &str) -> String {
    if !root.contains('\\') && !path.contains('\\') {
        return strip_root(root, path).to_string();
    }
    strip_root(&normalize_path(root), &normalize_path(path)).to_string()
}

fn strip_root<'a>(root: &str, path: &'a str) -> &'a str {
    let root = root.trim_end_matches('/');
    let inner = path
        .strip_prefix(root)
        .filter(|p| p.is_empty() || p.starts_with('/'));
    let path = inner.map_or(path, |p| p.trim_start_matches('/'));
    let path = path.trim_start_matches("./").trim_end_matches('/');
    if path == "." { "" } else { path }
}

#[cfg(test)]
mod tests {
    use super::relative_to;

    #[test]
    fn windows_prefixes_and_separators_are_normalised() {
        let root = r"\\?\C:\Users\dev\repo";
        assert_eq!(
            relative_to(root, r"C:\Users\dev\repo\src\store.py"),
            "src/store.py"
        );
        assert_eq!(
            relative_to(root, r"\\?\C:\Users\dev\repo\src\store.py"),
            "src/store.py"
        );
        assert_eq!(relative_to(root, r"src\store.py"), "src/store.py");
        assert_eq!(relative_to(root, r".\src\store.py"), "src/store.py");
        assert_eq!(
            relative_to(r"\\?\UNC\srv\share\repo", r"\\srv\share\repo\src\a.py"),
            "src/a.py"
        );
        assert_eq!(relative_to("/tmp/repo", "/tmp/repo/src/a.py"), "src/a.py");
    }
}
