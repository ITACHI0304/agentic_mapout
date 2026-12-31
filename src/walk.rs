//! Lists the files of a project that are worth reading.

use crate::facts::{Lang, Stamp};
use crate::lang::language_of;
use crate::render::shown;
use crate::secrets::{is_blocked_path, is_env_file};
use anyhow::{Context, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{DirEntry, WalkBuilder, WalkState};
use rustc_hash::{FxHashMap, FxHashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Installed or built by tools, and so not part of the project's own code.
const SKIPPED_DIRS: &[&str] = &[
    "node_modules",
    "bower_components",
    "__pycache__",
    "site-packages",
    ".git",
    ".hg",
    ".svn",
    ".mapout",
    ".venv",
    ".tox",
    ".nox",
    ".cache",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".turbo",
    ".yarn",
    ".pnpm-store",
    ".gradle",
    ".terraform",
    ".claude",
    ".codex",
    ".cursor",
    ".gemini",
    ".agents",
];

pub struct Entry {
    /// Relative to the root, with forward slashes.
    pub path: String,
    pub file: PathBuf,
    pub lang: Lang,
    pub stamp: Stamp,
}

#[derive(Default)]
pub struct Listing {
    pub root: PathBuf,
    pub files: Vec<Entry>,
    /// Container files, which are read only when asked about.
    pub containers: Vec<String>,
    /// Files of environment variables, of which only the names are read.
    pub env_files: Vec<String>,
    /// Directories that hold at least one listed file.
    pub dirs: Vec<PathBuf>,
    /// Folders left out because some of their ignore rules cannot be applied.
    pub closed: Vec<String>,
}

impl Listing {
    /// Says which folders were left out, if any.
    pub fn closed_note(&self) -> Option<String> {
        let mut names: Vec<String> = self
            .closed
            .iter()
            .take(3)
            .map(|d| shown(d).into())
            .collect();
        if names.is_empty() {
            return None;
        }
        if self.closed.len() > names.len() {
            names.push(format!("+{} more", self.closed.len() - names.len()));
        }
        let names = names.join(", ");
        Some(format!(
            "not indexed: {names} (ignore rules too large or unreadable)"
        ))
    }
}

/// Whether a folder is another checkout of code that the project already has,
/// as `git worktree add` makes them. Submodules look alike but are not.
fn is_second_checkout(root: &Path, dir: &Path) -> bool {
    let Some(common) = worktree_of(root, dir) else {
        return false;
    };
    // A bare repository has no index, and then its worktrees are the code.
    (common.starts_with(root) && common.join("index").is_file())
        || worktree_of(root, root).is_some_and(|own| own == common)
}

/// Repository whose linked worktree a folder is.
fn worktree_of(root: &Path, dir: &Path) -> Option<PathBuf> {
    if !dir.join(".git").symlink_metadata().ok()?.is_file() {
        return None;
    }
    let gitdir = linked_gitdir(root, dir)?.canonicalize().ok()?;
    let worktrees = gitdir.parent()?;
    let is_worktree = worktrees.ends_with("worktrees") && gitdir.join("commondir").is_file();
    is_worktree.then(|| worktrees.parent().map(Path::to_path_buf))?
}

fn is_foreign(root: &Path, entry: &DirEntry) -> bool {
    if !entry.file_type().is_some_and(|t| t.is_dir()) || entry.depth() == 0 {
        return false;
    }
    let path = entry.path();
    entry
        .file_name()
        .to_str()
        .is_some_and(|n| SKIPPED_DIRS.contains(&n))
        || path.join("pyvenv.cfg").exists()
        || path.join("CACHEDIR.TAG").exists()
        || (entry.file_name() == "vendor" && path.join("modules.txt").exists())
        || is_second_checkout(root, path)
}

pub fn is_container_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let yaml = lower.ends_with(".yml") || lower.ends_with(".yaml");
    lower == "dockerfile"
        || (lower.starts_with("application") && (yaml || lower.ends_with(".properties")))
        || lower == "containerfile"
        || lower.starts_with("dockerfile.")
        || lower.ends_with(".dockerfile")
        || yaml
}

/// Path relative to `root` in the form used everywhere else, or `None` when it
/// cannot be written as text.
fn relative(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?;
    #[cfg(unix)]
    return Some(rel.to_str()?.to_owned());
    #[cfg(not(unix))]
    Some(rel.to_str()?.replace(std::path::MAIN_SEPARATOR, "/"))
}

/// The rules that apply in a folder, nearest first. `None` closes the folder:
/// some of its rules cannot be applied, and what they hide may be private.
type Rules = Option<Arc<[Arc<Gitignore>]>>;

/// Most that the ignore rules of one walk may cost, see [`rules_cost`].
const RULES_BUDGET: usize = 512 << 20;
/// Lines compiled together. A set of many thousands is refused as too large.
const RULES_SET: usize = 2000;

/// About how many bytes of memory a set of rules takes once compiled.
fn rules_cost(text: &str) -> usize {
    let cost = |line: &str| match line.contains(['*', '?', '[', '{', '\\']) {
        true => 2048 + 256 * line.len(),
        false => 2048 + line.len(),
    };
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(cost)
        .sum()
}

/// What the ignore rules of a walk cost so far, and the most that those of one
/// folder may cost.
struct Budget {
    folder: usize,
    left: usize,
    paid: FxHashSet<PathBuf>,
    closed: Vec<PathBuf>,
    is_spent: bool,
}

impl Budget {
    /// Whether the rules of a folder can be used. Several threads may ask for
    /// the same folder, which counts once so that every walk ends the same.
    fn admit(&mut self, dir: &Path, cost: usize, is_root: bool) -> bool {
        let is_new = self.paid.insert(dir.to_owned());
        if cost > RULES_BUDGET || (cost > self.folder && !is_root) {
            if is_new {
                self.closed.push(dir.to_owned());
            }
            return false;
        }
        if is_new {
            self.is_spent |= cost > self.left;
            self.left = self.left.saturating_sub(cost);
        }
        !self.is_spent
    }

    fn close(&mut self, dir: &Path) {
        if !self.closed.iter().any(|d| d == dir) {
            self.closed.push(dir.to_owned());
        }
    }
}

const CASE_INSENSITIVE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

/// The rules in a text, the last lines first since those win. `None` if some
/// cannot be compiled.
fn build_gitignore(dir: &Path, text: &str, case_insensitive: bool) -> Option<Vec<Gitignore>> {
    let lines: Vec<&str> = text.lines().collect();
    let sets = lines.chunks(RULES_SET).rev().map(|lines| {
        let mut builder = GitignoreBuilder::new(dir);
        let _ = builder.case_insensitive(case_insensitive);
        for line in lines {
            let _ = builder.add_line(None, line);
        }
        builder.build().ok()
    });
    sets.collect()
}

fn read_exclude(gitdir: &Path) -> Option<String> {
    if !gitdir.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !gitdir
            .join("info")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
    {
        return None;
    }
    crate::store::read_regular_text(&gitdir.join("info/exclude")).ok()
}

/// Where the `.git` file of a submodule or linked worktree points to.
fn linked_gitdir(root: &Path, dir: &Path) -> Option<PathBuf> {
    let dot_git = dir.join(".git");
    let relative = dot_git.strip_prefix(root).ok()?.to_str()?;
    let text = crate::store::read_text(root, relative).ok()?;
    let target = text.lines().next()?.strip_prefix("gitdir:")?.trim();
    (!target.is_empty() && !target.contains('\0')).then(|| dir.join(target))
}

fn exclude_text(root: &Path, dir: &Path) -> Option<String> {
    let dot_git = dir.join(".git");
    let meta = dot_git.symlink_metadata().ok()?;
    if meta.is_dir() {
        if !dot_git
            .join("info")
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir())
        {
            return None;
        }
        let path = dot_git.join("info/exclude");
        let relative = path.strip_prefix(root).ok()?.to_str()?;
        return crate::store::read_text(root, relative).ok();
    }
    if !meta.is_file() {
        return None;
    }
    let gitdir = linked_gitdir(root, dir)?;
    read_exclude(&gitdir).or_else(|| {
        let common = crate::store::read_regular_text(&gitdir.join("commondir")).ok()?;
        let common = common.lines().next()?.trim();
        if common.is_empty() || common.contains('\0') {
            return None;
        }
        read_exclude(&gitdir.join(common))
    })
}

