use anyhow::{Context, Result, anyhow, bail, ensure};
use rayon::prelude::*;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read, Write},
    path::{Component, Path},
    process::{Command, Stdio},
    str,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub old_path: Option<String>,
    pub status: Status,
    pub hunks: Vec<Hunk>,
    pub binary: bool,
}
impl Change {
    /// The same change as seen from outside of a submodule.
    pub(crate) fn inside(mut self, module: &str) -> Change {
        if !module.is_empty() {
            self.path = format!("{module}/{}", self.path);
            self.old_path = self.old_path.map(|old| format!("{module}/{old}"));
        }
        self
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub base: Option<String>,
    pub changes: Vec<Change>,
    /// Submodules by path, each compared with the commit recorded for it.
    pub modules: Vec<(String, Diff)>,
    /// Paths that may have changed, and why nobody can tell.
    pub uncompared: Vec<(String, &'static str)>,
}

const FILE_LIMIT: usize = 1024 * 1024;
const OUTPUT_LIMIT: usize = 32 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_HUNKS: usize = 250_000;
/// Submodules that are compared, at any depth below the project.
const MAX_MODULES: usize = 64;
const MAX_MODULE_DEPTH: usize = 4;
const UNREADABLE: &str = "cannot be read";
const MODULE: &str = "submodule";

struct Git<'a> {
    root: &'a Path,
    overrides: Vec<String>,
    deadline: Instant,
}

impl<'a> Git<'a> {
    fn open(root: &'a Path) -> Result<Self> {
        Self::open_until(root, Instant::now() + Duration::from_secs(30))
    }

    fn open_until(root: &'a Path, deadline: Instant) -> Result<Self> {
        ensure!(root.is_dir(), "not a git repository");
        let mut git = Self {
            root,
            overrides: vec![],
            deadline,
        };
        git.keep_user_settings()?;
        ensure!(
            git.run(&["rev-parse", "--is-inside-work-tree"], 128)?
                .as_deref()
                == Some(b"true\n"),
            "not a git repository, or git does not trust this folder's owner (safe.directory)"
        );
        // A worktree diff can invoke clean filters even with textconv disabled.
        let config = git.required(&["config", "--null", "--name-only", "--list"], FILE_LIMIT)?;
        for raw in config
            .split(|b| *b == 0)
            .filter(|k| k.starts_with(b"filter.") || k.starts_with(b"diff."))
        {
            let key = str::from_utf8(raw).context("invalid git filter name")?;
            if let Some((driver, property)) = key.rsplit_once('.') {
                let value = match property {
                    "binary" if driver.starts_with("diff.") => "auto",
                    "clean" | "process" if driver.starts_with("filter.") => "",
                    "required" if driver.starts_with("filter.") => "false",
                    _ => continue,
                };
                ensure!(
                    !driver.contains(['=', '\n', '\r']),
                    "unsupported git filter name"
                );
                git.overrides.push(format!("{key}={value}"));
            }
        }
        Ok(git)
    }

    fn command(&self, keep_config: bool) -> Command {
        let mut command = Command::new("git");
        for (key, _) in std::env::vars_os() {
            let name = key.as_encoded_bytes();
            if name.starts_with(b"GIT_")
                && !(keep_config && matches!(name, b"GIT_CONFIG_GLOBAL" | b"GIT_CONFIG_SYSTEM"))
            {
                command.env_remove(key);
            }
        }
        command.current_dir(self.root).env("LC_ALL", "C");
        command
    }

    /// The user's own config is switched off below, but these two decide whether
    /// a Windows checkout looks changed and whether a shared folder may be read.
    fn keep_user_settings(&mut self) -> Result<()> {
        let mut command = self.command(true);
        command.args([
            "config",
            "--null",
            "--show-scope",
            "--get-regexp",
            r"^(core\.autocrlf|safe\.directory)$",
        ]);
        let Some(found) = self.finish(command, &[], FILE_LIMIT, None)? else {
            return Ok(());
        };
        let mut parts = found.split(|b| *b == 0);
        while let (Some(scope), Some(entry)) = (parts.next(), parts.next()) {
            let Some((key, value)) = str::from_utf8(entry).ok().and_then(|e| e.split_once('\n'))
            else {
                continue;
            };
            // A repo must not be able to declare itself trusted.
            if key != "safe.directory" || matches!(scope, b"system" | b"global") {
                self.overrides.push(format!("{key}={value}"));
            }
        }
        Ok(())
    }

