//! The program as people and agents run it.

mod common;
use common::{Project, project};
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn mapout(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mapout"));
    command
        .current_dir(dir)
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    command
}

fn run(dir: &Path, args: &[&str]) -> Output {
    mapout(dir).args(args).output().expect("run mapout")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("text")
}

fn small() -> Project {
    let p = project(
        "=== my app/src/a.py
def one(): ...
def two(): one()
",
    );
    std::fs::create_dir_all(p.root().join("my app/.mapout")).unwrap();
    p
}

#[test]
fn everything_but_a_diff_works_without_git() {
    let p = small();
    let dir = p.root().join("my app");
    for args in [
        &["map"][..],
        &["find", "one"],
        &["find", "one", "--json"],
        &["impact", "one"],
        &["surface"],
    ] {
        let out = mapout(&dir).args(args).env("PATH", "").output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", text(&out.stderr));
    }
    let out = mapout(&dir).arg("impact").env("PATH", "").output().unwrap();
    let message = text(&out.stderr);
    assert!(!out.status.success());
    assert_eq!(message.lines().count(), 1, "{message}");
    assert!(message.contains("`impact <name>`"), "{message}");
}

#[test]
fn a_folder_without_a_repository_gets_a_clear_message() {
    let p = small();
    let out = run(&p.root().join("my app"), &["impact"]);
    let message = text(&out.stderr);
    assert!(!out.status.success());
    assert!(message.contains("not a git repository"), "{message}");
}

#[test]
fn runs_from_a_subfolder_and_writes_only_to_its_own_folder() {
    let p = small();
    let out = run(&p.root().join("my app/src"), &["find", "one"]);
    assert_eq!(
        text(&out.stdout),
        "one  src/a.py:1\ndef one()\nused 1x in 1 file:\nsrc/a.py\n 2 two: def two(): one()\ncomplete list\n"
    );
    let names = |dir: &str| -> Vec<String> {
        let entries = std::fs::read_dir(p.root().join(dir)).unwrap();
        let name = |e: std::fs::DirEntry| e.file_name().into_string().unwrap();
        let mut names: Vec<String> = entries.map(|e| name(e.unwrap())).collect();
        names.sort();
        names
    };
    assert_eq!(names("my app"), [".mapout", "src"]);
    assert_eq!(names("my app/.mapout"), [".gitignore", "index.bin"]);
    assert_eq!(names("my app/src"), ["a.py"]);
}

#[test]
fn json_lists_every_use() {
    let p = small();
    let dir = p.root().join("my app");
    let json = |name: &str| -> Value {
        let out = run(&dir, &["find", name, "--json"]);
        serde_json::from_slice(&out.stdout).expect("json")
    };
    let expected = serde_json::json!({
        "symbol": {"name": "one", "path": "src/a.py", "line": 1},
        "references": [
            {"path": "src/a.py", "line": 2, "kind": "call", "confidence": "exact"}
        ],
        "omitted": 0,
    });
    assert_eq!(json("src/a.py:1"), expected);
    let p = project("=== a.py\ndef outer():\n    x = 1\n    return x\n");
    let out = run(p.root(), &["--root", ".", "find", "a.py:3", "--json"]);
    let inside: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(inside["symbol"], Value::Null);
    assert_eq!(inside["inside"]["name"], "outer");
}

#[test]
fn a_home_folder_is_never_indexed() {
    let p = small();
    let out = mapout(p.root())
        .env("HOME", p.root())
        .env("USERPROFILE", p.root())
        .args(["--root", ".", "map"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(text(&out.stderr).contains("not a project"));
    assert!(!p.root().join(".mapout").exists());
}

/// Sends lines to the server and returns its answers.
fn session(mut command: Command, lines: &[&str]) -> Vec<Value> {
    let mut server = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start");
    let mut input = server.stdin.take().expect("stdin");
    for line in lines {
        writeln!(input, "{line}").expect("send");
    }
    drop(input);
    let out = server.wait_with_output().expect("finish");
    assert!(out.status.success());
    let lines = text(&out.stdout);
    lines
        .lines()
        .map(|l| serde_json::from_str(l).expect("only protocol on stdout"))
        .collect()
}

#[test]
fn a_whole_mcp_session() {
    let p = small();
    let mut command = mapout(&p.root().join("my app/src"));
    command.args(["mcp", "--root", ".."]);
    let answers = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "not json",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find","arguments":{"name":"one"}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"map","arguments":{"budget":50}}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"impact","arguments":{"name":"one"}}}"#,
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"surface","arguments":{}}}"#,
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"find","arguments":{"name":"nothing"}}}"#,
        ],
    );
    assert_eq!(answers.len(), 8);
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    assert!(answers[1]["error"]["code"].is_number());
    assert_eq!(answers[2]["result"]["tools"].as_array().unwrap().len(), 4);
    let answer = |i: usize| answers[i]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(answer(3).contains("src/a.py\n 2 two: def two(): one()\n"));
    assert!(answer(4).contains("one"));
    assert!(answer(5).contains("src/a.py: 2 two"));
    assert_eq!(answers[7]["result"]["isError"], true);
}