/// The walker's automatic ignore reader follows links, opens pipes and
/// searches above the root. Compile the same rules from bounded local reads.
/// `None` if there are rules that cannot be applied.
fn ignore_rules(
    root: &Path,
    dir: &Path,
    case_insensitive: bool,
    budget: &Mutex<Budget>,
) -> Option<Vec<Gitignore>> {
    let mut texts = Vec::new();
    let mut is_readable = true;
    for name in [".ignore", ".gitignore"] {
        let path = dir.join(name);
        // Git does not follow a link here either.
        if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            continue;
        }
        let relative = path.strip_prefix(root).ok().and_then(Path::to_str);
        match relative.map(|relative| crate::store::read_text(root, relative)) {
            Some(Ok(text)) => texts.push(text),
            // Removed since.
            Some(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => is_readable = false,
        }
    }
    texts.extend(exclude_text(root, dir));
    if texts.is_empty() && is_readable {
        return Some(Vec::new());
    }
    let lock = || budget.lock().unwrap_or_else(|e| e.into_inner());
    let cost = texts.iter().map(|text| rules_cost(text)).sum();
    if !is_readable {
        lock().close(dir);
        return None;
    }
    if !lock().admit(dir, cost, dir == root) {
        return None;
    }
    let rules = texts
        .iter()
        .map(|text| build_gitignore(dir, text, case_insensitive))
        .collect::<Option<Vec<_>>>()
        .map(|sets| sets.into_iter().flatten().collect());
    if rules.is_none() {
        lock().close(dir);
    }
    rules
}