    fn run(&self, args: &[&str], limit: usize) -> Result<Option<Vec<u8>>> {
        self.execute(args, limit, None)
    }

    fn execute(
        &self,
        args: &[&str],
        limit: usize,
        input: Option<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>> {
        let mut command = self.command(false);
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .arg("--no-pager");
        for setting in [
            "core.fsmonitor=false",
            "core.hooksPath=/dev/null",
            "core.untrackedCache=false",
            "core.bigFileThreshold=1m",
            "core.ignoreStat=false",
            "diff.indentHeuristic=true",
            "diff.suppressBlankEmpty=false",
            "core.safecrlf=false",
            "core.attributesFile=/dev/null",
            "core.excludesFile=/dev/null",
            "core.quotePath=true",
            "color.ui=false",
            "diff.external=",
            "diff.noprefix=false",
            "diff.mnemonicPrefix=false",
            "diff.renames=true",
            "diff.interHunkContext=0",
            "diff.algorithm=myers",
            "diff.orderFile=/dev/null",
            "diff.autoRefreshIndex=false",
            "core.pager=cat",
        ] {
            command.arg("-c").arg(setting);
        }
        for setting in &self.overrides {
            command.arg("-c").arg(setting);
        }
        self.finish(command, args, limit, input)
    }

    fn finish(
        &self,
        mut command: Command,
        args: &[&str],
        limit: usize,
        input: Option<Vec<u8>>,
    ) -> Result<Option<Vec<u8>>> {
        let remaining = || self.deadline.saturating_duration_since(Instant::now());
        ensure!(!remaining().is_zero(), "git timed out");
        let mut child = command
            .args(args)
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                ErrorKind::NotFound => anyhow!("git is not installed or not on PATH"),
                _ => anyhow!("could not start git"),
            })?;
        // Drain concurrently so a full pipe or a stalled Git cannot block the caller.
        let result = (|| {
            let writer = if let Some(bytes) = input {
                let mut stdin = child.stdin.take().context("git input unavailable")?;
                Some(thread::Builder::new().spawn(move || stdin.write_all(&bytes))?)
            } else {
                None
            };
            let stdout = child.stdout.take().context("git output unavailable")?;
            let (tx, rx) = mpsc::sync_channel(1);
            thread::Builder::new().spawn(move || {
                let mut data = Vec::new();
                let result = stdout
                    .take(limit as u64 + 1)
                    .read_to_end(&mut data)
                    .map(|_| data);
                let _ = tx.send(result);
            })?;
            let data = rx.recv_timeout(remaining()).context("git timed out")??;
            ensure!(data.len() <= limit, "git output exceeds size limit");
            loop {
                if let Some(status) = child.try_wait()? {
                    let success = status.success()
                        || (args.contains(&"--no-index") && status.code() == Some(1));
                    if success && let Some(writer) = writer {
                        writer.join().map_err(|_| anyhow!("git input failed"))??;
                    }
                    return Ok(success.then_some(data));
                }
                ensure!(!remaining().is_zero(), "git timed out");
                thread::sleep(Duration::from_millis(1));
            }
        })();
        if result.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        result
    }

    fn required(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        self.run(args, limit)?.context("git command failed")
    }

    fn resolve(&self, name: &str) -> Result<Option<String>> {
        ensure!(
            !name.is_empty() && !name.contains('\0') && name.len() <= 4096,
            "unknown ref"
        );
        self.run(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &format!("{name}^{{commit}}"),
            ],
            128,
        )?
        .map(oid)
        .transpose()
    }

    fn base(&self, reference: Option<&str>) -> Result<Option<String>> {
        let Some(head) = self.resolve("HEAD")? else {
            return Ok(None);
        };
        let Some(reference) = reference else {
            return Ok(Some(head));
        };
        let other = self.resolve(reference)?.context("unknown ref")?;
        let data = self
            .run(&["merge-base", "--end-of-options", &other, &head], 128)?
            .context("no common ancestor")?;
        Ok(Some(oid(data)?))
    }
}

fn oid(bytes: Vec<u8>) -> Result<String> {
    let value = str::from_utf8(&bytes)?.trim();
    ensure!(
        matches!(value.len(), 40 | 64) && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid git object id"
    );
    Ok(value.into())
}

