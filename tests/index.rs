//! The index always describes the files as they are now, whatever happens to
//! the files, to the index itself, or to other processes using it.

mod common;

#[cfg(unix)]
use common::Project;
use common::project;
use mapout::{Engine, FindOptions, RefreshStats};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::time::Instant;
use std::time::{Duration, SystemTime};

const BIN: &str = env!("CARGO_BIN_EXE_mapout");
/// Longer than the time in which a file's metadata is not relied on.
#[cfg(unix)]
const SETTLED: Duration = Duration::from_millis(2200);

fn names(engine: &Engine) -> Vec<String> {
    let files = engine.files().iter();
    let mut names: Vec<String> = files
        .flat_map(|f| (0..f.defs.len()).map(|d| f.def_name(d as u32).to_string()))
        .collect();
    names.sort();
    names
}

fn paths(engine: &Engine) -> Vec<&str> {
    engine.files().iter().map(|f| f.path.as_str()).collect()
}

/// Opens the project anew, as a new process would.
fn reopen(root: &Path) -> (Engine, RefreshStats) {
    let mut engine = Engine::open(root).expect("open");
    let stats = engine.refresh().expect("refresh");
    (engine, stats)
}

fn index_file(root: &Path) -> PathBuf {
    root.join(".mapout/index.bin")
}

/// Replaces a file's content and puts its modification time back.
fn sneak(file: &Path, content: &str) {
    let before = fs::metadata(file).expect("metadata");
    assert_eq!(before.len(), content.len() as u64, "sizes must match");
    fs::write(file, content).expect("write");
    let out = File::options().write(true).open(file).expect("open");
    out.set_modified(before.modified().expect("time"))
        .expect("set time");
}

fn run(root: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(BIN)
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("run");
    let text = [out.stdout, out.stderr].concat();
    (
        out.status.success(),
        String::from_utf8(text).expect("UTF-8"),
    )
}

fn find(engine: &mut Engine, name: &str) -> Result<String, String> {
    let options = FindOptions {
        body: false,
        guesses: false,
        limit: 600,
    };
    engine.find(name, options).map_err(|e| format!("{e:#}"))
}

#[test]
fn edits_of_the_same_size_with_the_old_time_are_noticed_at_once() {
    let p = project("=== a.py\ndef aaa(): pass\n");
    let file = p.root().join("a.py");
    let (mut kept, _) = reopen(p.root());
    for i in 0..60 {
        let (text, name) = match i % 2 {
            0 => ("def bbb(): pass\n", "bbb"),
            _ => ("def aaa(): pass\n", "aaa"),
        };
        sneak(&file, text);
        kept.refresh().expect("refresh");
        assert_eq!(names(&kept), [name], "same process, edit {i}");
        sneak(&file, "def ccc(): pass\n");
        assert_eq!(names(&reopen(p.root()).0), ["ccc"], "new process, edit {i}");
    }
}

// Windows does not tell when a file changed if its time was put back.
#[cfg(unix)]
#[test]
fn settled_files_are_reused_until_they_are_edited() {
    let p = project("=== a.py\ndef aaa(): pass\n=== b.py\ndef other(): pass\n");
    std::thread::sleep(SETTLED);
    assert_eq!(reopen(p.root()).1.parsed, 2);
    assert_eq!(reopen(p.root()).1.parsed, 0);
    sneak(&p.root().join("a.py"), "def bbb(): pass\n");
    let (engine, stats) = reopen(p.root());
    assert_eq!(names(&engine), ["bbb", "other"]);
    assert_eq!(stats.parsed, 1);
}

#[test]
fn deleted_renamed_and_swapped_files_are_followed() {
    let p = project(
        "=== a.py\ndef aaa(): pass\n=== b.py\ndef bbb(): pass\n=== c.py\ndef ccc(): pass\n",
    );
    let at = |name: &str| p.root().join(name);
    let (mut engine, _) = reopen(p.root());

    fs::remove_file(at("c.py")).expect("remove");
    assert_eq!(engine.refresh().expect("refresh").removed, 1);
    assert_eq!(names(&engine), ["aaa", "bbb"]);
    assert!(find(&mut engine, "ccc").is_err());

    fs::rename(at("a.py"), at("tmp")).expect("rename");
    fs::rename(at("b.py"), at("a.py")).expect("rename");
    fs::rename(at("tmp"), at("b.py")).expect("rename");
    let answer = find(&mut engine, "aaa").expect("find");
    assert!(answer.contains("b.py:1"), "{answer}");
    let answer = find(&mut reopen(p.root()).0, "bbb").expect("find");
    assert!(answer.contains("a.py:1"), "{answer}");

    fs::rename(at("a.py"), at("moved.py")).expect("rename");
    assert_eq!(paths(&reopen(p.root()).0), ["b.py", "moved.py"]);
}

