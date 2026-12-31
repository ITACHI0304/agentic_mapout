use mapout::git::{Change, Diff, Hunk, Status::*, diff, old_file};
use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
struct Repo(PathBuf);
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn dir() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "mapout repo {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn new() -> Self {
        let r = Self::dir();
        r.git(&["init", "-b", "main"]);
        r.identity();
        r
    }

    fn identity(&self) {
        self.git(&["config", "--local", "user.name", "Tester"]);
        self.git(&["config", "--local", "user.email", "test@example.invalid"]);
    }

    fn command(&self) -> Command {
        let mut c = Command::new("git");
        c.current_dir(&self.0)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        c
    }

    fn git(&self, args: &[&str]) -> String {
        let o = self.command().args(args).output().unwrap();
        assert!(
            o.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap().trim().into()
    }

    fn put(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-m", "test"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn changes(&self) -> Diff {
        diff(&self.0, None).unwrap()
    }
}

fn get<'a>(d: &'a Diff, p: &str) -> &'a Change {
    d.changes
        .iter()
        .find(|c| c.path == p)
        .unwrap_or_else(|| panic!("missing {p:?} in {d:?}"))
}

fn h(a: u32, b: u32, c: u32, d: u32) -> Hunk {
    Hunk {
        old_start: a,
        old_lines: b,
        new_start: c,
        new_lines: d,
    }
}

// Windows allows no such names.
#[cfg(unix)]
#[test]
fn unborn_and_paths() {
    let r = Repo::new();
    let name = "-a b\"\t\n雪";
    r.put(name, "one\r\ntwo");
    r.git(&["add", "--", name]);
    r.put(".gitignore", "ignore\n");
    r.put("ignore", "ignored");
    r.put("empty", "");
    r.put("bin", b"\0hi");
    let d = r.changes();
    assert_eq!(d.base, None);
    assert_eq!(d.changes.len(), 4);
    assert!(d.changes.iter().all(|c| c.status == Added));
    assert_eq!(get(&d, name).hunks, [h(0, 0, 1, 2)]);
    assert!(get(&d, "empty").hunks.is_empty());
    assert!(get(&d, "bin").binary);
    let head = r.commit();
    r.put(name, "one\r\nnew");
    r.put("bin", b"\0new");
    r.put("empty", "staged");
    r.git(&["add", "empty"]);
    r.put("new", "x\n");
    fs::remove_file(r.0.join(".gitignore")).unwrap();
    let d = r.changes();
    assert_eq!(d.base.as_ref(), Some(&head));
    assert_eq!(get(&d, name).hunks, [h(2, 1, 2, 1)]);
    assert_eq!(old_file(&r.0, &head, name).unwrap(), b"one\r\ntwo");
    assert!(get(&d, "bin").binary);
    assert_eq!(get(&d, "empty").status, Modified);
    assert_eq!(get(&d, ".gitignore").status, Deleted);
    assert_eq!(get(&d, "new").status, Added);
}

#[cfg(unix)]
#[test]
fn boundaries() {
    let r = Repo::new();
    r.put("sub/in", "inside");
    r.put("sub/old\n", "renamed");
    r.put("out", "outside");
    r.put("other", "ignored");
    r.commit();
    for (a, b) in [
        ("sub/in", "away"),
        ("out", "sub/new"),
        ("sub/old\n", "sub/雪"),
    ] {
        r.git(&["mv", a, b]);
    }
    r.put("other", "change");
    r.put("sub/fresh", "fresh");
    let root = r.0.join("sub");
    let d = diff(&root, None).unwrap();
    assert_eq!(d.changes.len(), 4);
    assert_eq!(get(&d, "new").status, Added);
    assert_eq!(get(&d, "in").status, Deleted);
    assert_eq!(get(&d, "雪").status, Renamed);
    assert_eq!(get(&d, "雪").old_path.as_deref(), Some("old\n"));
    assert_eq!(old_file(&root, "HEAD", "in").unwrap(), b"inside");
    assert!(old_file(&root, "HEAD", "../other").is_err());
}