fn check_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.contains('\0')
            && Path::new(path)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "invalid git path"
    );
    Ok(())
}

pub fn old_file(root: &Path, commit: &str, path: &str) -> anyhow::Result<Vec<u8>> {
    check_path(path)?;
    let git = Git::open(root)?;
    let id = git.resolve(commit)?.context("unknown ref")?;
    git.required(&["cat-file", "blob", &format!("{id}:./{path}")], FILE_LIMIT)
}

fn range(data: &[u8], sign: u8) -> Result<(u32, u32)> {
    let s = str::from_utf8(data.strip_prefix(&[sign]).context("invalid git hunk")?)?;
    let (start, count) = s.split_once(',').unwrap_or((s, "1"));
    Ok((start.parse()?, count.parse()?))
}

fn parse_hunk(data: &[u8]) -> Result<Hunk> {
    let mut parts = data.split(|b| *b == b' ');
    let (old_start, old_lines) = range(parts.next().context("missing old range")?, b'-')?;
    let (new_start, new_lines) = range(parts.next().context("missing new range")?, b'+')?;
    Ok(Hunk {
        old_start,
        old_lines,
        new_start,
        new_lines,
    })
}

fn field<'a>(bytes: &mut &'a [u8]) -> Result<&'a str> {
    let n = bytes
        .iter()
        .position(|b| *b == 0)
        .context("incomplete git record")?;
    let (s, rest) = bytes.split_at(n);
    *bytes = &rest[1..];
    str::from_utf8(s).context("non-UTF-8 git path")
}

fn path_field(data: &mut &[u8]) -> Result<String> {
    let path = field(data)?;
    check_path(path)?;
    Ok(path.into())
}

fn patch_line(change: &mut Change, line: &[u8], count: &mut usize) -> Result<()> {
    if let Some(header) = line.strip_prefix(b"@@ ") {
        *count += 1;
        ensure!(*count <= MAX_HUNKS, "too many git hunks");
        change.hunks.push(parse_hunk(header)?);
    } else if line.starts_with(b"Binary files ") {
        change.binary = true;
    }
    Ok(())
}

type Deletions = BTreeMap<String, (String, String)>;

/// A name in a patch header, quoted the way git does with `core.quotePath`.
fn quoted(prefix: &str, path: &str) -> String {
    let is_plain = |b: u8| (b' '..0x7f).contains(&b) && !matches!(b, b'"' | b'\\');
    if path.bytes().all(is_plain) {
        return format!("{prefix}{path}");
    }
    let mut out = format!("\"{prefix}");
    for b in path.bytes() {
        match b {
            b if is_plain(b) => out.push(b as char),
            b'"' | b'\\' => out.extend(['\\', b as char]),
            7..=13 => out.extend(['\\', b"abtnvfr"[b as usize - 7] as char]),
            b => out += &format!("\\{b:03o}"),
        }
    }
    out + "\""
}