#[test]
fn the_server_follows_the_project_that_the_client_names() {
    let p = small();
    let elsewhere = tempfile::tempdir().unwrap();
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"one"}}}"#;
    for args in [&["mcp"][..], &["mcp", "--root", "."]] {
        let mut command = mapout(elsewhere.path());
        command.args(args);
        command.env("CLAUDE_PROJECT_DIR", p.root().join("my app"));
        let answers = session(command, &[call]);
        assert_eq!(answers[0]["result"]["isError"], false, "{answers:?}");
    }
    assert!(!elsewhere.path().join(".mapout").exists());
}

#[test]
fn edit_shows_overrides_and_overloads_once() {
    let p = project(
        "=== lib.py
class Base:
    def save(self):
        return 1
class Child(Base):
    def save(self):
        return 2
=== api.py
from lib import Base
def call():
    return Base().save()
=== tests/test_save.py
from lib import Base
def test_save():
    assert Base().save() == 1
=== dispatch.cpp
int pick(int x) { return x; }
double pick(double x) { return x; }
",
    );
    let out = run(
        p.root(),
        &["--root", ".", "find", "--edit", "save", "Base.save", "pick"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let answer = text(&out.stdout);
    for wanted in [
        "lib.py:2-3  Base.save\n    def save(self):\n        return 1",
        "lib.py:5-6  Child.save",
        "int pick(int x)",
        "double pick(double x)",
        "sample tests: tests/test_save.py:3",
        "sample calls: api.py:3",
    ] {
        assert!(answer.contains(wanted), "{wanted}: {answer}");
    }
    assert_eq!(answer.matches("def save(").count(), 2);
    assert_eq!(answer.matches("pick(").count(), 2);
    assert!(!answer.contains("complete list"));
}

#[test]
fn edit_merges_overlaps_preserves_paths_and_redacts_before_truncation() {
    let p = project(
        "=== my dir/lib.py
class Outer:
    @staticmethod
    def work():
        password = 'example999private'
        return 3
",
    );
    let path = p.root().join("my dir/lib.py");
    let query = format!("{}:5", path.canonicalize().unwrap().display());
    let out = run(
        p.root(),
        &["--root", ".", "find", "--edit", &query, "Outer", "missing"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let answer = text(&out.stdout);
    assert_eq!(answer.matches("def work").count(), 1, "{answer}");
    assert!(
        answer.contains("my dir/lib.py:1-5") && answer.contains("@staticmethod"),
        "{answer}"
    );
    assert!(
        answer.contains("unresolved") && answer.contains("[redacted]"),
        "{answer}"
    );
    assert!(!answer.contains("example999"));
    p.write(
        "big.py",
        format!(
            "def large():\n{}\ndef smaller(): pass\n",
            "    print('雪雪雪雪')\n".repeat(200)
        ),
    );
    let out = run(
        p.root(),
        &[
            "--root", ".", "find", "--edit", "large", "smaller", "--limit", "50",
        ],
    );
    let answer = text(&out.stdout);
    assert!(
        answer.contains("lines omitted") && answer.contains("source block omitted"),
        "{answer}"
    );
    assert!(mapout::render::tokens(&answer) <= 50, "{answer}");
}

#[test]
fn edit_rejects_incompatible_output_modes() {
    let p = small();
    for flag in ["--body", "--json", "--guesses"] {
        let out = run(&p.root().join("my app"), &["find", "one", "--edit", flag]);
        assert!(!out.status.success());
        assert!(text(&out.stderr).contains("--edit"));
    }
}
