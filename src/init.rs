//! `mapout init` and `mapout remove`: project-level setup for coding agents.
//!
//! Files are changed by inserting text, never by writing them out again, so
//! comments and formatting stay as they were. The inserted text is recorded in
//! `.mapout/init.json`, which lets `remove` take out exactly that text.

pub mod global;
use std::collections::HashSet;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};
use toml_edit::{Document, Item, TableLike};

const NAME: &str = "mapout";
const STATE: &str = ".mapout/init.json";
const IGNORE: &str = ".mapout/.gitignore";
const INDEX: &str = ".mapout/index.bin";
/// Everything in here is written by mapout, so nothing else is kept.
const OWN_FOLDER: &str = ".agents/plugins/mapout";
/// Largest config or instruction file that is read.
const MAX_FILE: u64 = 2_000_000;
const BOM: char = '\u{feff}';

const BLOCK_START: &str = "<!-- mapout:start -->";
const BLOCK_END: &str = "<!-- mapout:end -->";
/// At most 420 bytes, which is 120 tokens at 3.5 bytes each.
const BLOCK: &str = "<!-- mapout:start -->
Mapout checks current files. Links without `?` are proven.
`map` layout, `impact` callers, `surface` routes.
`find NAME`, `find Class.method`, `find path:line` uses.
--nav locates. Edit via `mapout find --pack --session ID --brake 3000 NAME...` once. Fill gaps with `mapout find --session ID path:1-20`. One ID/task. Stop on brake. Grep for literals. Stop at `complete list`.
<!-- mapout:end -->";

const PLUGIN: &str = "{\n  \"name\": \"mapout\"\n}\n";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `mcpServers` in JSON. `typed` adds `"type": "stdio"`.
    Json { typed: bool },
    /// `mcp_servers` in TOML.
    Toml,
    /// The instruction block in Markdown.
    Block,
    /// A file that belongs to mapout alone.
    Own(&'static str),
}