// --raw -z -p emits all names first, then the patches in the same order. A file
// type transition has two (delete, then add). A file that only looks changed by
// its timestamp has a record without a patch, as the index is not refreshed.
fn tracked(mut data: &[u8], deleted: &mut Deletions) -> Result<BTreeMap<String, Change>> {
    let mut records = Vec::new();
    let mut patches = Vec::new();
    let mut unchanged = BTreeSet::new();
    while data.starts_with(b":") {
        ensure!(records.len() < MAX_FILES, "too many changed files");
        let header = field(&mut data)?;
        let code = header
            .split_ascii_whitespace()
            .next_back()
            .and_then(|s| s.bytes().next())
            .context("missing git status")?;
        let status = match code {
            b'A' => Status::Added,
            b'D' => Status::Deleted,
            b'M' | b'T' | b'U' => Status::Modified,
            b'R' => Status::Renamed,
            _ => bail!("unsupported git status"),
        };
        let old_path = if status == Status::Renamed {
            Some(path_field(&mut data)?)
        } else {
            None
        };
        let path = path_field(&mut data)?;
        if status == Status::Deleted {
            let mut fields = header.split_ascii_whitespace();
            let mode = fields.next().context("missing git mode")?;
            let blob = fields.nth(1).context("missing git blob")?;
            ensure!(
                matches!(blob.len(), 40 | 64) && blob.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid git blob id"
            );
            deleted.insert(path.clone(), (blob.into(), mode.into()));
        }
        let title = format!(
            "diff --git {} {}",
            quoted("a/", old_path.as_ref().unwrap_or(&path)),
            quoted("b/", &path)
        );
        if code == b'T' {
            patches.push((records.len(), title.clone()));
        }
        patches.push((records.len(), title));
        let mut modes = header.trim_start_matches(':').split_ascii_whitespace();
        if code == b'M' && modes.next() == modes.next() {
            unchanged.insert(records.len());
        }
        records.push(Change {
            path,
            old_path,
            status,
            hunks: vec![],
            binary: false,
        });
    }
    let mut patches = patches.into_iter();
    let mut current: Option<&mut Change> = None;
    let mut count = 0;
    for line in data.split(|b| *b == b'\n') {
        let line = line.strip_prefix(&[0]).unwrap_or(line);
        if line.starts_with(b"diff --git ") {
            let index = loop {
                let (index, title) = patches.next().context("unexpected git patch")?;
                if title.as_bytes() == line {
                    break index;
                }
                ensure!(unchanged.contains(&index), "incomplete git patches");
            };
            unchanged.remove(&index);
            current = records.get_mut(index);
        } else if let Some(change) = current.as_deref_mut() {
            patch_line(change, line, &mut count)?;
        }
    }
    ensure!(
        patches.all(|(index, _)| unchanged.contains(&index)),
        "incomplete git patches"
    );
    let records = records.into_iter().enumerate();
    let changed = records.filter(|(i, _)| !unchanged.contains(i));
    Ok(changed.map(|(_, c)| (c.path.clone(), c)).collect())
}