#[test]
fn history_and_errors() {
    let r = Repo::dir();
    assert!(
        diff(&r.0, None)
            .unwrap_err()
            .to_string()
            .contains("not a git")
    );
    let r = Repo::new();
    r.put("a", "start");
    let base = r.commit();
    r.git(&["checkout", "-b", "branch"]);
    r.put("b", "branch");
    let tip = r.commit();
    r.git(&["update-ref", "refs/heads/-branch", &tip]);
    r.git(&["checkout", "main"]);
    r.put("a", "main");
    r.commit();
    r.put("c", "working");
    let d = diff(&r.0, Some("-branch")).unwrap();
    assert_eq!(d.base, Some(base));
    assert_eq!(d.changes.len(), 2);
    for bad in ["--help", "https://example.invalid/private\n"] {
        let msg = diff(&r.0, Some(bad)).unwrap_err().to_string();
        assert!(msg.contains("unknown ref") && !msg.contains(bad) && !msg.contains('\n'));
    }
    r.git(&["checkout", "--orphan", "other"]);
    r.commit();
    assert!(
        diff(&r.0, Some("main"))
            .unwrap_err()
            .to_string()
            .contains("no common ancestor")
    );
}

#[test]
fn hostile_config() {
    let r = Repo::new();
    r.put("a", "a\nb\nc\n");
    r.put("b", "renamed");
    r.put(".gitattributes", "a diff=test filter=test\n");
    r.commit();
    r.git(&["mv", "b", "new"]);
    r.put("a", "A\nb\nC\n");
    r.git(&["remote", "add", "origin", "https://example.invalid/private"]);
    for (k, v) in [
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.renames", "false"),
        ("core.quotePath", "false"),
        ("color.ui", "always"),
        ("diff.external", "touch ran"),
        ("diff.test.textconv", "touch ran"),
        ("diff.test.binary", "true"),
        ("filter.test.process", "touch ran"),
        ("filter.test.required", "true"),
        ("diff.test.command", "touch ran"),
        ("core.fsmonitor", "touch ran"),
        ("filter.test.clean", "touch ran; cat"),
        ("diff.interHunkContext", "5"),
    ] {
        r.git(&["config", k, v]);
    }
    let d = r.changes();
    assert!(!r.0.join("ran").exists());
    assert_eq!(get(&d, "new").status, Renamed);
    assert_eq!(get(&d, "a").hunks, [h(1, 1, 1, 1), h(3, 1, 3, 1)]);
}
#[cfg(unix)]
#[test]
fn links_modes_submodules() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let r = Repo::new();
    r.put("mode", "mode");
    symlink("/outside", r.0.join("link")).unwrap();
    let oid = r.commit();
    fs::set_permissions(r.0.join("mode"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(r.0.join("link")).unwrap();
    symlink("/elsewhere", r.0.join("link")).unwrap();
    r.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        &oid,
        "module",
    ]);
    let d = r.changes();
    assert_eq!(d.changes.len(), 2);
    assert_eq!(get(&d, "link").hunks, [h(1, 1, 1, 1)]);
    assert!(get(&d, "mode").hunks.is_empty());
    assert_eq!(old_file(&r.0, "HEAD", "link").unwrap(), b"/outside");
}