#[test]
fn a_damaged_index_is_rebuilt() {
    let p = project("=== a.py\ndef aaa(): return bbb()\n=== b.py\ndef bbb(): pass\n");
    reopen(p.root());
    let file = index_file(p.root());
    let good = fs::read(&file).expect("index");
    let line = good.iter().position(|b| *b == b'\n').expect("version line");
    let mut older = good.clone();
    older[line - 1] = if older[line - 1] == b'0' { b'1' } else { b'0' };
    let mut damaged = vec![
        Vec::new(),
        b"junk".to_vec(),
        older,
        [&good[..], b"x"].concat(),
    ];
    // Spread over the version, the checksum and the data.
    for at in (0..good.len()).step_by(1 + good.len() / 60) {
        damaged.push(good[..at].to_vec());
        let mut flipped = good.clone();
        flipped[at] ^= 1;
        damaged.push(flipped);
    }
    for (i, bytes) in damaged.iter().enumerate() {
        fs::write(&file, bytes).expect("write");
        let (engine, stats) = reopen(p.root());
        assert_eq!(names(&engine), ["aaa", "bbb"], "damage {i}");
        assert_eq!(stats.parsed, 2, "damage {i} was trusted");
        assert_eq!(reopen(p.root()).1.parsed, 0, "damage {i} was not repaired");
    }
}

#[test]
fn processes_working_at_once_leave_a_good_index() {
    let p = project("");
    for i in 0..60 {
        p.write(
            &format!("m{i}.py"),
            format!("def f{i}(): return f{}()\n", i + 1),
        );
    }
    for round in 0..4 {
        p.write("m0.py", format!("def round{round}(): pass\n"));
        let children: Vec<_> = (0..6)
            .map(|_| {
                Command::new(BIN)
                    .arg("--root")
                    .arg(p.root())
                    .args(["find", &format!("round{round}")])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .expect("spawn")
            })
            .collect();
        for child in children {
            let out = child.wait_with_output().expect("wait");
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(text.contains("m0.py:1"), "{text}");
        }
        let (engine, stats) = reopen(p.root());
        assert_eq!((stats.parsed, stats.total), (0, 60), "round {round}");
        assert_eq!(names(&engine).len(), 60);
    }
    let dir = fs::read_dir(p.root().join(".mapout")).expect("folder");
    let mut left: Vec<_> = dir.map(|e| e.expect("entry").file_name()).collect();
    left.sort();
    assert_eq!(left, [".gitignore", "index.bin"]);
}

#[test]
fn leftovers_of_killed_writers_are_removed() {
    let p = project("=== a.py\ndef aaa(): pass\n");
    reopen(p.root());
    let (old, new) = (".mapout/index.1.2.tmp", ".mapout/index.3.4.tmp");
    p.write(old, "x");
    p.write(new, "x");
    let hours_ago = SystemTime::now() - Duration::from_secs(7200);
    let file = File::options()
        .write(true)
        .open(p.root().join(old))
        .expect("open");
    file.set_modified(hours_ago).expect("set time");
    p.write("a.py", "def changed(): pass\n");
    reopen(p.root());
    assert!(!p.root().join(old).exists());
    assert!(
        p.root().join(new).exists(),
        "may belong to a running process"
    );
}