fn rules_for(
    cache: &RwLock<FxHashMap<PathBuf, Rules>>,
    base: &Path,
    dir: &Path,
    case_insensitive: bool,
    budget: &Mutex<Budget>,
) -> Rules {
    // Cache the effective rules per directory for this walk only. Most
    // directories add no rules and can share their parent's entire chain.
    let mut missing = Vec::new();
    let mut inherited = Some(Arc::default());
    {
        let guard = cache.read().unwrap_or_else(|e| e.into_inner());
        for path in dir.ancestors() {
            if let Some(rules) = guard.get(path) {
                inherited = rules.clone();
                break;
            }
            missing.push(path);
            if path == base {
                break;
            }
        }
    }
    for path in missing.into_iter().rev() {
        let outer = inherited?;
        inherited = ignore_rules(base, path, case_insensitive, budget).map(|local| {
            if local.is_empty() {
                return outer;
            }
            let local = local.into_iter().map(Arc::new);
            local.chain(outer.iter().cloned()).collect()
        });
        let mut guard = cache.write().unwrap_or_else(|e| e.into_inner());
        inherited = guard.entry(path.to_owned()).or_insert(inherited).clone();
    }
    inherited
}

pub fn list(root: &Path) -> Result<Listing> {
    list_selected(root, Vec::new())
}

/// For explicit source ranges only visit ancestors and named files. Keep
/// normal ignore handling and link checks at every level of the walk.
pub(crate) fn list_selected(root: &Path, paths: Vec<PathBuf>) -> Result<Listing> {
    std::fs::read_dir(root).with_context(|| format!("cannot read {}", root.display()))?;
    // When all rules together cost too much, close the folders with the largest
    // ones. Which thread comes first must not decide what is indexed.
    let mut folder = RULES_BUDGET;
    loop {
        if let Some(listing) = walk(root, &paths, folder) {
            return Ok(listing);
        }
        folder /= 8;
    }
}

/// Lists the files, or `None` if the ignore rules exceed the budget while each
/// folder may use this much of it.
fn walk(root: &Path, paths: &[PathBuf], folder: usize) -> Option<Listing> {
    // Keep file discovery local to each worker. Only merge once on exit.
    struct Batch<'a> {
        listing: Listing,
        output: &'a Mutex<Listing>,
    }
    impl Drop for Batch<'_> {
        fn drop(&mut self) {
            let mut out = self.output.lock().unwrap_or_else(|e| e.into_inner());
            out.files.append(&mut self.listing.files);
            out.dirs.append(&mut self.listing.dirs);
            out.env_files.append(&mut self.listing.env_files);
            out.containers.append(&mut self.listing.containers);
        }
    }
    let found = Mutex::new(Listing {
        root: root.to_path_buf(),
        ..Listing::default()
    });
    let base = root.to_path_buf();
    let paths = paths.to_vec();
    let rules = RwLock::new(FxHashMap::default());
    let budget = Arc::new(Mutex::new(Budget {
        folder,
        left: RULES_BUDGET,
        paid: FxHashSet::default(),
        closed: Vec::new(),
        is_spent: false,
    }));
    let shared = budget.clone();
    WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .hidden(false)
        .filter_entry(move |e| {
            if !paths.is_empty() && !paths.iter().any(|path| path.starts_with(e.path())) {
                return false;
            }
            if is_foreign(&base, e) {
                return false;
            }
            let is_dir = e.file_type().is_some_and(|t| t.is_dir());
            if e.depth() == 0 {
                return true;
            }
            let Some(dir) = e.path().parent() else {
                return false;
            };
            let Some(rules) = rules_for(&rules, &base, dir, CASE_INSENSITIVE, &shared) else {
                return false;
            };
            rules
                .iter()
                .find_map(|m| {
                    let result = m.matched(e.path(), is_dir);
                    (!result.is_none()).then(|| result.is_whitelist())
                })
                .unwrap_or(true)
        })
        .build_parallel()
        .run(|| {
            let mut batch = Batch {
                listing: Listing::default(),
                output: &found,
            };
            Box::new(move |entry| {
                if let Ok(entry) = entry {
                    visit(root, &entry, &mut batch.listing);
                }
                WalkState::Continue
            })
        });
    let mut listing = found.into_inner().unwrap_or_else(|e| e.into_inner());
    let budget = budget.lock().unwrap_or_else(|e| e.into_inner());
    if budget.is_spent {
        return None;
    }
    let closed = budget.closed.iter().filter_map(|dir| relative(root, dir));
    let name = |dir: String| {
        if dir.is_empty() {
            "./".into()
        } else {
            dir + "/"
        }
    };
    listing.closed = closed.map(name).collect();
    listing.closed.sort_unstable();
    listing.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    listing.containers.sort_unstable();
    listing.env_files.sort_unstable();
    listing.dirs.sort_unstable();
    Some(listing)
}