#[test]
fn conflict() {
    let r = Repo::new();
    r.put("file", "base");
    r.commit();
    r.git(&["checkout", "-b", "side"]);
    r.put("file", "side");
    r.commit();
    r.git(&["checkout", "main"]);
    r.put("file", "main");
    r.commit();
    assert!(
        !r.command()
            .args(["merge", "side"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(get(&r.changes(), "file").status, Modified);
}

#[test]
fn worktree_and_shallow() {
    let r = Repo::new();
    r.put("a", "a");
    r.commit();
    r.put("a", "b");
    r.commit();
    let linked = Repo::dir();
    r.git(&["worktree", "add", "--detach", linked.0.to_str().unwrap()]);
    let shallow = Repo::dir();
    r.git(&[
        "clone",
        "--no-local",
        "--depth=1",
        ".",
        shallow.0.to_str().unwrap(),
    ]);
    shallow.identity();
    for repo in [&linked, &shallow] {
        repo.put("a", "modified");
        assert_eq!(get(&repo.changes(), "a").status, Modified);
        assert_eq!(old_file(&repo.0, "HEAD", "a").unwrap(), b"b");
    }
}

#[test]
fn missing_git() {
    if std::env::var_os("MAPOUT_MISSING_GIT").is_some() {
        let repo = Repo::dir();
        assert!(
            diff(&repo.0, None)
                .unwrap_err()
                .to_string()
                .contains("git is not installed")
        );
        return;
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "missing_git"])
        .env("MAPOUT_MISSING_GIT", "1")
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}

#[test]
fn recreated_and_moved() {
    let r = Repo::new();
    r.put("same", "same");
    r.put("changed", "first\nold\n");
    r.put("moved", "unique");
    r.commit();
    r.git(&["rm", "--cached", "same", "changed"]);
    r.put("changed", "first\nnew\n");
    fs::rename(r.0.join("moved"), r.0.join("new name")).unwrap();
    let d = r.changes();
    assert_eq!(d.changes.len(), 2, "{d:?}");
    assert_eq!(get(&d, "changed").status, Modified);
    assert_eq!(get(&d, "changed").hunks, [h(2, 1, 2, 1)]);
    assert_eq!(get(&d, "new name").old_path.as_deref(), Some("moved"));
}

#[test]
fn limits_and_zero_ranges() {
    let r = Repo::new();
    r.put("big", vec![b'x'; 1024 * 1024 + 1]);
    r.put("small", "a\nb\nc\n");
    r.put("gone", "123");
    r.commit();
    assert!(old_file(&r.0, "HEAD", "big").is_err());
    r.put("small", "b\nc\nd\n");
    fs::remove_file(r.0.join("gone")).unwrap();
    r.put("too big", vec![0; 1024 * 1024 + 1]);
    let d = r.changes();
    assert_eq!(d.changes.len(), 2);
    assert_eq!(get(&d, "small").hunks, [h(1, 1, 0, 0), h(3, 0, 3, 1)]);
    assert_eq!(get(&d, "gone").hunks, [h(1, 1, 0, 0)]);
}
#[cfg(unix)]
#[test]
fn unborn_symlink_parent() {
    let r = Repo::new();
    r.put("nested/file", "old");
    r.git(&["add", "."]);
    fs::remove_dir_all(r.0.join("nested")).unwrap();
    let other = Repo::dir();
    other.put("file", "outside");
    std::os::unix::fs::symlink(&other.0, r.0.join("nested")).unwrap();
    let d = r.changes();
    assert_eq!(d.changes.len(), 1);
    assert_eq!(get(&d, "nested").status, Added);
}

#[test]
fn patch_boundaries_and_binary_rename() {
    let r = Repo::new();
    r.put("a", "old\n");
    r.put("b", b"before\0binary");
    r.put("c", "old\n");
    r.commit();
    r.put(
        "a",
        "diff --git a/f b/f\n@@ -3 +4 @@\nBinary files x and y differ\n",
    );
    r.git(&["mv", "b", "binary"]);
    r.put("c", "staged\n");
    r.git(&["add", "c"]);
    r.put("c", "worktree\nsecond line\n");
    r.put("empty", "");
    r.git(&["add", "empty"]);
    let d = r.changes();
    assert_eq!(d.changes.len(), 4);
    assert_eq!(get(&d, "a").hunks, [h(1, 1, 1, 3)]);
    assert!(!get(&d, "a").binary);
    assert!(get(&d, "binary").binary);
    assert_eq!(get(&d, "c").hunks, [h(1, 1, 1, 2)]);
    assert!(get(&d, "empty").hunks.is_empty());
}

#[test]
fn clean_and_ignored_files() {
    let r = Repo::new();
    assert!(r.changes().changes.is_empty());
    r.put(".gitignore", "build/\n");
    r.commit();
    r.put("build/ignored", "artifact");
    assert!(r.changes().changes.is_empty());
    r.git(&["add", "--force", "build/ignored"]);
    let d = r.changes();
    assert_eq!(get(&d, "build/ignored").status, Added);
    assert_eq!(get(&d, "build/ignored").hunks, [h(0, 0, 1, 1)]);
    assert!(
        old_file(&r.0, "--invalid", "build/ignored")
            .unwrap_err()
            .to_string()
            .contains("unknown ref")
    );
}

#[test]
fn windows_line_endings_do_not_mark_the_whole_file() {
    let r = Repo::new();
    r.put("a.txt", "one\ntwo\nthree\n");
    r.commit();
    r.git(&["config", "--local", "core.autocrlf", "true"]);
    r.put("a.txt", "one\r\nTWO\r\nthree\r\n");
    assert_eq!(get(&r.changes(), "a.txt").hunks, [h(2, 1, 2, 1)]);
}

#[test]
fn git_settings_query_ignores_trace_environment() -> anyhow::Result<()> {
    let repo = Repo::new();
    repo.put("a.py", "x=1");
    repo.commit();
    let trace = repo.0.join("trace");
    let out = Command::new(env!("CARGO_BIN_EXE_mapout"))
        .current_dir(&repo.0)
        .env("GIT_TRACE", &trace)
        .arg("impact")
        .output()?;
    assert!(out.status.success(), "{out:?}");
    assert!(!trace.exists());
    Ok(())
}

#[test]
fn a_new_timestamp_is_no_change_and_the_index_stays() {
    let r = Repo::new();
    let odd = if cfg!(unix) {
        "c \"q\"\t\u{7}雪"
    } else {
        "c 雪"
    };
    for name in ["a", "b b", odd, "z"] {
        r.put(name, "one\n");
    }
    r.commit();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
    for name in ["a", "b b", odd, "z"] {
        let file = fs::File::options()
            .append(true)
            .open(r.0.join(name))
            .unwrap();
        file.set_modified(later).unwrap();
    }
    let index = || fs::read(r.0.join(".git/index")).unwrap();
    let before = index();
    assert!(r.changes().changes.is_empty());
    // Changes are told from those however their names have to be quoted.
    r.put(odd, "two\n");
    r.put("z", "one\ntwo\n");
    let d = r.changes();
    assert_eq!(d.changes.len(), 2, "{d:?}");
    assert_eq!(get(&d, odd).hunks, [h(1, 1, 1, 1)]);
    assert_eq!(get(&d, "z").hunks, [h(1, 0, 2, 1)]);
    assert_eq!(index(), before);
}

#[cfg(unix)]
#[test]
fn unreadable_files_do_not_hide_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    for name in ["closed", "dir/inner", "open"] {
        r.put(name, "one\n");
    }
    r.commit();
    r.put("open", "two\n");
    r.put("new", "x\n");
    let mode = |name: &str, mode| {
        fs::set_permissions(r.0.join(name), fs::Permissions::from_mode(mode)).unwrap();
    };
    for name in ["closed", "new", "dir"] {
        mode(name, 0);
    }
    // Permissions do not stop root.
    let is_root = fs::File::open(r.0.join("closed")).is_ok();
    let d = diff(&r.0, None);
    mode("dir", 0o755);
    if is_root {
        return;
    }
    let d = d.unwrap();
    assert_eq!(d.changes.len(), 1, "{d:?}");
    assert_eq!(get(&d, "open").hunks, [h(1, 1, 1, 1)]);
    let mut names: Vec<&str> = d.uncompared.iter().map(|u| &*u.0).collect();
    names.sort();
    assert_eq!(names, ["closed", "dir/inner", "new"]);
}

#[test]
fn submodules_are_compared_without_running_what_they_configure() {
    let inner = Repo::new();
    inner.put("a", "one\n");
    inner.commit();
    let r = Repo::new();
    let add = |name: &str| {
        r.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            inner.0.to_str().unwrap(),
            name,
        ]);
    };
    add("libs/sub");
    add("broken");
    r.commit();
    let d = r.changes();
    assert!(d.modules.iter().all(|m| m.1.changes.is_empty()), "{d:?}");
    assert!(d.changes.is_empty() && d.uncompared.is_empty(), "{d:?}");

    let sub = r.0.join("libs/sub");
    for (key, value) in [
        ("core.fsmonitor", "touch ran"),
        ("filter.x.clean", "touch ran; cat"),
        ("diff.external", "touch ran"),
    ] {
        r.git(&["-C", "libs/sub", "config", key, value]);
    }
    fs::write(sub.join(".gitattributes"), "* filter=x\n").unwrap();
    fs::write(sub.join("a"), "one\ntwo\n").unwrap();
    // Git would look for a repository further up and find the parent.
    fs::remove_file(r.0.join("broken/.git")).unwrap();
    fs::create_dir(r.0.join("broken/.git")).unwrap();
    let d = r.changes();
    let (path, module) = d.modules.iter().find(|m| m.0 == "libs/sub").unwrap();
    assert_eq!(get(module, "a").hunks, [h(1, 0, 2, 1)], "{path}");
    assert!(!sub.join("ran").exists() && !r.0.join("ran").exists());
    assert_eq!(d.uncompared, [("broken".to_string(), "submodule")]);
}