#[test]
fn odd_files_do_no_harm() {
    let p = project("");
    p.write(
        "broken.py",
        "def before(): pass\ndef oops(a, :\n    return 1\n\ndef after(): pass\n",
    );
    p.write("broken.rs", "fn first() {}\nfn } {{ struct\nfn last() {}\n");
    p.write("empty.py", "");
    p.write("empty.ts", "");
    p.write(
        "crlf.py",
        "def one():\r\n    pass\r\n\r\ndef two():\r\n    pass\r\n",
    );
    p.write(
        "latin.py",
        b"# caf\xe9\nNAME = '\xff\xfe'\ndef latin(): pass\n",
    );
    p.write("bom.py", "\u{feff}def bom(): pass\n");
    p.write(
        "src/na\u{ef}ve_\u{6587}\u{4ef6}.py",
        "def \u{540d}\u{524d}(): pass\n",
    );
    p.write("package.json", b"{\"name\": \xff\x00");
    p.write("go.mod", "");
    let (mut engine, _) = reopen(p.root());
    let found = names(&engine);
    for name in [
        "before",
        "after",
        "first",
        "one",
        "two",
        "latin",
        "bom",
        "\u{540d}\u{524d}",
    ] {
        assert!(
            found.iter().any(|n| n == name),
            "{name} missing in {found:?}"
        );
    }
    let answer = find(&mut engine, "two").expect("find");
    assert!(answer.contains("crlf.py:4"), "{answer}");
    let answer = find(&mut engine, "\u{540d}\u{524d}").expect("find");
    assert!(answer.contains("\u{6587}\u{4ef6}.py:1"), "{answer}");
    for path in paths(&engine) {
        let (_, text) = run(p.root(), &["map", path]);
        assert!(!text.contains("panicked"), "{path}: {text}");
    }
    let (ok, text) = run(p.root(), &["map"]);
    assert!(ok, "{text}");
}

#[test]
fn skipped_files_are_mentioned() {
    let p = project("=== a.py\ndef aaa(): pass\n");
    let big = format!("def in_big(): pass\n{}", "x = 1\n".repeat(170_000));
    assert!(big.len() > 1_000_000);
    p.write("big.py", big);
    p.write(
        "app.min.js",
        format!("function inMinified(){{}}{}", "a=1;".repeat(3000)),
    );
    p.write(
        "made.py",
        "# @generated by a tool\ndef in_generated(): pass\n",
    );
    p.write("raw.py", b"def in_binary(): pass\0\n");
    p.write(
        "deep.py",
        format!(
            "def in_complex():\n return {}1{}\n",
            "f(".repeat(1200),
            ")".repeat(1200)
        ),
    );
    let (mut engine, _) = reopen(p.root());
    assert_eq!(names(&engine), ["aaa"]);

    let map = engine.map(None, 1200).expect("map");
    for reason in [
        "1 over 1 MB",
        "1 minified",
        "1 generated",
        "1 binary",
        "1 too complex",
    ] {
        assert!(map.contains(reason), "{reason:?} missing: {map}");
    }
    let outline = engine.map(Some("big.py"), 1200).expect("map");
    assert!(outline.contains("over 1 MB"), "{outline}");
    let outline = engine.map(Some("deep.py"), 1200).expect("map");
    assert!(outline.contains("too complex"), "{outline}");
    for (name, file) in [
        ("in_big", "big.py (over 1 MB)"),
        ("inMinified", "app.min.js (minified)"),
        ("in_generated", "made.py (generated)"),
        ("in_binary", "raw.py (binary)"),
        ("in_complex", "deep.py (too complex)"),
    ] {
        let error = find(&mut engine, name).expect_err("not indexed");
        assert!(error.contains(file), "{file:?} missing: {error}");
    }

    p.write("big.py", "def in_big(): pass\n");
    assert!(find(&mut engine, "in_big").is_ok(), "no longer too large");
}

#[test]
fn hidden_files_are_read() {
    let p = project(
        "=== .storybook/a.ts\nexport function story() {}\n=== .eslintrc.js\nfunction rules() {}\n",
    );
    assert_eq!(names(&reopen(p.root()).0), ["rules", "story"]);
}

#[test]
fn a_project_may_sit_inside_a_folder_for_credentials() {
    for outer in [".aws/tool", ".ssh/tool"] {
        let dir = tempfile::tempdir().expect("folder");
        let p = dir.path().join(outer);
        fs::create_dir_all(p.join(".aws")).expect("folder");
        fs::write(p.join("a.py"), "def aaa(): pass\n").expect("write");
        fs::write(p.join(".aws/b.py"), "def hidden(): pass\n").expect("write");
        assert_eq!(names(&reopen(&p).0), ["aaa"], "{outer}");
    }
}