fn new_content(root: &Path, path: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    let mut full = root.to_owned();
    let mut parts = Path::new(path).components().peekable();
    while let Some(component) = parts.next() {
        full.push(component);
        // A cached path can now have a symlink in place of a directory.
        if parts.peek().is_some() {
            match fs::symlink_metadata(&full) {
                Ok(meta) if meta.is_dir() => (),
                Ok(_) => return Ok(None),
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            }
        }
    }
    let meta = match fs::symlink_metadata(&full) {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.is_symlink() {
        return Ok(Some(
            fs::read_link(full)?.as_os_str().as_encoded_bytes().to_vec(),
        ));
    }
    if !meta.is_file() || meta.len() > FILE_LIMIT as u64 {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    fs::File::open(full)?
        .take(limit as u64)
        .read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

pub fn diff(root: &Path, base: Option<&str>) -> anyhow::Result<Diff> {
    let git = Git::open(root)?;
    let base = git.base(base)?;
    let mut diff = compared(&git, base)?;
    add_modules(&git, &mut diff, 1)?;
    Ok(diff)
}

/// Compares each submodule with the commit that the base records for it. The
/// parent's own diff leaves them out, as git would run in them unhardened.
fn add_modules(git: &Git<'_>, diff: &mut Diff, depth: usize) -> Result<()> {
    let Some(base) = &diff.base else {
        return Ok(());
    };
    let listed = git.required(&["ls-tree", "-r", "-d", "-z", base], OUTPUT_LIMIT)?;
    let mut listed = listed.as_slice();
    let mut found: Vec<(String, String)> = Vec::new();
    while !listed.is_empty() {
        let entry = field(&mut listed)?;
        let (header, path) = entry.split_once('\t').context("invalid git tree")?;
        if let Some(id) = header.strip_prefix("160000 commit ") {
            check_path(path)?;
            found.push((path.into(), id.into()));
        }
    }
    let results: Vec<Option<Result<Diff>>> = found
        .par_iter()
        .take(MAX_MODULES)
        .map(|(path, id)| {
            let dir = git.root.join(path);
            // Without a checkout there is nothing in it to change.
            if is_real_dir(git.root, path) && fs::symlink_metadata(dir.join(".git")).is_err() {
                return None;
            }
            Some(module(git, path, id, depth))
        })
        .collect();
    let left = found.len() - results.len();
    let results = results
        .into_iter()
        .chain((0..left).map(|_| Some(Err(anyhow!("too many submodules")))));
    for ((path, _), result) in found.into_iter().zip(results) {
        match result {
            None => {}
            Some(Err(_)) => diff.uncompared.push((path, MODULE)),
            Some(Ok(mut inner)) => {
                let within = |inner: String| format!("{path}/{inner}");
                let modules = std::mem::take(&mut inner.modules);
                diff.modules
                    .extend(modules.into_iter().map(|(p, d)| (within(p), d)));
                let uncompared = std::mem::take(&mut inner.uncompared);
                diff.uncompared
                    .extend(uncompared.into_iter().map(|(p, why)| (within(p), why)));
                diff.modules.push((path, inner));
            }
        }
    }
    Ok(())
}

fn module(parent: &Git<'_>, path: &str, id: &str, depth: usize) -> Result<Diff> {
    ensure!(depth <= MAX_MODULE_DEPTH, "submodules nest too deep");
    ensure!(is_real_dir(parent.root, path), "not a folder");
    let root = parent.root.join(path);
    let git = Git::open_until(&root, parent.deadline)?;
    // With a broken `.git` in it, git would answer for the parent.
    let prefix = git.required(&["rev-parse", "--show-prefix"], FILE_LIMIT)?;
    ensure!(prefix == b"\n", "not a repository of its own");
    let base = git.resolve(id)?.context("unknown commit")?;
    let mut diff = compared(&git, Some(base))?;
    add_modules(&git, &mut diff, depth + 1)?;
    Ok(diff)
}

/// Whether a path leads to a folder without passing through a link.
fn is_real_dir(root: &Path, path: &str) -> bool {
    let mut full = root.to_owned();
    Path::new(path).components().all(|part| {
        full.push(part);
        fs::symlink_metadata(&full).is_ok_and(|meta| meta.is_dir())
    })
}

/// Git gives up on the whole comparison when it cannot read one file. These are
/// the files that look changed and cannot be read.
fn unreadable(git: &Git<'_>, id: &str) -> Result<Vec<String>> {
    let data = git.required(
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=d",
            "-z",
            "--relative",
            "--ignore-submodules=all",
            id,
            "--",
            ".",
        ],
        OUTPUT_LIMIT,
    )?;
    let mut names = data.as_slice();
    let mut out = Vec::new();
    while !names.is_empty() {
        let path = path_field(&mut names)?;
        let full = git.root.join(&path);
        let is_file = fs::symlink_metadata(&full).is_ok_and(|m| m.is_file());
        if is_file && fs::File::open(full).is_err() {
            out.push(path);
        }
    }
    Ok(out)
}

fn compared(git: &Git<'_>, base: Option<String>) -> Result<Diff> {
    let root = git.root;
    let mut deleted = Deletions::new();
    let mut uncompared: Vec<(String, &'static str)> = Vec::new();
    let mut changes = if let Some(id) = &base {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--raw",
            "--no-abbrev",
            "-z",
            "--patch",
            "-U0",
            "--inter-hunk-context=0",
            "--relative",
            "--find-renames",
            "-l1000",
            "--ignore-submodules=all",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            id,
            "--",
            ".",
        ];
        let data = match git.run(&args, OUTPUT_LIMIT)? {
            Some(data) => data,
            None => {
                let paths = unreadable(git, id)?;
                ensure!(!paths.is_empty(), "git command failed");
                let excluded = paths.iter().map(|p| format!(":(exclude,literal){p}"));
                let excluded: Vec<String> = excluded.collect();
                args.extend(excluded.iter().map(String::as_str));
                let data = git.required(&args, OUTPUT_LIMIT)?;
                uncompared.extend(paths.into_iter().map(|p| (p, UNREADABLE)));
                data
            }
        };
        tracked(&data, &mut deleted)?
    } else {
        BTreeMap::new()
    };
    // Git takes a file in a closed folder for a deleted one.
    changes.retain(|path, change| {
        let is_closed = change.status == Status::Deleted
            && fs::symlink_metadata(root.join(path))
                .is_err_and(|e| e.kind() == ErrorKind::PermissionDenied);
        if is_closed {
            deleted.remove(path);
            uncompared.push((path.clone(), UNREADABLE));
        }
        !is_closed
    });
    let mut hunk_count = 0;
    let mut deleted_sizes = BTreeSet::new();
    for change in changes.values_mut() {
        ensure!(Instant::now() < git.deadline, "git timed out");
        hunk_count += change.hunks.len();
        if change.status == Status::Deleted {
            deleted_sizes.insert((
                change.binary,
                change.hunks.first().map_or(0, |h| h.old_lines),
            ));
        } else if !change.binary
            && change.hunks.is_empty()
            && let Ok(Some(bytes)) = new_content(root, &change.path, 8000)
        {
            // Mode-only changes and exact renames have no binary patch marker.
            change.binary = bytes.contains(&0);
        }
    }
    let mut args = vec!["ls-files", "-z", "--others", "--exclude-standard"];
    if base.is_none() {
        args.push("--cached");
    }
    args.extend(["--", "."]);
    let data = git.required(&args, OUTPUT_LIMIT)?;
    let mut candidates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut names = data.as_slice();
    while !names.is_empty() {
        ensure!(Instant::now() < git.deadline, "git timed out");
        let path = field(&mut names)?;
        if path.ends_with('/') {
            continue;
        }
        check_path(path)?;
        ensure!(changes.len() < MAX_FILES, "too many changed files");
        let bytes = match new_content(root, path, FILE_LIMIT + 1) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(_) => {
                uncompared.push((path.into(), UNREADABLE));
                continue;
            }
        };
        if bytes.len() > FILE_LIMIT {
            continue;
        }
        if let Some((blob, mode)) = deleted.remove(path) {
            changes.remove(path);
            if let Some(change) = recreated(git, path, &blob, &mode, &bytes)? {
                hunk_count += change.hunks.len();
                ensure!(hunk_count <= MAX_HUNKS, "too many git hunks");
                changes.insert(path.into(), change);
            }
            continue;
        }
        let binary = bytes.iter().take(8000).any(|&b| b == 0);
        let mut hunks = vec![];
        if !binary && !bytes.is_empty() {
            let lines = bytes.iter().filter(|&&b| b == b'\n').count()
                + usize::from(!bytes.ends_with(b"\n"));
            hunk_count += 1;
            ensure!(hunk_count <= MAX_HUNKS, "too many git hunks");
            hunks.push(Hunk {
                old_start: 0,
                old_lines: 0,
                new_start: 1,
                new_lines: lines as u32,
            });
        }
        let size = (binary, hunks.first().map_or(0, |h| h.new_lines));
        if !deleted.is_empty() && deleted_sizes.contains(&size) {
            let hash = git
                .execute(
                    &["hash-object", "--no-filters", "--stdin"],
                    128,
                    Some(bytes),
                )?
                .context("git hash failed")?;
            candidates.entry(oid(hash)?).or_default().push(path.into());
        }
        changes.insert(
            path.into(),
            Change {
                path: path.into(),
                old_path: None,
                status: Status::Added,
                hunks,
                binary,
            },
        );
    }
    // Git's rename detector cannot see untracked destinations.
    for (source, (blob, _)) in deleted {
        if let Some(dest) = candidates.get_mut(&blob).and_then(Vec::pop)
            && let Some(change) = changes.get_mut(&dest)
        {
            change.old_path = Some(source.clone());
            change.status = Status::Renamed;
            change.hunks.clear();
            changes.remove(&source);
        }
    }
    Ok(Diff {
        base,
        changes: changes.into_values().collect(),
        modules: Vec::new(),
        uncompared,
    })
}

// The index can delete a path which still exists in the worktree.
fn recreated(
    git: &Git<'_>,
    path: &str,
    blob: &str,
    mode: &str,
    bytes: &[u8],
) -> Result<Option<Change>> {
    let old = git.required(&["cat-file", "blob", blob], FILE_LIMIT)?;
    let meta = fs::symlink_metadata(git.root.join(path))?;
    #[cfg(unix)]
    let executable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(not(unix))]
    let executable = false;
    let same_mode = match mode {
        ":120000" => meta.is_symlink(),
        ":100755" => meta.is_file() && executable,
        _ => meta.is_file() && !executable,
    };
    if old == bytes && same_mode {
        return Ok(None);
    }
    let mut change = Change {
        path: path.into(),
        old_path: None,
        status: Status::Modified,
        hunks: vec![],
        binary: bytes.iter().take(8000).any(|&b| b == 0),
    };
    if old != bytes {
        let patch = git
            .execute(
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "-U0",
                    "--",
                    "-",
                    &format!("./{path}"),
                ],
                OUTPUT_LIMIT,
                Some(old),
            )?
            .context("git comparison failed")?;
        let mut count = 0;
        for line in patch.split(|b| *b == b'\n') {
            patch_line(&mut change, line, &mut count)?;
        }
    }
    Ok(Some(change))
}