fn visit(root: &Path, entry: &DirEntry, found: &mut Listing) {
    let Some(kind) = entry.file_type() else {
        return;
    };
    if kind.is_dir() {
        found.dirs.push(entry.path().to_path_buf());
        return;
    }
    // Links are left alone: they may lead out of the project.
    if !kind.is_file() {
        return;
    }
    let Some(name) = entry.file_name().to_str() else {
        return;
    };
    let lang = language_of(name);
    let env = is_env_file(name);
    let container = is_container_file(name);
    if lang.is_none() && !env && !container {
        return;
    }
    let Some(path) = relative(root, entry.path()) else {
        return;
    };
    if env {
        found.env_files.push(path);
        return;
    }
    if is_blocked_path(Path::new(&path)) {
        return;
    }
    if container {
        found.containers.push(path);
        return;
    }
    let Some(lang) = lang else { return };
    let Ok(meta) = entry.metadata() else {
        return;
    };
    let stamp = stamp_of(&meta);
    found.files.push(Entry {
        path,
        file: entry.path().to_path_buf(),
        lang,
        stamp,
    });
}

#[cfg(unix)]
pub fn stamp_of(meta: &Metadata) -> Stamp {
    use std::os::unix::fs::MetadataExt;
    let nanos = |s: i64, ns: i64| s.saturating_mul(1_000_000_000).saturating_add(ns);
    Stamp {
        size: meta.len(),
        mtime: nanos(meta.mtime(), meta.mtime_nsec()),
        ctime: nanos(meta.ctime(), meta.ctime_nsec()),
        inode: meta.ino(),
    }
}

#[cfg(not(unix))]
pub fn stamp_of(meta: &Metadata) -> Stamp {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as i64);
    Stamp {
        size: meta.len(),
        mtime,
        ctime: mtime,
        inode: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_batches_keep_all_files_in_order_and_respect_ignores() {
        let root = tempfile::tempdir().unwrap();
        // Engine::open canonicalizes first, including the macOS /var symlink.
        let root = root.path().canonicalize().unwrap();
        for n in 0..64 {
            let dir = root.join(format!("group-{n:02}"));
            std::fs::create_dir(&dir).unwrap();
            for name in [
                "a.go",
                "App.java",
                ".env",
                "Dockerfile",
                "skip.go",
                "notes.txt",
            ] {
                std::fs::write(dir.join(name), "").unwrap();
            }
            std::fs::write(dir.join(".ignore"), "skip.go\n").unwrap();
        }
        for _ in 0..3 {
            let listing = list(&root).unwrap();
            assert_eq!(listing.files.len(), 128);
            assert_eq!(listing.containers.len(), 64);
            assert_eq!(listing.env_files.len(), 64);
            for (n, pair) in listing.files.as_chunks::<2>().0.iter().enumerate() {
                assert_eq!(pair[0].path, format!("group-{n:02}/App.java"));
                assert_eq!(pair[1].path, format!("group-{n:02}/a.go"));
            }
        }
    }

    #[test]
    fn case_insensitive_ignore_rules() {
        let dir = Path::new("repo");
        let insensitive = build_gitignore(dir, "Build/\n", true).expect("rules");
        let sensitive = build_gitignore(dir, "Build/\n", false).expect("rules");
        assert!(insensitive[0].matched(dir.join("build"), true).is_ignore());
        assert!(sensitive[0].matched(dir.join("build"), true).is_none());
    }
}