#[test]
fn a_folder_name_with_spaces_works() {
    let dir = tempfile::tempdir().expect("folder");
    let root = dir.path().join("my own project");
    fs::create_dir_all(root.join("sub folder")).expect("folder");
    let file = root.join("sub folder/some file.py");
    fs::write(&file, "def aaa(): pass\ndef user(): aaa()\n").expect("write");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&root)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "one"]);
    fs::write(&file, "def aaa(x): pass\ndef user(): aaa()\n").expect("write");
    for args in [
        &["map"][..],
        &["find", "aaa"],
        &["find", "sub folder/some file.py:1"],
        &["impact"],
        &["impact", "aaa"],
    ] {
        // Found from a folder inside the project, without `--root`.
        let out = Command::new(BIN)
            .args(args)
            .current_dir(root.join("sub folder"))
            .output()
            .expect("run");
        let text = String::from_utf8_lossy(&out.stdout);
        let errors = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {errors}");
        assert!(text.contains("some file.py"), "{args:?}: {text}");
        assert!(text.contains("aaa"), "{args:?}: {text}");
    }
    assert!(index_file(&root).is_file());
    assert!(!root.join("sub folder/.mapout").exists());
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A folder with a file that must never show up in an answer.
    fn outside() -> Project {
        project("=== s.py\ndef outsider(): pass\n")
    }

    #[test]
    fn links_out_of_the_project_are_not_followed() {
        let (p, out) = (project("=== a.py\ndef aaa(): pass\n"), outside());
        symlink(out.root().join("s.py"), p.root().join("link.py")).expect("link");
        symlink(out.root(), p.root().join("folder")).expect("link");
        symlink("nowhere.py", p.root().join("dangling.py")).expect("link");
        symlink(p.root(), p.root().join("loop")).expect("link");
        assert_eq!(names(&reopen(p.root()).0), ["aaa"]);
        for args in [
            &["map", "link.py"][..],
            &["map", "folder/s.py"],
            &["find", "folder/s.py:1", "--body"],
            &["find", "../s.py:1", "--body"],
        ] {
            let (ok, text) = run(p.root(), args);
            assert!(!ok && !text.contains("outsider"), "{args:?}: {text}");
        }
    }

    #[test]
    fn the_index_is_never_written_through_a_link() {
        let (p, out) = (project("=== a.py\ndef aaa(): pass\n"), outside());
        symlink(out.root(), p.root().join(".mapout")).expect("link");
        assert_eq!(names(&reopen(p.root()).0), ["aaa"]);
        assert_eq!(fs::read_dir(out.root()).expect("folder").count(), 1);

        fs::remove_file(p.root().join(".mapout")).expect("remove");
        fs::create_dir(p.root().join(".mapout")).expect("folder");
        symlink(out.root().join("s.py"), index_file(p.root())).expect("link");
        assert_eq!(names(&reopen(p.root()).0), ["aaa"]);
        assert_eq!(out.read("s.py"), "def outsider(): pass\n");
    }

    #[test]
    fn a_file_turned_into_a_link_while_it_is_read_stays_unread() {
        let (p, out) = (project("=== d/s.py\ndef insider(): pass\n"), outside());
        let at = |name: &str| p.root().join(name);
        fs::create_dir(at("spare")).expect("folder");
        symlink(out.root().join("s.py"), at("spare/file")).expect("link");
        symlink(out.root(), at("spare/folder")).expect("link");
        let done = AtomicBool::new(false);
        let swap = |target: &str, link: &str| {
            fs::rename(at(target), at("spare/kept")).expect("rename");
            fs::rename(at(link), at(target)).expect("rename");
            fs::rename(at(target), at(link)).expect("rename");
            fs::rename(at("spare/kept"), at(target)).expect("rename");
        };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    swap("d/s.py", "spare/file");
                    swap("d", "spare/folder");
                }
            });
            let (start, mut engine) = (Instant::now(), p.engine());
            let mut leaked = false;
            while start.elapsed() < Duration::from_millis(2500) && !leaked {
                engine.refresh().expect("refresh");
                leaked = names(&engine).iter().any(|n| n == "outsider");
            }
            // Before any assertion, or the other thread would never end.
            done.store(true, Ordering::Relaxed);
            assert!(!leaked, "read a file outside of the project");
        });
        assert_eq!(names(&reopen(p.root()).0), ["insider"]);
    }

    #[test]
    fn a_file_that_could_not_be_opened_once_is_read_later() {
        let p = project("");
        for i in 0..300 {
            p.write(&format!("m{i}.py"), format!("def f{i}(): pass\n"));
        }
        std::thread::sleep(SETTLED);
        let mut failed = 0;
        for open_files in 4..24 {
            // Running out of file handles leaves no trace on the files.
            let script = format!("ulimit -n {open_files}; exec \"$0\" --root \"$1\" map");
            let out = Command::new("sh")
                .args(["-c", &script, BIN])
                .arg(p.root())
                .env("RAYON_NUM_THREADS", "16")
                .output()
                .expect("run");
            let text = String::from_utf8_lossy(&out.stdout);
            if !text.contains("unreadable") {
                continue;
            }
            failed += 1;
            let (engine, _) = reopen(p.root());
            assert_eq!(
                names(&engine).len(),
                300,
                "still unread, limit {open_files}"
            );
            fs::remove_file(index_file(p.root())).expect("remove");
            if failed == 3 {
                break;
            }
        }
        // With few processor cores, too few files are open at once to fail.
        let is_expected = cfg!(target_os = "macos");
        assert!(
            failed > 0 || !is_expected,
            "no limit made opening a file fail"
        );
    }

    #[test]
    fn a_file_without_permission_is_reported_and_read_once_allowed() {
        use std::os::unix::fs::PermissionsExt;
        let p = project("=== a.py\ndef aaa(): pass\n=== b.py\ndef bbb(): pass\n");
        let file = p.root().join("b.py");
        let allow = |mode| fs::set_permissions(&file, fs::Permissions::from_mode(mode));
        allow(0o000).expect("permissions");
        if fs::read(&file).is_ok() {
            return; // Running as root.
        }
        let (mut engine, _) = reopen(p.root());
        let map = engine.map(None, 1200).expect("map");
        assert!(map.contains("1 unreadable"), "{map}");
        allow(0o644).expect("permissions");
        assert_eq!(names(&reopen(p.root()).0), ["aaa", "bbb"]);
    }

    /// Two such names look the same once written as text. Other systems refuse
    /// to create them.
    #[cfg(target_os = "linux")]
    #[test]
    fn names_that_are_not_text_are_left_out() {
        use std::os::unix::ffi::OsStrExt;
        let p = project("=== a.py\ndef aaa(): pass\n");
        for byte in [0xfe, 0xff] {
            let name = [b'x', byte, b'.', b'p', b'y'];
            let file = p.root().join(std::ffi::OsStr::from_bytes(&name));
            fs::write(file, "def odd(): pass\n").expect("write");
            let (engine, stats) = reopen(p.root());
            assert_eq!(names(&engine), ["aaa"]);
            assert!(stats.removed <= 1, "{stats:?}");
        }
    }
}