/// How a client's config can name the project folder. Anything but `Absolute`
/// needs proof from the client's documentation or source.
#[derive(Clone, Copy)]
enum Root {
    /// A placeholder that the client expands in `command` and `args`.
    Placeholder(&'static str),
    /// The client starts servers in the folder of its session, and mapout finds
    /// the project from there.
    Session,
    Absolute,
}

struct Target {
    path: &'static str,
    kind: Kind,
    root: Root,
}

const GEMINI: &str = ".gemini/settings.json";

const TARGETS: [Target; 8] = [
    // code.claude.com/docs/en/mcp: the variable is not set where the config is
    // read, so the default is required.
    Target {
        path: ".mcp.json",
        kind: Kind::Json { typed: false },
        root: Root::Placeholder("${CLAUDE_PROJECT_DIR:-.}"),
    },
    // openai/codex, LocalStdioServerLauncher: without `cwd`, a server starts in
    // the session's folder. A relative `cwd` is not resolved against the project.
    Target {
        path: ".codex/config.toml",
        kind: Kind::Toml,
        root: Root::Session,
    },
    // Antigravity documents neither placeholders nor the folder.
    Target {
        path: ".agents/plugins/mapout/plugin.json",
        kind: Kind::Own(PLUGIN),
        root: Root::Absolute,
    },
    Target {
        path: ".agents/plugins/mapout/mcp_config.json",
        kind: Kind::Json { typed: false },
        root: Root::Absolute,
    },
    // cursor.com/docs/context/mcp: expanded in `command` and `args`. Its
    // reference table lists `type` as required.
    Target {
        path: ".cursor/mcp.json",
        kind: Kind::Json { typed: true },
        root: Root::Placeholder("${workspaceFolder}"),
    },
    // Gemini CLI does not document the folder.
    Target {
        path: GEMINI,
        kind: Kind::Json { typed: false },
        root: Root::Absolute,
    },
    Target {
        path: "AGENTS.md",
        kind: Kind::Block,
        root: Root::Absolute,
    },
    Target {
        path: "CLAUDE.md",
        kind: Kind::Block,
        root: Root::Absolute,
    },
];

/// How the server is started.
#[derive(Clone, Default, PartialEq)]
struct Server {
    command: String,
    args: Vec<String>,
}

/// What `init` did to one file.
#[derive(Clone, Default, PartialEq)]
struct Record {
    /// The file did not exist before.
    created: bool,
    /// Folders that did not exist before, relative to the root.
    dirs: Vec<String>,
    /// The exact text that was inserted.
    inserted: String,
}

#[derive(Clone, Default, PartialEq)]
struct State {
    made_dir: bool,
    made_ignore: bool,
    files: Vec<(&'static str, Record)>,
}

/// What [`add`] makes of a file.
struct Added {
    text: String,
    record: Record,
    /// Something under our name was not what `init` writes.
    replaced: bool,
}

/// A planned change to one file. `None` means that the file does not exist.
struct Edit {
    path: &'static str,
    real: PathBuf,
    old: Option<String>,
    new: Option<String>,
    replaced: bool,
}

/// Registers the MCP server and adds the instruction block, inside `root` only.
pub fn init(root: &Path, dry_run: bool) -> Result<String> {
    let root = checked_root(root)?;
    let program = Program::find(&root)?;
    let folder = plain_path(&root)?;
    let before = State::load(&root)?;
    let mut state = before.clone();
    let mut report = Report::new("init", dry_run);
    let mut edits = Vec::new();
    let mut seen = HashSet::new();
    let mut machine_specific = Vec::new();

    for target in &TARGETS {
        // Antigravity CLI has replaced Gemini CLI, so only its users get this.
        if target.path == GEMINI && !root.join(".gemini").exists() {
            continue;
        }
        let server = server_for(target.root, &program, &root, &folder);
        let planned = locate(&root, target.path).and_then(|real| {
            if !seen.insert(real.clone()) {
                return Ok(None);
            }
            let old = read(&real)?;
            let record = before.get(target.path);
            let added = add(target, old.as_deref(), record, &server)?;
            Ok(added.map(|added| (real, old, added)))
        });
        let registers = matches!(target.kind, Kind::Json { .. } | Kind::Toml);
        if registers && planned.is_ok() && server.is_machine_specific(&program, &folder) {
            machine_specific.push(target.path);
        }
        match planned {
            Ok(None) => report.line("unchanged", target.path),
            Ok(Some((real, old, added))) => {
                let mut record = added.record;
                for dir in missing_dirs(&root, target.path) {
                    if !record.dirs.contains(&dir) {
                        record.dirs.push(dir);
                    }
                }
                state.set(target.path, record);
                edits.push(Edit {
                    path: target.path,
                    real,
                    old,
                    new: Some(added.text),
                    replaced: added.replaced,
                });
            }
            Err(error) => report.problem(target.path, &error),
        }
    }

    if !dry_run && state != before {
        // Saved first, so that an interrupted run can still be removed.
        state.save(&root)?;
    }
    let mut failed = false;
    let mut has_replaced = false;
    for edit in &edits {
        match apply(edit, dry_run) {
            Ok(()) if edit.old.is_none() => report.line("created", edit.path),
            Ok(()) if edit.replaced => {
                has_replaced = true;
                report.line("replaced", edit.path);
            }
            Ok(()) => report.line("updated", edit.path),
            Err(error) => {
                failed = true;
                report.problem(edit.path, &error);
                match before.get(edit.path) {
                    Some(record) => state.set(edit.path, record.clone()),
                    None => state.unset(edit.path),
                }
            }
        }
    }
    if failed && !dry_run {
        state.finish(&root)?;
    }

    if has_replaced {
        report.note(&format!(
            "Replaced files had a `{NAME}` entry with settings that mapout does not write."
        ));
    }
    let foreign = foreign_files(&root);
    if !foreign.is_empty() {
        report.note(&format!(
            "{OWN_FOLDER} has files that mapout did not write, check them: {}",
            foreign.join(", ")
        ));
    }
    if !machine_specific.is_empty() {
        report.note(&format!(
            "These files hold paths on this machine, so do not commit them: {}",
            machine_specific.join(", ")
        ));
    }
    report.note("Codex reads .codex/config.toml only in projects you have trusted.");
    Ok(report.text)
}

/// Takes out what [`init`] added and nothing else.
pub fn remove(root: &Path, dry_run: bool) -> Result<String> {
    let root = checked_root(root)?;
    let mut state = State::load(&root)?;
    let mut report = Report::new("remove", dry_run);
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();

    // The link itself would go, not what it leads to.
    for path in [INDEX, ".mapout/seen.bin", ".mapout/nav.bin"] {
        let index = root.join(path);
        if is_real_dir(&root.join(".mapout"))
            && fs::symlink_metadata(&index).is_ok_and(|m| !m.is_dir())
        {
            if !dry_run {
                fs::remove_file(&index).context(path)?;
            }
            report.line("deleted", path);
        }
    }
    for target in &TARGETS {
        let record = state.get(target.path).cloned();
        let done = locate(&root, target.path).and_then(|real| {
            if !seen.insert(real.clone()) {
                return Ok(None);
            }
            let Some(old) = read(&real)? else {
                return Ok(None);
            };
            let Some(new) = take_out(target.kind, &old, record.as_ref())? else {
                return Ok(None);
            };
            let edit = Edit {
                path: target.path,
                real,
                old: Some(old),
                new,
                replaced: false,
            };
            apply(&edit, dry_run)?;
            Ok(Some(edit.new.is_none()))
        });
        match done {
            Ok(changed) => {
                match changed {
                    Some(true) => report.line("deleted", target.path),
                    Some(false) => report.line("restored", target.path),
                    None => {}
                }
                if let Some(record) = record {
                    dirs.extend(parents(target.path).filter(|dir| record.dirs.contains(dir)));
                }
                state.unset(target.path);
            }
            Err(error) => report.problem(target.path, &error),
        }
    }

    if report.lines == 0 {
        report.text.push_str("  nothing to remove\n");
    }
    if !dry_run {
        dirs.sort_by_key(|dir| std::cmp::Reverse(dir.len()));
        dirs.dedup();
        for dir in dirs {
            // Fails when the folder is not empty, and then it must stay.
            let _ = fs::remove_dir(root.join(dir));
        }
        state.finish(&root)?;
        remove_empty_folder(&root)?;
    }
    Ok(report.text)
}

/// `.mapout/` itself, once only the `.gitignore` that mapout wrote is in it.
fn remove_empty_folder(root: &Path) -> Result<()> {
    let dir = root.join(".mapout");
    let ignore = root.join(IGNORE);
    let is_file = fs::symlink_metadata(&ignore).is_ok_and(|m| m.is_file());
    let is_ours = || read(&ignore).is_ok_and(|text| text.as_deref() == Some("*\n"));
    if is_real_dir(&dir) && is_file && is_ours() && fs::read_dir(&dir)?.count() == 1 {
        fs::remove_file(ignore).context(IGNORE)?;
        // Fails when something was just added, and then it must stay.
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

struct Report {
    text: String,
    lines: usize,
}

impl Report {
    fn new(verb: &str, dry_run: bool) -> Self {
        let suffix = if dry_run {
            " (dry run, nothing written)"
        } else {
            ""
        };
        Report {
            text: format!("mapout {verb}{suffix}\n"),
            lines: 0,
        }
    }

    fn line(&mut self, what: &str, path: &str) {
        self.text.push_str(&format!("  {what:<10} {path}\n"));
        self.lines += 1;
    }

    fn problem(&mut self, path: &str, error: &anyhow::Error) {
        self.line("left alone", &format!("{path}: {error:#}"));
    }

    fn note(&mut self, text: &str) {
        self.text.push_str(&format!("Note: {text}\n"));
    }
}

// ---- root, server and paths ----

fn checked_root(root: &Path) -> Result<PathBuf> {
    let real = root
        .canonicalize()
        .with_context(|| format!("cannot open {}", root.display()))?;
    if !real.is_dir() {
        bail!("{} is not a folder", root.display());
    }
    // In the home folder these files would be the user's global settings.
    for name in ["HOME", "USERPROFILE"] {
        let home = std::env::var_os(name).map(PathBuf::from);
        if home.and_then(|h| h.canonicalize().ok()).as_ref() == Some(&real) {
            bail!("this is your home folder; run mapout init inside a project");
        }
    }
    Ok(real)
}

/// Where the mapout program is.
enum Program {
    OnPath,
    /// At `.mapout/bin/` in the project, where install.sh puts it.
    InProject,
    Elsewhere(String),
}

impl Program {
    fn find(root: &Path) -> Result<Program> {
        if on_path() {
            return Ok(Program::OnPath);
        }
        let exe = std::env::current_exe().context("cannot find the mapout program")?;
        let own = root.join(project_program()).canonicalize().ok();
        if own.is_some() && own == exe.canonicalize().ok() {
            return Ok(Program::InProject);
        }
        Ok(Program::Elsewhere(plain_path(&exe)?))
    }
}

/// The program inside a project, relative to the root.
fn project_program() -> String {
    format!(".mapout/bin/{NAME}{}", std::env::consts::EXE_SUFFIX)
}

/// Claude Code names no folder where it reads the config, and may start in a
/// subfolder. This finds the project and stays the same on every machine. Git
/// refuses to store a `.git`, so with that marker nothing committed in a
/// subfolder can pass for the project.
#[cfg(unix)]
fn upwards(marker: &str) -> String {
    format!(
        "until [ -e {marker} ] || [ \"$PWD\" = / ]; do cd ..; done; exec .mapout/bin/mapout mcp --root ."
    )
}

#[cfg(unix)]
fn from_subfolder(place: Root, program: &Program, root: &Path) -> Option<Server> {
    let is_claude = matches!(place, Root::Placeholder(name) if name.contains("CLAUDE"));
    let marker = match root.join(".git").exists() {
        true => ".git",
        false => ".mcp.json",
    };
    (is_claude && matches!(program, Program::InProject)).then(|| Server {
        command: "sh".into(),
        args: vec!["-c".into(), upwards(marker)],
    })
}

#[cfg(not(unix))]
fn from_subfolder(_: Root, _: &Program, _: &Path) -> Option<Server> {
    None
}

fn server_for(place: Root, program: &Program, root: &Path, folder: &str) -> Server {
    if let Some(server) = from_subfolder(place, program, root) {
        return server;
    }
    // A session can start in a subfolder. mapout then looks for the closest
    // `.git` or `.mapout`; only `.git` is there in everyone's copy. And only a
    // program on PATH can be named without knowing the folder.
    let finds_root = matches!(program, Program::OnPath) && root.join(".git").exists();
    let base = match place {
        Root::Placeholder(name) => Some(name),
        Root::Session if finds_root => None,
        Root::Session | Root::Absolute => Some(folder),
    };
    let command = match program {
        Program::OnPath => NAME.to_string(),
        Program::InProject => format!("{}/{}", base.unwrap_or(folder), project_program()),
        Program::Elsewhere(path) => path.clone(),
    };
    let mut args = vec!["mcp".to_string()];
    if let Some(base) = base {
        args.extend(["--root".to_string(), base.to_string()]);
    }
    Server { command, args }
}

impl Server {
    fn is_machine_specific(&self, program: &Program, folder: &str) -> bool {
        matches!(program, Program::Elsewhere(_)) || self.args.iter().any(|a| a == folder)
    }

    /// The whole entry that `init` writes, with nothing left out.
    fn entry(&self, kind: Kind) -> Value {
        let mut entry = json!({"command": self.command, "args": self.args});
        if kind == (Kind::Json { typed: true }) {
            entry["type"] = json!("stdio");
        }
        entry
    }

    fn from_entry(entry: &Value) -> Option<Server> {
        let args = entry.get("args")?.as_array()?.iter();
        Some(Server {
            command: entry.get("command")?.as_str()?.to_string(),
            args: args
                .map(|a| a.as_str().map(str::to_string))
                .collect::<Option<_>>()?,
        })
    }

    /// Whether `init` could have written this, here or on another machine.
    fn looks_like_ours(&self) -> bool {
        let program = self.command.rsplit(['/', '\\']).next().unwrap_or_default();
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        #[cfg(unix)]
        if self.command == "sh"
            && [".git", ".mcp.json"]
                .iter()
                .any(|m| args == ["-c", &upwards(m)])
        {
            return true;
        }
        program.strip_suffix(".exe").unwrap_or(program) == NAME
            && matches!(args[..], ["mcp"] | ["mcp", "--root", _])
    }
}

fn on_path() -> bool {
    let file = format!("{NAME}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.is_absolute() && is_executable(&dir.join(&file)))
    })
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

/// The path as text, without the `\\?\` that Windows puts before `C:\`.
fn plain_path(path: &Path) -> Result<String> {
    let text = path
        .to_str()
        .with_context(|| format!("{} is not valid UTF-8", path.display()))?;
    Ok(match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => text.to_string(),
    })
}

/// The real location of `relative`. Fails if a symbolic link leads out of `root`.
fn locate(root: &Path, relative: &str) -> Result<PathBuf> {
    let mut current = root.to_path_buf();
    for part in Path::new(relative).components() {
        let Component::Normal(part) = part else {
            bail!("unexpected path");
        };
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(_) => {
                current = current
                    .canonicalize()
                    .context("a symbolic link that leads nowhere")?;
                if !current.starts_with(root) {
                    bail!("a symbolic link leads outside the project");
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(current)
}

/// The folders above `relative`, deepest first.
fn parents(relative: &'static str) -> impl Iterator<Item = String> {
    Path::new(relative)
        .ancestors()
        .skip(1)
        .filter_map(Path::to_str)
        .filter(|dir| !dir.is_empty())
        .map(str::to_string)
}

/// Files in our own folder that an agent may load although we did not write
/// them.
fn foreign_files(root: &Path) -> Vec<String> {
    let folder = locate(root, OWN_FOLDER).and_then(|dir| Ok(fs::read_dir(dir)?));
    let entries = folder.into_iter().flatten();
    let names = entries.flatten().map(|e| e.file_name());
    let mut names: Vec<String> = names
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| {
            !TARGETS
                .iter()
                .any(|t| t.path == format!("{OWN_FOLDER}/{name}"))
        })
        .collect();
    names.sort();
    names.truncate(5);
    names
}

fn missing_dirs(root: &Path, relative: &'static str) -> Vec<String> {
    parents(relative)
        .filter(|dir| !root.join(dir).exists())
        .collect()
}

// ---- reading and writing ----

fn read(path: &Path) -> Result<Option<String>> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !meta.is_file() {
        bail!("not a regular file");
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        bail!("larger than {} MB", MAX_FILE / 1_000_000);
    }
    let text = String::from_utf8(bytes).map_err(|_| anyhow!("not valid UTF-8"))?;
    Ok(Some(text))
}

fn apply(edit: &Edit, dry_run: bool) -> Result<()> {
    // Renaming over a read-only file would work, but it was protected on purpose.
    if edit.old.is_some() && fs::metadata(&edit.real)?.permissions().readonly() {
        bail!("the file is read-only");
    }
    if dry_run {
        return Ok(());
    }
    if read(&edit.real)? != edit.old {
        bail!("the file changed while mapout was running; run it again");
    }
    match &edit.new {
        Some(text) => write(&edit.real, text),
        None => Ok(fs::remove_file(&edit.real)?),
    }
}

/// Writes a temporary file next to `path` and renames it over `path`.
fn write(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().context("no parent folder")?;
    let name = path
        .file_name()
        .context("no file name")?
        .to_string_lossy()
        .into_owned();
    fs::create_dir_all(dir)?;
    let temporary = dir.join(format!(".{name}.mapout-{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .write(true)
        .create_new(true)
        .open(&temporary)
        .context("cannot write next to the file")?;
    let written = (|| {
        if let Ok(meta) = fs::metadata(path) {
            file.set_permissions(meta.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    Ok(written?)
}

// ---- state ----

impl State {
    fn load(root: &Path) -> Result<State> {
        let real = locate(root, STATE).context(".mapout")?;
        let Some(text) = read(&real).context(STATE)? else {
            return Ok(State::default());
        };
        Self::parse(&text)
            .with_context(|| format!("{STATE} is damaged; delete it and run this again"))
    }

    fn parse(text: &str) -> Option<State> {
        let value: Value = serde_json::from_str(text).ok()?;
        let strings = |value: &Value| -> Option<Vec<String>> {
            let items = value.as_array()?.iter();
            items.map(|s| s.as_str().map(str::to_string)).collect()
        };
        let mut state = State {
            made_dir: value.get("made_dir")?.as_bool()?,
            made_ignore: value.get("made_ignore")?.as_bool()?,
            files: Vec::new(),
        };
        let files = value.get("files")?.as_object()?;
        // Only known paths are used: this file could come from someone else.
        for target in &TARGETS {
            if let Some(entry) = files.get(target.path) {
                let record = Record {
                    created: entry.get("created")?.as_bool()?,
                    dirs: strings(entry.get("dirs")?)?,
                    inserted: entry.get("inserted")?.as_str()?.to_string(),
                };
                state.files.push((target.path, record));
            }
        }
        Some(state)
    }

    fn save(&mut self, root: &Path) -> Result<()> {
        let ignore = locate(root, IGNORE)?;
        self.made_dir |= !root.join(".mapout").exists();
        if !ignore.exists() {
            write(&ignore, "*\n").context(IGNORE)?;
            self.made_ignore = true;
        }
        let files: Map<String, Value> = self
            .files
            .iter()
            .map(|(path, r)| {
                let entry = json!({
                    "created": r.created,
                    "dirs": r.dirs,
                    "inserted": r.inserted,
                });
                (path.to_string(), entry)
            })
            .collect();
        let value = json!({
            "made_dir": self.made_dir,
            "made_ignore": self.made_ignore,
            "files": files,
        });
        write(&locate(root, STATE)?, &format!("{value:#}\n")).context(STATE)
    }

    /// Saves what is left, or deletes the state when nothing is.
    fn finish(&mut self, root: &Path) -> Result<()> {
        if !self.files.is_empty() {
            return self.save(root);
        }
        let file = locate(root, STATE)?;
        if !file.exists() {
            return Ok(());
        }
        fs::remove_file(&file).context(STATE)?;
        let dir = root.join(".mapout");
        // An index or a program in there still needs the .gitignore.
        let alone = fs::read_dir(&dir)?.count() == 1;
        if self.made_ignore && alone {
            let ignore = locate(root, IGNORE)?;
            if read(&ignore).is_ok_and(|text| text.as_deref() == Some("*\n")) {
                fs::remove_file(ignore).context(IGNORE)?;
            }
        }
        if self.made_dir {
            // Fails when the folder is not empty, and then it must stay.
            let _ = fs::remove_dir(dir);
        }
        Ok(())
    }

    fn get(&self, path: &str) -> Option<&Record> {
        self.files.iter().find(|(p, _)| *p == path).map(|(_, r)| r)
    }

    fn set(&mut self, path: &'static str, record: Record) {
        match self.files.iter_mut().find(|(p, _)| *p == path) {
            Some((_, old)) => *old = record,
            None => self.files.push((path, record)),
        }
    }

    fn unset(&mut self, path: &str) {
        self.files.retain(|(p, _)| *p != path);
    }
}

// ---- adding and taking out ----

/// The new text of a file and its record, or `None` if it is already right.
fn add(
    target: &Target,
    old: Option<&str>,
    record: Option<&Record>,
    server: &Server,
) -> Result<Option<Added>> {
    let kind = target.kind;
    let is_own = Path::new(target.path).starts_with(OWN_FOLDER);
    if let Some(text) = old.filter(|_| is_own) {
        let Some(mut added) = add(target, None, record, server)?.filter(|a| a.text != text) else {
            return Ok(None);
        };
        // Text for another place or from another version is ours too.
        added.replaced = record.is_none_or(|r| r.inserted != text);
        return Ok(Some(added));
    }
    let created = old.is_none() || record.is_some_and(|r| r.created);
    let text = old.unwrap_or("");
    let body = text.strip_prefix(BOM).unwrap_or(text);
    let bom = &text[..text.len() - body.len()];
    let fresh = |body: &str, at: usize, inserted: String, replaced: bool| Added {
        text: format!("{bom}{}{inserted}{}", &body[..at], &body[at..]),
        record: Record {
            created,
            dirs: record.map(|r| r.dirs.clone()).unwrap_or_default(),
            inserted,
        },
        replaced,
    };

    match kind {
        Kind::Own(content) => Ok(Some(fresh(body, 0, content.to_string(), false))),
        Kind::Block => {
            let block = BLOCK.replace('\n', newline(body));
            let Some(span) = block_span(body)? else {
                let (at, inserted) = append(body, &block);
                return Ok(Some(fresh(body, at, inserted, false)));
            };
            let current = &body[span.clone()];
            if current == block {
                return Ok(None);
            }
            // Text between the markers is ours to bring up to date.
            let mut record = record.cloned().unwrap_or_default();
            record.inserted = record.inserted.replacen(current, &block, 1);
            let text = format!("{bom}{}{block}{}", &body[..span.start], &body[span.end..]);
            Ok(Some(Added {
                text,
                record,
                replaced: false,
            }))
        }
        Kind::Json { .. } | Kind::Toml => {
            let before = parse(kind, body)?;
            let insert = |body: &str, replaced: bool| -> Result<Added> {
                let (at, inserted) = match kind {
                    Kind::Json { typed } => json_insertion(body, server, typed)?,
                    _ => toml_insertion(body, server)?,
                };
                let added = fresh(body, at, inserted, replaced);
                check(kind, &before, &added.text, Some(server))?;
                Ok(added)
            };
            let Some(entry) = entry(kind, &before) else {
                return Ok(Some(insert(body, false)?));
            };
            // Readers differ in which one of several entries they take.
            let has_more = cut(kind, body)
                .and_then(|rest| Ok(self::entry(kind, &parse(kind, &rest)?).is_some()));
            let is_single = !has_more.unwrap_or(false);
            if is_single && *entry == server.entry(kind) {
                return Ok(None);
            }
            let replace = || {
                let mut rest = body.to_string();
                for _ in 0..10 {
                    if self::entry(kind, &parse(kind, &rest)?).is_none() {
                        return Ok(Some(insert(&rest, true)?));
                    }
                    rest = cut(kind, &rest)?;
                }
                bail!("it has several `{NAME}` servers; delete them by hand");
            };
            // Anything but our own keys could change what is run, such as `env`.
            let current = Server::from_entry(entry)
                .filter(|s| is_single && s.looks_like_ours() && *entry == s.entry(kind));
            let Some(current) = current else {
                return replace();
            };
            // Ours, but from an earlier version, another place or another machine.
            let update = |text: &str| {
                text.replacen(
                    &command_text(kind, &current),
                    &command_text(kind, server),
                    1,
                )
                .replacen(&args_text(kind, &current), &args_text(kind, server), 1)
            };
            let span = entry_spans(kind, body)?
                .into_iter()
                .next()
                .context("cannot find the entry")?;
            let text = format!(
                "{bom}{}{}{}",
                &body[..span.start],
                update(&body[span.clone()]),
                &body[span.end..]
            );
            // Written in another layout, so not by us.
            if check(kind, &before, &text, Some(server)).is_err() {
                return replace();
            }
            let mut record = record.cloned().unwrap_or_default();
            record.inserted = update(&record.inserted);
            Ok(Some(Added {
                text,
                record,
                replaced: false,
            }))
        }
    }
}

/// `None`: nothing of ours is in there. `Some(None)`: delete the file.
fn take_out(kind: Kind, text: &str, record: Option<&Record>) -> Result<Option<Option<String>>> {
    let created = record.is_some_and(|r| r.created);
    if let Kind::Own(content) = kind {
        return match created {
            true if content == text => Ok(Some(None)),
            true => bail!("it was edited after init; delete it by hand"),
            false => Ok(None),
        };
    }
    let body = text.strip_prefix(BOM).unwrap_or(text);
    let bom = &text[..text.len() - body.len()];
    let before = match kind {
        Kind::Block if block_span(body)?.is_none() => return Ok(None),
        Kind::Block => Value::Null,
        _ => {
            let value = parse(kind, body)?;
            let Some(entry) = entry(kind, &value) else {
                return Ok(None);
            };
            // Without a record, only an entry of our own shape is ours.
            let args = entry.get("args").and_then(Value::as_array);
            let shape = args.and_then(|a| a.first()).and_then(Value::as_str) == Some("mcp")
                || Server::from_entry(entry).is_some_and(|s| s.looks_like_ours());
            if record.is_none() && !shape {
                return Ok(None);
            }
            value
        }
    };
    let fits = |rest: &str| match kind {
        Kind::Block => !rest.contains(BLOCK_START),
        _ => check(kind, &before, rest, None).is_ok(),
    };
    // The record may come from someone else, so it only decides about the space
    // around what is known to be ours.
    let is_ours = |inserted: &str| match kind {
        Kind::Block => block_span(body)
            .is_ok_and(|span| span.is_some_and(|span| inserted.trim() == &body[span])),
        Kind::Toml => !inserted.contains('#'),
        _ => blank_comments(inserted) == inserted,
    };

    let exact = record
        .map(|r| r.inserted.as_str())
        .filter(|inserted| !inserted.is_empty() && body.matches(inserted).count() == 1)
        .filter(|inserted| is_ours(inserted))
        .map(|inserted| body.replacen(inserted, "", 1))
        .filter(|rest| fits(rest));
    let rest = match exact {
        Some(rest) => rest,
        // Edited since: take the entry out by its position instead.
        None => {
            let rest = cut(kind, body)?;
            if !fits(&rest) {
                bail!("cannot take the entry out safely; remove `{NAME}` by hand");
            }
            rest
        }
    };
    let empty = rest.trim().is_empty()
        || matches!(kind, Kind::Json { .. })
            && blank_comments(&rest) == rest
            && parse(kind, &rest).is_ok_and(|v| without_entry(kind, v) == json!({}));
    if created && empty {
        return Ok(Some(None));
    }
    Ok(Some(Some(format!("{bom}{rest}"))))
}

fn newline(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Where and what to insert to put `block` last. A missing final newline stays
/// missing.
fn append(body: &str, block: &str) -> (usize, String) {
    let nl = newline(body);
    let inserted = if body.is_empty() || body.ends_with(&format!("{nl}{nl}")) {
        format!("{block}{nl}")
    } else if body.ends_with('\n') {
        format!("{nl}{block}{nl}")
    } else {
        format!("{nl}{nl}{block}")
    };
    (body.len(), inserted)
}

/// From our start marker to our end marker. Of several start markers the last
/// one counts, so that text between them stays.
fn block_span(body: &str) -> Result<Option<Range<usize>>> {
    let Some(first) = body.find(BLOCK_START) else {
        return Ok(None);
    };
    let end = body[first..]
        .find(BLOCK_END)
        .map(|at| first + at)
        .with_context(|| format!("`{BLOCK_END}` is missing"))?;
    let start = body[..end].rfind(BLOCK_START).unwrap_or(first);
    Ok(Some(start..end + BLOCK_END.len()))
}

/// Takes our part out by position, for when the recorded text is not there.
fn cut(kind: Kind, body: &str) -> Result<String> {
    let mut rest = body.to_string();
    if kind == Kind::Block {
        while let Some(span) = block_span(&rest)? {
            rest.replace_range(whole_lines(&rest, span), "");
        }
        return Ok(rest);
    }
    let mut spans = entry_spans(kind, body)?;
    spans.sort_by_key(|span| std::cmp::Reverse(span.start));
    for span in spans {
        let range = if body[span.clone()].starts_with('[') {
            whole_lines(body, span)
        } else {
            with_comma(body, span)
        };
        rest.replace_range(range, "");
    }
    Ok(rest)
}

/// `span` up to the end of its last line, plus one empty line before it.
fn whole_lines(text: &str, span: Range<usize>) -> Range<usize> {
    let end = text[span.end..]
        .find('\n')
        .map_or(text.len(), |i| span.end + i + 1);
    let before = &text[..span.start];
    let start = ["\r\n", "\n"]
        .iter()
        .find(|nl| before.ends_with(&nl.repeat(2)))
        .map_or(span.start, |nl| span.start - nl.len());
    start..end
}

/// `span` plus the comma that separated it from its neighbour.
fn with_comma(text: &str, span: Range<usize>) -> Range<usize> {
    let after = &text[span.end..];
    let gap = after.len() - after.trim_start().len();
    let before = text[..span.start].trim_end();
    if after[gap..].starts_with(',') {
        before.len()..span.end + gap + 1
    } else if before.ends_with(',') {
        before.len() - 1..span.end
    } else {
        before.len()..span.end
    }
}

// ---- what both config formats share ----

fn servers_key(kind: Kind) -> &'static str {
    if kind == Kind::Toml {
        "mcp_servers"
    } else {
        "mcpServers"
    }
}

fn parse(kind: Kind, body: &str) -> Result<Value> {
    let value = if kind == Kind::Toml {
        let document = parse_toml(body)?;
        table_value(document.as_table())
    } else {
        let blanked = blank_comments(body);
        if body.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&blanked)
            .map_err(|e| anyhow!("not valid JSON (line {}, column {})", e.line(), e.column()))?
    };
    let Some(top) = value.as_object() else {
        bail!("not a JSON object");
    };
    if top.get(servers_key(kind)).is_some_and(|v| !v.is_object()) {
        bail!("`{}` is not a table of servers", servers_key(kind));
    }
    Ok(value)
}

fn entry(kind: Kind, value: &Value) -> Option<&Value> {
    value.get(servers_key(kind))?.get(NAME)
}

fn without_entry(kind: Kind, mut value: Value) -> Value {
    let key = servers_key(kind);
    if let Some(servers) = value.get_mut(key).and_then(Value::as_object_mut) {
        servers.remove(NAME);
        if servers.is_empty()
            && let Some(top) = value.as_object_mut()
        {
            top.remove(key);
        }
    }
    value
}

/// Makes sure that an edit changed our entry and nothing else.
fn check(kind: Kind, before: &Value, new: &str, server: Option<&Server>) -> Result<()> {
    let after = parse(kind, new.strip_prefix(BOM).unwrap_or(new))?;
    let entry_right = match (entry(kind, &after), server) {
        (Some(entry), Some(server)) => *entry == server.entry(kind),
        (None, None) => true,
        _ => false,
    };
    if !entry_right || without_entry(kind, before.clone()) != without_entry(kind, after) {
        bail!("cannot edit this layout safely; edit `{NAME}` by hand");
    }
    Ok(())
}

/// A string that is valid in both JSON and TOML.
fn quoted(text: &str) -> String {
    Value::from(text).to_string()
}

fn command_text(kind: Kind, server: &Server) -> String {
    let value = quoted(&server.command);
    match kind {
        Kind::Toml => format!("command = {value}"),
        _ => format!("\"command\": {value}"),
    }
}

fn args_text(kind: Kind, server: &Server) -> String {
    let values: Vec<String> = server.args.iter().map(|a| quoted(a)).collect();
    let values = values.join(", ");
    match kind {
        Kind::Toml => format!("args = [{values}]"),
        _ => format!("\"args\": [{values}]"),
    }
}

/// Where our entry is. The first range holds the command and its arguments.
fn entry_spans(kind: Kind, body: &str) -> Result<Vec<Range<usize>>> {
    if kind == Kind::Toml {
        return toml_spans(body);
    }
    let blanked = blank_comments(body);
    let find = |open: usize, key: &str| {
        let (members, _) = members(&blanked, open);
        members.into_iter().rfind(|m| m.key == key)
    };
    let member = blanked
        .find('{')
        .and_then(|open| find(open, servers_key(kind)))
        .and_then(|servers| find(servers.value.start, NAME))
        .context("cannot find the entry")?;
    Ok(std::iter::once(member.start..member.value.end).collect())
}

// ---- JSON ----

struct Member {
    key: String,
    start: usize,
    value: Range<usize>,
}

/// The same text with comments turned into spaces, so that offsets still fit.
fn blank_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let (length, comment) = if first == '"' {
            (string_length(rest), false)
        } else if rest.starts_with("//") {
            (rest.find(['\r', '\n']).unwrap_or(rest.len()), true)
        } else if let Some(inner) = rest.strip_prefix("/*") {
            (inner.find("*/").map_or(rest.len(), |i| i + 4), true)
        } else {
            (first.len_utf8(), false)
        };
        if comment {
            out.extend(std::iter::repeat_n(' ', length));
        } else {
            out.push_str(&rest[..length]);
        }
        rest = &rest[length..];
    }
    out
}

/// Length of the string literal that `text` starts with, quotes included.
fn string_length(text: &str) -> usize {
    let mut escaped = false;
    for (i, byte) in text.bytes().enumerate().skip(1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return i + 1,
            _ => {}
        }
    }
    text.len()
}

/// The members of the object that opens at `open`, and where it closes. `text`
/// has been checked to be valid JSON without comments.
fn members(text: &str, open: usize) -> (Vec<Member>, usize) {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut start = None;
    let mut key: Option<(usize, String)> = None;
    let mut value: Option<Range<usize>> = None;
    let mut depth = 0usize;
    let mut i = open + 1;
    while i < bytes.len() {
        let length = if bytes[i] == b'"' {
            string_length(&text[i..])
        } else {
            1
        };
        let closing = depth == 0 && bytes[i] == b'}';
        if depth == 0 && (closing || bytes[i] == b',') {
            if let (Some((start, key)), Some(value)) = (key.take(), value.take()) {
                found.push(Member { key, start, value });
            }
            if closing {
                return (found, i);
            }
        } else if depth == 0 && bytes[i] == b':' && key.is_none() {
            key = start.take().map(|r: Range<usize>| {
                (r.start, serde_json::from_str(&text[r]).unwrap_or_default())
            });
        } else if !bytes[i].is_ascii_whitespace() {
            match bytes[i] {
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
            let slot = if key.is_none() {
                &mut start
            } else {
                &mut value
            };
            let from = slot.as_ref().map_or(i, |r| r.start);
            *slot = Some(from..i + length);
        }
        i += length;
    }
    (found, text.len())
}

fn json_insertion(body: &str, server: &Server, typed: bool) -> Result<(usize, String)> {
    let kind = Kind::Json { typed };
    let nl = newline(body);
    let mut lines = vec![command_text(kind, server), args_text(kind, server)];
    if typed {
        lines.insert(0, "\"type\": \"stdio\"".to_string());
    }
    let object = |key: &str, lines: &[String], layout: Option<(&str, &str)>| match layout {
        None => format!("\"{key}\": {{{}}}", lines.join(", ")),
        Some((indent, unit)) => {
            let inner = format!("{nl}{indent}{unit}");
            let lines = lines.join(&format!(",{inner}"));
            format!("\"{key}\": {{{inner}{lines}{nl}{indent}}}")
        }
    };
    let whole = |layout: Option<(&str, &str)>| {
        let deeper = layout.map(|(indent, unit)| (format!("{indent}{unit}"), unit));
        let inner = deeper
            .as_ref()
            .map(|(indent, unit)| (indent.as_str(), *unit));
        object("mcpServers", &[object(NAME, &lines, inner)], layout)
    };

    if body.trim().is_empty() {
        let text = format!("{{{nl}  {}{nl}}}{nl}", whole(Some(("  ", "  "))));
        return Ok((body.len(), text));
    }
    let blanked = blank_comments(body);
    let top = blanked.find('{').context("not a JSON object")?;
    let (top_members, _) = members(&blanked, top);
    let unit = top_members
        .first()
        .and_then(|m| own_line_indent(body, top, m.start))
        .filter(|indent| !indent.is_empty())
        .unwrap_or("  ");
    let servers = top_members.iter().rfind(|m| m.key == "mcpServers");
    let open = servers.map_or(top, |m| m.value.start);
    let render = |indent: Option<&str>| {
        let layout = indent.map(|indent| (indent, unit));
        match servers {
            Some(_) => object(NAME, &lines, layout),
            None => whole(layout),
        }
    };

    let (inside, close) = members(&blanked, open);
    // After a comment that shares the line with the brace.
    let line_end = blanked[open..close].find('\n').map(|i| {
        let end = open + i;
        end - usize::from(blanked[..end].ends_with('\r'))
    });
    Ok(match (inside.first(), line_end) {
        (Some(first), Some(at)) if at < first.start => {
            let indent = own_line_indent(body, open, first.start).unwrap_or(unit);
            (at, format!("{nl}{indent}{},", render(Some(indent))))
        }
        (Some(first), _) => (first.start, format!("{}, ", render(None))),
        (None, line_end) => {
            let outer = leading_space(body, open);
            let indent = format!("{outer}{unit}");
            let member = format!("{nl}{indent}{}", render(Some(&indent)));
            match line_end {
                Some(at) => (at, member),
                None => (close, format!("{member}{nl}{outer}")),
            }
        }
    })
}

/// The indentation of `at`, if a line break separates it from `open`.
fn own_line_indent(body: &str, open: usize, at: usize) -> Option<&str> {
    body[open..at]
        .contains('\n')
        .then(|| leading_space(body, at))
}

fn leading_space(body: &str, at: usize) -> &str {
    let line = body[..at].rfind('\n').map_or(0, |i| i + 1);
    let text = &body[line..at];
    &text[..text.len() - text.trim_start().len()]
}

// ---- TOML ----

fn parse_toml(body: &str) -> Result<Document<&str>> {
    Document::parse(body).map_err(|error| {
        // The library's own message quotes the line, which may hold a secret.
        let at = error.span().map_or(0, |span| span.start);
        let line = body.bytes().take(at).filter(|b| *b == b'\n').count() + 1;
        anyhow!("not valid TOML (line {line})")
    })
}

fn table_value(table: &dyn TableLike) -> Value {
    let entries = table.iter();
    Value::Object(
        entries
            .map(|(k, v)| (k.to_string(), item_value(v)))
            .collect(),
    )
}

fn item_value(item: &Item) -> Value {
    if let Some(table) = item.as_table_like() {
        table_value(table)
    } else if let Some(tables) = item.as_array_of_tables() {
        tables.iter().map(|t| table_value(t)).collect()
    } else if let Some(array) = item.as_array() {
        let items = array.iter();
        items.map(|v| item_value(&Item::Value(v.clone()))).collect()
    } else if let Some(text) = item.as_str() {
        Value::from(text)
    } else if let Some(flag) = item.as_bool() {
        Value::from(flag)
    } else {
        // Numbers and dates only need to be comparable.
        json!({ "other": item.to_string().trim() })
    }
}

fn toml_insertion(body: &str, server: &Server) -> Result<(usize, String)> {
    let command = command_text(Kind::Toml, server);
    let args = args_text(Kind::Toml, server);
    let document = parse_toml(body)?;
    let inline = document.get("mcp_servers").and_then(Item::as_inline_table);
    if let Some(table) = inline {
        let at = table.span().context("cannot find `mcp_servers`")?.start + 1;
        let end = if table.is_empty() { " " } else { "," };
        let text = format!(" {NAME} = {{ {command}, {args} }}{end}");
        return Ok((at, text));
    }
    let nl = newline(body);
    let block = format!("[mcp_servers.{NAME}]{nl}{command}{nl}{args}");
    Ok(append(body, &block))
}

fn toml_spans(body: &str) -> Result<Vec<Range<usize>>> {
    /// One range per `[header]`, each up to its last value.
    fn collect(item: &Item, spans: &mut Vec<Range<usize>>) {
        let Some(table) = item.as_table() else {
            return;
        };
        // `[a.b.c]` makes tables for `a` and `b` that have no header of their own.
        if let Some(header) = table.span().filter(|_| !table.is_implicit()) {
            let values = table.iter().filter_map(|(_, child)| child.as_value());
            let end = values.filter_map(|v| v.span()).map(|s| s.end).max();
            spans.push(header.start..end.unwrap_or(header.end).max(header.end));
        }
        table.iter().for_each(|(_, child)| collect(child, spans));
    }
    let document = parse_toml(body)?;
    let servers = document.get("mcp_servers").context("no `mcp_servers`")?;
    let mut spans = Vec::new();
    let pair = servers
        .as_table_like()
        .and_then(|table| table.get_key_value(NAME))
        .context("cannot find the entry")?;
    if let (key, Item::Value(value)) = pair
        && let (Some(key), Some(value)) = (key.span(), value.span())
    {
        spans.push(key.start..value.end);
    } else if let Some(item) = servers.get(NAME) {
        collect(item, &mut spans);
    }
    if spans.is_empty() {
        bail!("cannot edit this layout safely; edit `{NAME}` by hand");
    }
    Ok(spans)
}
