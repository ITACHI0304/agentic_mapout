//! Lists the files of a project that are worth reading.

use crate::facts::{Lang, Stamp};
use crate::lang::language_of;
use crate::secrets::{is_blocked_path, is_env_file};
use anyhow::{Context, Result};
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::{DirEntry, WalkBuilder, WalkState};
use rustc_hash::FxHashMap;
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

type Rules = Arc<[Arc<Gitignore>]>;

const CASE_INSENSITIVE: bool = cfg!(any(target_os = "macos", target_os = "windows"));

fn build_gitignore(dir: &Path, text: &str, case_insensitive: bool) -> Option<Gitignore> {
    let mut builder = GitignoreBuilder::new(dir);
    let _ = builder.case_insensitive(case_insensitive);
    for line in text.lines().take(10_000) {
        if line.len() <= 4096 {
            let _ = builder.add_line(None, line);
        }
    }
    builder.build().ok()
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
fn ignore_rules(root: &Path, dir: &Path, case_insensitive: bool) -> [Option<Gitignore>; 3] {
    [".ignore", ".gitignore", ".git/info/exclude"].map(|name| {
        let text = if name == ".git/info/exclude" {
            exclude_text(root, dir)?
        } else {
            let path = dir.join(name);
            let relative = path.strip_prefix(root).ok()?.to_str()?;
            crate::store::read_text(root, relative).ok()?
        };
        build_gitignore(dir, &text, case_insensitive)
    })
}

fn rules_for(
    cache: &RwLock<FxHashMap<PathBuf, Rules>>,
    base: &Path,
    dir: &Path,
    case_insensitive: bool,
) -> Rules {
    // Cache the effective rules per directory for this walk only. Most
    // directories add no rules and can share their parent's entire chain.
    let mut missing = Vec::new();
    let mut inherited = Rules::default();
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
        let local = ignore_rules(base, path, case_insensitive);
        if local.iter().any(Option::is_some) {
            inherited = local
                .into_iter()
                .flatten()
                .map(Arc::new)
                .chain(inherited.iter().cloned())
                .collect();
        }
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
    let rules = RwLock::new(FxHashMap::default());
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
            rules_for(&rules, &base, dir, CASE_INSENSITIVE)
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
    listing.files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    listing.containers.sort_unstable();
    listing.env_files.sort_unstable();
    listing.dirs.sort_unstable();
    Ok(listing)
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
        assert!(insensitive.matched(dir.join("build"), true).is_ignore());
        assert!(sensitive.matched(dir.join("build"), true).is_none());
    }
}