#[test]
fn copied_index_is_not_reused() -> anyhow::Result<()> {
    let p = project("=== a.py\ndef real(): pass\n");
    reopen(p.root());
    let path = index_file(p.root());
    let other = path.with_extension("copy");
    fs::copy(&path, &other)?;
    fs::rename(other, &path)?;
    assert_eq!(reopen(p.root()).1.parsed, 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn private_index_and_no_link_reads() -> anyhow::Result<()> {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let p = project("=== a.py\ndef real(): pass\n");
    reopen(p.root());
    let path = index_file(p.root());
    let other = path.with_extension("real");
    fs::rename(&path, &other)?;
    symlink(&other, &path)?;
    assert!(p.engine().files().is_empty());
    reopen(p.root());
    assert_eq!(fs::metadata(path)?.permissions().mode() & 0o777, 0o600);
    Ok(())
}

#[test]
fn a_second_checkout_is_left_out_but_a_submodule_is_not() {
    let p = project("=== a.py\ndef one(): ...\n");
    p.git(&["init", "-q"]);
    p.commit();
    p.git(&["worktree", "add", "-q", "--detach", "trees/second"]);
    p.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        "-q",
        p.root().to_str().unwrap(),
        "worktrees/sub",
    ]);
    let mut engine = p.engine();
    engine.refresh().unwrap();
    assert_eq!(paths(&engine), ["a.py", "worktrees/sub/a.py"]);
    // Opened itself, it is the project.
    let mut engine = Engine::open(&p.root().join("trees/second")).unwrap();
    engine.refresh().unwrap();
    assert_eq!(paths(&engine), ["a.py"]);

    // Beside a bare repository the worktrees are all there is.
    let bare = project("=== x\n");
    let source = p.root().to_str().unwrap();
    bare.git(&["clone", "-q", "--bare", source, ".git"]);
    bare.git(&["worktree", "add", "-q", "--detach", "main"]);
    let mut engine = bare.engine();
    engine.refresh().unwrap();
    assert_eq!(paths(&engine), ["main/a.py"]);
}
