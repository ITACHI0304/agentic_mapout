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

#[test]
fn edit_matches_only_resolved_non_test_call_lines_and_refreshes_locations() {
    let p = project(
        "=== lib.py
def save(**opts): pass
def load(): pass
=== app.py
from lib import save, load
save(old=True); load()
save(old=False)
=== other.py
def save(**opts): pass
save(old=True)
=== tests/test_save.py
from lib import save
save(old=True)
=== tests/test_load.py
from lib import load
load()
",
    );
    let args = [
        "find",
        "--edit",
        "lib.py:save",
        "lib.py:load",
        "--match",
        "old=True",
    ];
    let answer = text(&run(p.root(), &args).stdout);
    assert_eq!(
        answer.matches("app.py:2 save(old=True); load()").count(),
        1,
        "{answer}"
    );
    assert!(!answer.contains("other.py") && !answer.contains("old=False"));
    assert!(answer.contains("tests/test_load.py:2") && answer.contains("tests/test_save.py:2"));
    assert_eq!(answer.matches("old=True").count(), 1);
    p.write("app.py", "from lib import save\n\n\nsave(old=True)\n");
    let answer = text(&run(p.root(), &args).stdout);
    assert!(answer.contains("app.py:4 save(old=True)") && !answer.contains("app.py:2"));
    assert!(!answer.contains("complete list"));
}

#[test]
fn edit_filters_after_redaction_and_bounds_matching_lines() {
    let p = project(
        "=== lib.py
def send(**kw): pass
send(password='example999private')
",
    );
    let query =
        |needle: &str| text(&run(p.root(), &["find", "--edit", "send", "--match", needle]).stdout);
    let answer = query("password");
    assert!(
        answer.contains("[redacted]") && !answer.contains("example999"),
        "{answer}"
    );
    assert!(query("example999").contains("no matching non-test call lines"));
    p.write(
        "lib.py",
        format!(
            "def send(**kw): pass\n{}",
            "send(data='雪雪雪')\n".repeat(200)
        ),
    );
    let answer = query("data");
    assert!(answer.contains("call lines omitted"), "{answer}");
    assert!(mapout::render::tokens(&answer) <= 1500);
    for args in [
        &["find", "send", "--match", "x"][..],
        &["find", "--edit", "send", "--match", " "],
    ] {
        assert!(!run(p.root(), args).status.success());
    }
}

#[test]
fn edit_filter_respects_ignore_rules_and_keeps_private_values_out_of_index() {
    let p = project(
        "=== .gitignore
ignored.py
=== lib.py
def send(**kw): pass
=== app.py
from lib import send
send(password='example999private')
=== ignored.py
from lib import send
send(password='ignored999private')
",
    );
    #[cfg(unix)]
    let outside = project(
        "=== other.py
from lib import send
send(password='outside999private')
",
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.root().join("other.py"), p.root().join("link.py")).unwrap();
    let out = run(p.root(), &["find", "--edit", "send", "--match", "password"]);
    assert!(out.status.success());
    let answer = text(&out.stdout);
    assert!(
        answer.contains("app.py:2") && answer.contains("[redacted]"),
        "{answer}"
    );
    assert!(!answer.contains("ignored.py") && !answer.contains("link.py"));
    let index = std::fs::read(p.root().join(".mapout/index.bin")).unwrap();
    for data in [out.stdout, out.stderr, index] {
        assert!(!String::from_utf8_lossy(&data).contains("999private"));
    }
}

#[test]
fn edit_keeps_adjacent_typescript_overloads_in_source_order() {
    let p = project(
        "=== api.ts
export class Reader {
  read(value: string): string;
  read(value: number): number;
  read(value: any) { return value; }
  reset() {}
}
",
    );
    let out = run(p.root(), &["find", "--edit", "Reader.read"]);
    let answer = text(&out.stdout);
    assert!(answer.contains("api.ts:2-4  Reader.read\n  read(value: string): string;\n  read(value: number): number;\n  read(value: any) { return value; }"), "{answer}");
    assert!(!answer.contains("reset"));
}

#[test]
fn command_refresh_rechecks_nested_ignore_rules_after_warm_start() {
    let p = project(
        "=== .gitignore
*.py
=== src/.gitignore
!main.py
=== src/deep/main.py
def visible(): pass
=== src/deep/secret.py
def hidden(): pass
=== other/main.py
def outside(): pass
",
    );
    let mut warm = p.engine();
    warm.refresh().unwrap();
    let mut engine = mapout::Engine::for_command(p.root()).unwrap();
    engine.refresh().unwrap();
    assert!(engine.graph().file_at("src/deep/main.py").is_some());
    assert!(engine.graph().file_at("src/deep/secret.py").is_none());
    assert!(engine.graph().file_at("other/main.py").is_none());
    p.write("src/deep/.ignore", "main.py\n");
    engine.refresh().unwrap();
    assert!(engine.graph().file_at("src/deep/main.py").is_none());
    p.write("src/deep/.ignore", "!main.py\n");
    p.write("src/deep/main.py", "def renamed(): pass\n");
    let answer = engine.find_edit(&["renamed".into()], 100).unwrap();
    assert!(answer.contains("def renamed()") && !answer.contains("visible"));
}

#[test]
fn pack_is_bounded_redacted_and_shared_with_mcp() {
    let p = project(
        "=== lib.py
import math
def calc(x):
    return math.sqrt(x)
=== test_lib.py
from lib import calc
def test_calc():
    token = 'ghp_1234567890abcdefghijklmnopqrstuvwxyz'
    assert calc(4) == 2
",
    );
    let dir = p.root();
    let out = run(dir, &["find", "--pack", "calc", "calc"]);
    let answer = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(answer.matches("def calc").count(), 1);
    assert!(answer.contains("import math"), "{answer}");
    assert!(answer.contains("assert calc(4)"), "{answer}");
    assert!(!answer.contains("1234567890"), "{answer}");
    let mut command = mapout(dir);
    command.arg("mcp");
    let replies = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"calc calc","pack":true}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"name":"calc","pack":true,"body":true}}}"#,
        ],
    );
    assert_eq!(replies[0]["result"]["content"][0]["text"], answer);
    assert_eq!(replies[1]["result"]["isError"], true);
    let small = run(dir, &["find", "--pack", "calc", "--limit", "50"]);
    assert!(mapout::render::tokens(&text(&small.stdout)) <= 50);
    for flag in ["--body", "--edit", "--guesses", "--json"] {
        assert!(!run(dir, &["find", "--pack", "calc", flag]).status.success());
    }
}

#[test]
fn session_splits_ranges_and_invalidates_changed_cpp() {
    let p = project(
        "=== cache.cc
// first
class Cache {
 public:
  int Size() { return 1; }
};
// last
",
    );
    let read = |id: &str, name: &str| {
        let o = run(p.root(), &["find", "--session", id, name]);
        assert!(o.status.success(), "{}", text(&o.stderr));
        text(&o.stdout)
    };
    assert!(read("task-a", "Cache.Size").contains("return 1;"));
    let more = read("task-a", "cache.cc:1-6");
    assert!(
        more.contains("// first") && more.contains("// last"),
        "{more}"
    );
    assert!(!more.contains("return 1;"));
    assert!(read("task-a", "cache.cc:2-5").contains("4 lines already shown"));
    assert!(read("task-b", "cache.cc:2-5").contains("return 1;"));
    p.write(
        "cache.cc",
        "class Cache { public: int Size() { return 2; } };\n",
    );
    assert!(read("task-a", "Cache.Size").contains("return 2;"));
    let cache = p.root().join(".mapout/seen.bin");
    std::fs::write(&cache, b"corrupt").unwrap();
    assert!(read("task-a", "Cache.Size").contains("return 2;"));
    assert!(run(p.root(), &["remove"]).status.success());
    assert!(!cache.exists());
}

#[test]
fn session_limits_are_resumable_and_scoped_to_indexed_source() {
    let p = project(
        "=== lib.py
# marker_01
# marker_02
# marker_03
# marker_04
# marker_05
# marker_06
# marker_07
# marker_08
# marker_09
# marker_10
# marker_11
# marker_12
# marker_13
# marker_14
# marker_15
# marker_16
# marker_17
# marker_18
# marker_19
# marker_20
=== .gitignore
ignored.py
=== ignored.py
secret=1
=== .env
TEST=secret
",
    );
    let mut all = String::new();
    for _ in 0..6 {
        let o = run(
            p.root(),
            &[
                "find",
                "--session",
                "read1",
                "lib.py:1-20",
                "lib.py:2-6",
                "--limit",
                "50",
            ],
        );
        let page = text(&o.stdout);
        assert!(mapout::render::tokens(&page) <= 50, "{page}");
        all.push_str(&page);
    }
    for i in 1..=20 {
        assert_eq!(all.matches(&format!("marker_{i:02}")).count(), 1, "{all}");
    }
    for path in [
        "lib.py:3-1",
        "lib.py:0-1",
        ".env:1-3",
        "ignored.py:1-2",
        "../lib.py:1-2",
    ] {
        let o = run(p.root(), &["find", "--session", "other", path]);
        assert!(!o.status.success(), "{path}");
    }
}

#[test]
fn session_shares_redacted_coverage_across_cli_and_mcp() {
    let p = project(
        "=== demo.py
def check():
    token = 'ghp_1234567890abcdefghijklmnopqrstuvwxyz'
    return token
",
    );
    let mut command = mapout(p.root());
    command.arg("mcp");
    let replies = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"check","session":"private-id"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"name":"check","session":"private-id","pack":true}}}"#,
        ],
    );
    assert!(replies[0].to_string().contains("return token"));
    assert!(!replies[0].to_string().contains("1234567890"));
    assert!(replies[1].to_string().contains("3 lines already shown"));
    let out = run(
        p.root(),
        &["read", "--session", "private-id", "demo.py:1-3"],
    );
    assert!(text(&out.stdout).contains("3 lines already shown"));
    let bytes = std::fs::read(p.root().join(".mapout/seen.bin")).unwrap();
    let body = String::from_utf8_lossy(&bytes);
    for word in ["private-id", "1234567890", "return token", "demo.py"] {
        assert!(!body.contains(word));
    }
}

#[test]
fn session_batches_mcp_ranges_and_preserves_spaces_in_a_single_path() {
    let p = project(
        "=== a.cc
int first;
int middle;
int last;
=== a b.cc
int spaced;
",
    );
    let mut command = mapout(p.root());
    command.arg("mcp");
    let replies = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"a.cc:1-1 a.cc:3-3","session":"batch"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"name":"a b.cc:1-1","session":"batch"}}}"#,
        ],
    );
    let first = replies[0].to_string();
    assert!(
        first.contains("int first") && first.contains("int last") && !first.contains("middle"),
        "{first}"
    );
    assert!(replies[1].to_string().contains("int spaced"));
}

#[test]
fn session_returns_source_even_if_history_cannot_be_written() {
    let p = small();
    let root = p.root().join("my app");
    std::fs::create_dir(root.join(".mapout/seen.bin")).unwrap();
    let braked = run(&root, &["find", "--session", "id", "--brake", "200", "one"]);
    assert!(!braked.status.success());
    assert!(!text(&braked.stdout).contains("def one"));
    let out = run(&root, &["find", "--session", "id", "one"]);
    assert!(out.status.success());
    let answer = text(&out.stdout);
    assert!(
        answer.contains("history unavailable") && answer.contains("def one"),
        "{answer}"
    );
}

#[test]
fn navigation_is_independent_current_and_bounded() {
    let p = small();
    let dir = p.root().join("my app");
    let lookup = |names: &[&str]| {
        let out = mapout(&dir)
            .args(["find", "--nav"])
            .args(names)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        text(&out.stdout)
    };
    assert_eq!(
        lookup(&["one", "two", "one"]),
        "src/a.py:1-1 one\nsrc/a.py:2-2 two\n"
    );
    assert!(!dir.join(".mapout/index.bin").exists());
    let cache = dir.join(".mapout/nav.bin");
    std::fs::write(&cache, b"bad").unwrap();
    assert!(lookup(&["one", "--body"]).contains("1 def one()"));
    std::fs::write(
        dir.join("src/a.py"),
        "class A:\n    def m(self): pass\nclass B:\n    def m(self): pass\n",
    )
    .unwrap();
    assert_eq!(lookup(&["A.m"]), "src/a.py:2-2 m\n");
    assert_eq!(lookup(&["A.m", "m"]).lines().count(), 2);
    assert!(lookup(&["one"]).contains("no exact definition"));
    std::fs::rename(dir.join("src/a.py"), dir.join("src/b.py")).unwrap();
    assert!(lookup(&["m"]).starts_with("src/b.py:"));
    std::fs::remove_file(dir.join("src/b.py")).unwrap();
    assert!(lookup(&["m"]).contains("no exact definition"));
}

#[test]
fn navigation_filters_inside_definitions_without_repeating_lines() {
    let p = project(
        "=== x.py\nclass C:\n    def f(self):\n        return 42\ndef g():\n    return 17\n",
    );
    let out = run(
        p.root(),
        &["find", "--nav", "C", "C.f", "--lines", "return|pass"],
    );
    assert!(out.status.success(), "{}", text(&out.stderr));
    let answer = text(&out.stdout);
    assert_eq!(answer.matches("return 42").count(), 1);
    assert!(!answer.contains("return 17"));
    assert!(
        !run(p.root(), &["find", "--nav", "C", "--lines", "["])
            .status
            .success()
    );
}

#[test]
fn pack_indexes_nearby_tests_and_folds_only_redundant_declarations() {
    let p = project(
        "=== include/a.hpp
class Widget {
 public:
    int value;
};
=== include/fwd.hpp
class Widget;
class Other;
=== tests/a_test.cc
TEST(WidgetTest, Example) {}
=== lib.py
class Reader:
    pass
=== tests/test_lib.py
class TestReader:
    pass
",
    );
    let packed = run(p.root(), &["find", "--pack", "Widget", "Reader"]);
    let answer = text(&packed.stdout);
    for expected in [
        "int value",
        "forward declaration",
        "TEST(WidgetTest",
        "class TestReader",
    ] {
        assert!(answer.contains(expected), "{answer}");
    }
    assert!(!answer.contains("class Widget;"), "{answer}");
    let only = run(p.root(), &["find", "--pack", "Other"]);
    assert!(text(&only.stdout).contains("class Other;"));
}

#[test]
fn pack_prefers_tests_mentioning_the_requested_symbol() {
    let p = project(
        "=== lib.py
class Widget:
    pass
=== test_lib.py
class Unrelated:
    pass
class Selected:
    def test_use(self):
        return Widget()
",
    );
    let packed = run(p.root(), &["find", "--pack", "Widget"]);
    let answer = text(&packed.stdout);
    assert!(answer.contains("3 class Selected"), "{answer}");
    assert!(!answer.contains("1 class Unrelated"), "{answer}");
}

#[test]
fn pack_keeps_alternative_locations_and_respects_explicit_ranges() {
    let p = project(
        "=== alpha.py
class Widget:
    python_value = 17
=== beta.hpp
class Widget {
    int cpp_value;
};
",
    );
    let packed = run(p.root(), &["find", "--pack", "Widget"]);
    let answer = text(&packed.stdout);
    assert!(answer.contains("other definitions:"), "{answer}");
    assert!(
        answer.contains("alpha.py:1") && answer.contains("beta.hpp:1"),
        "{answer}"
    );
    assert!(!answer.contains("other locations"), "{answer}");
    let exact = run(p.root(), &["find", "--pack", "alpha.py:1", "beta.hpp:1"]);
    let answer = text(&exact.stdout);
    assert!(
        answer.contains("python_value") && answer.contains("cpp_value"),
        "{answer}"
    );
}

#[test]
fn rust_pack_includes_adjacent_impls_once_and_stops_at_unrelated_items() {
    let p = project(
        "=== src/lib.rs
#![deny(missing_docs)]
/// A packed collection.
pub struct Bits(Inner);
struct Inner(u32);
impl Inner {
    fn word(&self) -> u32 { self.0 }
}
impl Bits {
    pub fn get(&self) -> u32 { self.0.word() }
}
struct Unrelated;
impl Unrelated {}
",
    );
    let out = run(p.root(), &["find", "--pack", "Bits", "Bits.get"]);
    let s = text(&out.stdout);
    assert!(out.status.success(), "{s}");
    for item in [
        "#![deny(missing_docs)]",
        "/// A packed collection.",
        "struct Inner",
        "impl Inner",
        "impl Bits",
        "fn get",
    ] {
        assert_eq!(s.matches(item).count(), 1, "{s}");
    }
    assert!(!s.contains("Unrelated"), "{s}");
}

#[test]
fn ts_pack_prefers_root_overloads_and_keeps_explicit_alternatives() {
    let p = project(
        "=== src/math.ts
export function add(x: number): number;
export function add(x: number) { return x + 1; }
=== extensions/pkg/math.ts
export function add(x: number) { return x + 2; }
=== src/math.test.ts
import { add } from './math';
suite('addition', () => {});
",
    );
    let out = run(p.root(), &["find", "--pack", "add"]);
    let s = text(&out.stdout);
    assert!(s.contains("x + 1") && s.contains("): number;"), "{s}");
    assert!(s.contains("possible tests src/math.test.ts:"), "{s}");
    assert!(
        s.contains("extensions/pkg/math.ts:1") && !s.contains("x + 2"),
        "{s}"
    );
    let explicit = run(p.root(), &["find", "--pack", "extensions/pkg/math.ts:1"]);
    assert!(text(&explicit.stdout).contains("x + 2"));
}

#[test]
fn rust_pack_scopes_test_hints_to_the_nearest_crate() {
    let p = project(
        "=== Cargo.toml
[dependencies]
unrelated = '1'
=== pkg/Cargo.toml
[package]
name = 'sample'
autotests = false
[dev-dependencies]
helper = { git = 'https://private.example/secret-repo' }
[[test]]
path = 'tests/check.rs'
[[test]]
path = '../outside.rs'
=== pkg/src/lib.rs
pub struct Reader;
=== pkg/src/other.rs
#[cfg(test)]
mod tests {}
=== pkg/tests/check.rs
mod cases;
fn check() {}
=== outside.rs
fn outside() {}
",
    );
    let out = run(p.root(), &["find", "--pack", "Reader"]);
    let s = text(&out.stdout);
    for expected in [
        "dev-dependencies: helper",
        "autotests=false",
        "pkg/tests/check.rs (modules: cases)",
        "mod tests pkg/src/other.rs:2",
    ] {
        assert!(s.contains(expected), "{s}");
    }
    for hidden in ["unrelated", "outside.rs", "private.example", "secret-repo"] {
        assert!(!s.contains(hidden), "{s}");
    }
}

#[test]
fn pack_finds_language_specific_tests_and_go_imports() {
    let p = project(
        "=== src/math/sum.go
package math
import (
    \"strings\"
)
func Sum() string { return strings.TrimSpace(\"ok\") }
=== src/math/sum_test.go
package math
func TestSum() {}
=== src/math/_gen/sum.go
package math
func Sum() string { return \"copy\" }
=== core/Calc.java
public class Calc {
    public int increment(int x) { return x + 1; }
}
=== tests/TestCalc.java
public class TestCalc {
    public void testIncrement() {}
}
=== lib/foo.c
int multiply(int x) { return x * 2; }
=== tests/test_foo.c
void testMultiply(void) {}
=== lib/get.js
function result() { return 17; }
module.exports = result;
",
    );
    for (name, hint) in [
        ("Sum", "func TestSum"),
        ("increment", "public void testIncrement"),
        ("multiply", "void testMultiply"),
        ("result", "module.exports = result;"),
    ] {
        let out = run(p.root(), &["find", "--pack", name]);
        let answer = text(&out.stdout);
        assert!(answer.contains(hint), "{answer}");
        if name == "Sum" {
            assert!(
                answer.contains("\"strings\"") && answer.contains("_gen/sum.go"),
                "{answer}"
            );
            assert!(!answer.contains("return \"copy\""), "{answer}");
        }
    }
    let out = run(p.root(), &["find", "--pack", "src/math/_gen/sum.go:2"]);
    assert!(text(&out.stdout).contains("return \"copy\""));
}

#[test]
fn pack_does_not_truncate_requested_java_member_behind_its_owner() {
    let fields = (0..130)
        .map(|i| format!("    private int field{i};\n"))
        .collect::<String>();
    let src = format!(
        "=== Example.java\npublic class Example {{\n{fields}    public int value() {{ return 42; }}\n}}\n"
    );
    let p = project(&src);
    let out = run(p.root(), &["find", "--pack", "Example", "value"]);
    let answer = text(&out.stdout);
    assert!(
        answer.contains("selected members only") && answer.contains("return 42;"),
        "{answer}"
    );
    assert!(!answer.contains("field0"));
}

#[test]
fn pack_includes_local_contracts_and_only_the_nearest_go_version() {
    let p = project(
        "=== go.mod
module root
go 1.19
=== sub/go.mod
module private.example/team
go 1.26.2 // internal-note
require private.example/lib v1.0.0
=== sub/math/sum.go
package math

type pair struct { x, y int }

// Sum returns the combined value.
// ghp_1234567890abcdefghijklmnopqrstuvwxyz
func Sum(p pair) int { return twice(p.x) + p.y }

func twice(x int) int { return x + x }
func unused() int { return 991 }
=== Calc.java
class Calc {
    private static final long MASK = 7L;
    private static final long OTHER = 123L;
    /** Keep the low bits. */
    public long truncate(long v) { return v & MASK; }
}
",
    );
    let go = run(p.root(), &["find", "--pack", "Sum"]);
    let s = text(&go.stdout);
    for expected in [
        "sub/go.mod",
        "go 1.26.2",
        "package math",
        "// Sum returns",
        "type pair struct",
        "func twice",
    ] {
        assert!(s.contains(expected), "{s}");
    }
    assert!(s.contains("[redacted]"), "{s}");
    for hidden in [
        "1.19",
        "private.example",
        "internal-note",
        "991",
        "1234567890",
    ] {
        assert!(!s.contains(hidden), "{s}");
    }
    let java = run(p.root(), &["find", "--pack", "truncate"]);
    let s = text(&java.stdout);
    assert!(
        s.contains("Keep the low bits") && s.contains("MASK = 7L"),
        "{s}"
    );
    assert!(!s.contains("OTHER"), "{s}");
    let plain = run(p.root(), &["find", "--edit", "truncate"]);
    assert!(!text(&plain.stdout).contains("MASK = 7L"));
}

#[test]
fn pack_keeps_go_contract_and_scopes_java_method_hints() {
    let p = project(
        "=== report.go
package report
// Build prepares a report.
// It can return early.
// More details.
// Call once.
// Input may be empty.
// Safe to retry.
// This middle line matters.
// Invalid input panics.
// End of contract.
func Build() {}
=== Metrics.java
class Metrics {
    public int score() { return 5; }
    public int other() { return 100; }
    public int other(int n) { return n; }
}
class Elsewhere {
    public int unrelated() { return 987; }
}
",
    );
    let go = run(p.root(), &["find", "--pack", "Build"]);
    assert!(text(&go.stdout).contains("This middle line matters"));
    let java = run(p.root(), &["find", "--pack", "score"]);
    let s = text(&java.stdout);
    assert_eq!(s.matches("other:").count(), 1, "{s}");
    assert!(!s.contains("unrelated") && !s.contains("return 100"), "{s}");
}

#[test]
fn flow_function_is_available_to_both_indexes() {
    let p = project(
        "=== calc.js
/** @flow */
import type {Node} from './types';
export function recalculate(root: Node, retries: number): number {
  return retries + root.count;
}
",
    );
    for mode in ["--nav", "--pack"] {
        let out = run(p.root(), &["find", mode, "recalculate"]);
        let s = text(&out.stdout);
        assert!(out.status.success() && s.contains("calc.js:3-5"), "{s}");
    }
}

#[test]
fn navigation_redacts_before_filtering_multiline_values() {
    let marker = "PRIVATE KEY";
    let p = project(&format!(
        "=== fixture.py
def fixture():
    value = '''-----BEGIN {marker}-----
ABCDEF1234567890
-----END {marker}-----'''
    return value
"
    ));
    for args in [vec!["--body"], vec!["--lines", "ABCDEF|return"]] {
        let out = run(
            p.root(),
            &[&["find", "--nav", "fixture"][..], &args].concat(),
        );
        let s = text(&out.stdout);
        assert!(
            out.status.success() && s.contains("return value") && !s.contains("ABCDEF"),
            "{s}"
        );
    }
}

#[test]
fn native_test_anchors_survive_a_matching_binding() {
    let p = project(
        "=== widget.hpp
class Widget {
 public:
  int count() const;
};
=== widget_test.cc
TEST(WidgetTest, CanCount) {
  Widget w;
}
=== WidgetTest.java
public class WidgetTest {
    public void bindingOnly() {}
}
",
    );
    let out = run(p.root(), &["find", "--pack", "Widget", "WidgetTest"]);
    let s = text(&out.stdout);
    assert!(
        s.contains("widget_test.cc")
            && s.contains("TEST(WidgetTest, CanCount) {")
            && s.contains("WidgetTest.java:")
            && !s.contains("bindingOnly"),
        "{s}"
    );
    let direct = run(p.root(), &["find", "--pack", "WidgetTest"]);
    assert!(text(&direct.stdout).contains("bindingOnly"));
}

#[test]
fn large_python_test_classes_keep_late_test_locations() {
    let filler = "        assert True\n".repeat(500);
    let p = project(&format!(
        "=== core.py
def example():
    return True
=== test_core.py
class TestCore:
    def test_start(self):
{filler}
    def test_last(self):
        assert example()
"
    ));
    let out = run(
        p.root(),
        &[
            "find",
            "--pack",
            "--session",
            "summary",
            "example",
            "TestCore",
        ],
    );
    let follow = run(
        p.root(),
        &["find", "--session", "summary", "test_core.py:3-4"],
    );
    assert!(text(&follow.stdout).contains("assert True"));
    let s = text(&out.stdout);
    assert!(
        s.contains("test_last:") && s.contains("body omitted") && s.contains("return True"),
        "{s}"
    );
}

#[test]
fn bare_c_type_prefers_definition_and_keeps_field_location() {
    let p = project(
        "=== a.h
typedef struct item {
    int count;
} item;
=== b.c
struct other {
    int item;
};
",
    );
    let out = run(p.root(), &["find", "--pack", "item"]);
    let s = text(&out.stdout);
    assert!(
        s.contains("int count") && s.contains("b.c:2") && !s.contains("int item"),
        "{s}"
    );
}

#[test]
fn packed_session_shares_only_delivered_definition_lines() {
    let p = project(
        "=== store.py
# before
def load():
    first = 100
    middle = 200
    return first + middle
# after
",
    );
    let query = |args: &[&str]| {
        let reply = run(p.root(), args);
        assert!(reply.status.success(), "{}", text(&reply.stderr));
        text(&reply.stdout)
    };
    query(&["find", "--session", "s", "store.py:4-4"]);
    let pack = query(&["find", "--pack", "--session", "s", "load"]);
    assert!(
        pack.contains("first = 100")
            && pack.contains("return first + middle")
            && !pack.contains("middle = 200"),
        "{pack}"
    );
    let rest = query(&["find", "--session", "s", "store.py:1-6"]);
    assert!(
        rest.contains("# before") && rest.contains("# after") && !rest.contains("first = 100"),
        "{rest}"
    );
    let repeat = query(&["find", "--pack", "--session", "s", "load"]);
    assert!(
        repeat.contains("4 lines already shown") && !repeat.contains("def load"),
        "{repeat}"
    );
    assert!(query(&["find", "--pack", "--session", "other", "load"]).contains("middle = 200"));
    std::fs::write(p.root().join("store.py"), "def load(): return 999\n").unwrap();
    assert!(query(&["find", "--pack", "--session", "s", "load"]).contains("return 999"));
}

#[test]
fn packed_session_resumes_a_truncated_body_without_losing_lines() {
    let mut fixture = String::from("=== big.py\ndef calculate():\n");
    for n in 0..60 {
        fixture.push_str(&format!("    value_{n:02} = {n}\n"));
    }
    let p = project(&fixture);
    let mut received = String::new();
    for _ in 0..30 {
        let reply = run(
            p.root(),
            &[
                "find",
                "--pack",
                "--session",
                "short",
                "calculate",
                "--limit",
                "100",
            ],
        );
        assert!(reply.status.success(), "{}", text(&reply.stderr));
        received.push_str(&text(&reply.stdout));
        if received.contains("value_59 =") {
            break;
        }
    }
    for n in 0..60 {
        assert_eq!(
            received.matches(&format!("value_{n:02} =")).count(),
            1,
            "{received}"
        );
    }
}

#[test]
fn explicit_ranges_use_only_selected_files_and_preserve_the_full_index() {
    let p = project(
        "=== src/lib.py
def example(): return 17
=== src/helper.py
def helper(): return 123
=== other/file.py
def other(): return 99
",
    );
    let index = p.root().join(".mapout/index.bin");
    let ranges = [
        "find",
        "--session",
        "first",
        "src/lib.py:1-1",
        "src/helper.py:1-1",
    ];
    let out = run(p.root(), &ranges);
    let s = text(&out.stdout);
    assert!(s.contains("return 17") && s.contains("return 123"), "{s}");
    assert!(!index.exists());
    assert!(text(&run(p.root(), &["find", "other"]).stdout).contains("other/file.py"));
    let bytes = std::fs::read(&index).unwrap();
    p.write("src/.gitignore", "helper.py\n");
    p.write("src/lib.py", "def example(): return 18\n");
    let out = run(
        p.root(),
        &[
            "find",
            "--session",
            "second",
            "src/lib.py:1-1",
            "src/helper.py:1-1",
        ],
    );
    let s = text(&out.stdout);
    assert!(
        s.contains("return 18") && !s.contains("return 123") && s.contains("not indexed"),
        "{s}"
    );
    assert_eq!(bytes, std::fs::read(index).unwrap());
}

#[test]
fn cpp_multi_type_pack_keeps_constructor_locations_and_fixture_headers() {
    let p = project(
        "=== pool.hpp
class Pool {
 public:
    Pool();
};
class Holder {
 public:
    int id;
};
=== pool.cc
#include \"pool.hpp\"
Pool::Pool() { int expensive_detail = 42; }
=== pool_test.cc
namespace Store {
class PoolTest : public testing::Test {};
TEST_F(PoolTest, Start) {
    Pool p;
}
}
",
    );
    let out = run(p.root(), &["find", "--pack", "Pool", "Holder"]);
    let s = text(&out.stdout);
    assert!(
        s.contains("pool.cc:2")
            && !s.contains("expensive_detail")
            && s.contains("namespace Store")
            && s.contains("class PoolTest")
            && s.contains("TEST_F(PoolTest, Start)"),
        "{s}"
    );
    assert!(
        text(&run(p.root(), &["find", "--pack", "pool.cc:2"]).stdout).contains("expensive_detail")
    );
}

#[test]
fn brake_is_shared_across_cli_and_mcp_and_resumes_only_unseen_lines() {
    let p = project("=== demo.py\nfirst = 1\nsecond = 2\nthird = 3\n");
    for args in [
        vec!["find", "--brake", "50", "first"],
        vec!["find", "--session", "job", "--brake", "49", "first"],
    ] {
        assert!(!run(p.root(), &args).status.success());
    }
    let mut command = mapout(p.root());
    command.arg("mcp");
    let replies = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"demo.py:1-1","brake":50}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"name":"demo.py:1-1","session":"job","brake":50}}}"#,
        ],
    );
    assert!(replies[0].to_string().contains("requires session"));
    assert!(replies[1].to_string().contains("first = 1"));
    for extra in [vec![], vec!["--brake", "50"]] {
        let mut args = vec!["find", "--session", "job", "demo.py:1-3"];
        args.extend(extra);
        let answer = text(&run(p.root(), &args).stdout);
        assert!(answer.contains("Brake: stop"), "{answer}");
        assert!(!answer.contains("second"));
    }
    let read = |id| {
        text(
            &run(
                p.root(),
                &["find", "--session", id, "--brake", "200", "demo.py:1-3"],
            )
            .stdout,
        )
    };
    let answer = read("job");
    assert!(!answer.contains("first = 1"));
    assert!(
        answer.contains("second = 2") && answer.contains("third = 3"),
        "{answer}"
    );
    assert!(read("fresh").contains("first = 1"));
}

#[test]
fn brake_skips_identical_hints_but_keeps_changed_imports_and_source() {
    let source = "package demo\nimport (\n    \"strings\"\n    \"encoding/json\"\n    \"fmt\"\n)\nfunc Alpha() int { return 10 }\nfunc Beta() int { return 11 }\nfunc UseA() int { return Alpha() }\nfunc UseB() int { return Beta() }\n";
    let p = project(&format!("=== demo.go\n{source}"));
    let read = |name| {
        text(
            &run(
                p.root(),
                &[
                    "find",
                    "--pack",
                    "--session",
                    "go-job",
                    "--brake",
                    "3000",
                    name,
                ],
            )
            .stdout,
        )
    };
    assert!(read("Alpha").contains("encoding/json"));
    let second = read("Beta");
    assert!(
        second.contains("return 11") && second.contains("hints already shown"),
        "{second}"
    );
    assert!(!second.contains("encoding/json"));
    assert!(second.contains("sample calls: demo.go:10"), "{second}");
    let imports = text(&run(p.root(), &["read", "--session", "go-job", "demo.go:2-6"]).stdout);
    assert!(imports.contains("encoding/json"));
    std::fs::write(
        p.root().join("demo.go"),
        source.replace("json", "xml").replace("11", "12"),
    )
    .unwrap();
    let changed = read("Beta");
    assert!(
        changed.contains("encoding/xml") && changed.contains("return 12"),
        "{changed}"
    );
}

#[test]
fn paths_can_be_relative_to_the_current_folder() {
    let p = project(
        "=== .mapout/x
=== top.py
def top(): ...
=== src/a.py
def one(): ...
def two(): one()
=== src/deep/b.py
def three(): ...
=== lib/a.py
def far(): ...
",
    );
    let from = |dir: &str, args: &[&str]| {
        let out = run(&p.root().join(dir), args);
        assert!(out.status.success(), "{dir} {args:?}: {out:?}");
        text(&out.stdout)
    };
    for (dir, args, expected) in [
        ("src", &["find", "a.py:1"][..], "one  src/a.py:1"),
        ("src", &["find", "./a.py:two", "one"], "two  src/a.py:2"),
        ("src/deep", &["find", "../a.py:one"], "one  src/a.py:1"),
        ("src/deep", &["find", "../../lib/a.py:1"], "far  lib/a.py:1"),
        ("src", &["impact", "a.py:1"], "one src/a.py:1"),
        ("src", &["map", "deep"], "three"),
        ("src", &["find", "--session", "s", "a.py:1-1"], "def one()"),
        // What was meant from the root still is.
        ("src", &["find", "lib/a.py:1"], "far  lib/a.py:1"),
        ("src", &["find", "top.py:1"], "top  top.py:1"),
    ] {
        let answer = from(dir, args);
        assert!(answer.contains(expected), "{dir} {args:?}: {answer}");
    }
    let out = run(&p.root().join("src"), &["find", "../../a.py:1"]);
    assert!(!out.status.success());
}

#[cfg(unix)]
#[test]
fn a_linked_home_is_still_the_home_folder() {
    let p = project("=== real/.git/x\n=== real/work/a.py\ndef one(): ...\n");
    std::os::unix::fs::symlink(p.root().join("real"), p.root().join("home")).unwrap();
    let out = mapout(&p.root().join("real/work"))
        .env("HOME", p.root().join("home"))
        .args(["find", "one"])
        .output()
        .unwrap();
    assert!(text(&out.stdout).starts_with("one  a.py:1"), "{out:?}");
    assert!(p.root().join("real/work/.mapout").exists());
}

#[test]
fn ranked_context_shares_coverage_and_refreshes_after_changes() {
    let p = project(
        "=== auth.py
from os import getenv
def refreshTokenExpiry():
    return getenv('TTL')
def refreshDisplay():
    return 123
",
    );
    let query = ["context", "fix token expiry", "--session", "issue"];
    let first = run(p.root(), &query);
    let body = text(&first.stdout);
    assert!(
        body.contains("refreshTokenExpiry") && body.contains("? effects {Environment}"),
        "{body}"
    );
    assert!(!body.contains("return 123"));
    let again = run(p.root(), &["find", "--session", "issue", "auth.py:2-3"]);
    assert!(text(&again.stdout).contains("2 lines already shown"));
    std::fs::write(
        p.root().join("auth.py"),
        "def refresh_token_expiry():\n    return 42\n",
    )
    .unwrap();
    assert!(text(&run(p.root(), &query).stdout).contains("return 42"));
}

#[test]
fn hybrid_distinguishes_aliases_from_literals_and_shares_only_visible_source() {
    let p = project(
        "=== a.py
def ping(): pass
=== b.py
from a import ping as send
send()
msg = 'ping'
password = 'ping_secret'
=== .env
API_KEY=ping_config
",
    );
    let out = run(
        p.root(),
        &["find", "--hybrid", "ping", "--session", "inspect"],
    );
    let s = text(&out.stdout);
    assert!(
        s.contains("use b.py:2") && s.contains("? text b.py:3"),
        "{s}"
    );
    assert!(!s.contains("ping_secret") && !s.contains("ping_config"));
    let out = run(p.root(), &["find", "--session", "inspect", "b.py:2-3"]);
    let s = text(&out.stdout);
    assert!(s.contains("send()") && !s.contains("msg ="), "{s}");
    let out = run(p.root(), &["find", "--hybrid", "not_found_anywhere"]);
    assert!(text(&out.stdout).contains("No match in search window"));
}

#[test]
fn mcp_reports_and_cli_share_a_brake_and_revalidate() {
    let p = project(
        "=== a.py
def ping(): pass
def start(): ping()
",
    );
    let mut command = mapout(p.root());
    command.arg("mcp");
    let replies = session(
        command,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"ping","mode":"context","session":"edit","brake":50}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"impact","arguments":{"name":"ping","session":"edit"}}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find","arguments":{"name":"ping","mode":"hybrid","pack":true}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"find","arguments":{"name":"ping","mode":"hybrid"}}}"#,
        ],
    );
    assert!(replies[0].to_string().contains("def ping"));
    assert!(replies[1].to_string().contains("Brake: stop"));
    assert!(replies[2].to_string().contains("mode excludes"));
    assert!(replies[3].to_string().contains("use a.py:2"));
    for tool in ["map", "surface", "impact"] {
        let mut args = vec![tool, "--session", "edit", "--brake", "3000"];
        if tool == "impact" {
            args.push("ping");
        }
        let first = run(p.root(), &args);
        assert!(first.status.success(), "{}", text(&first.stderr));
        assert!(text(&run(p.root(), &args).stdout).contains("Unchanged report"));
    }
    std::fs::write(p.root().join("a.py"), "def ping(): return 1\n").unwrap();
    assert!(text(&run(p.root(), &["map", "--session", "edit"]).stdout).contains("ping"));
}

#[test]
fn task_phrase_beats_individual_common_names() {
    let p = project(
        "=== a.py
def get(): pass
def snapshot(): pass
def getSnapshot(): return 65
",
    );
    let out = run(p.root(), &["context", "get snapshot", "--limit", "150"]);
    let s = text(&out.stdout);
    assert!(s.contains("return 65") && !s.contains("def get()"), "{s}");
}

#[test]
fn repeat_task_in_a_live_engine_handles_changed_files_and_shifted_indices() {
    use mapout::{Engine, Request};
    let p = project(
        "=== b.py
def token_refresh_callback(): return 19
",
    );
    let mut e = Engine::open(p.root()).unwrap();
    let mut read = || {
        e.query(
            Request::Context("fix token refresh"),
            Some("task"),
            600,
            None,
        )
        .unwrap()
    };
    assert!(read().contains("return 19"));
    std::fs::write(p.root().join("a.py"), "def unrelated(): return 12\n").unwrap();
    let second = read();
    assert!(
        second.contains("already shown") && !second.contains("return 12"),
        "{second}"
    );
    std::fs::write(
        p.root().join("b.py"),
        "def unrelated(): pass\ndef refresh_token_now(): return 23\n",
    )
    .unwrap();
    let third = read();
    assert!(
        third.contains("return 23") && !third.contains("return 19"),
        "{third}"
    );
}

#[test]
fn hybrid_with_a_long_line_does_not_claim_it_was_delivered() {
    let p = project(
        "=== data.py
value = 'needle'
",
    );
    std::fs::write(
        p.root().join("data.py"),
        format!("value = 'needle{}'\n", "x".repeat(300)),
    )
    .unwrap();
    let small = run(
        p.root(),
        &[
            "find",
            "--hybrid",
            "needle",
            "--limit",
            "50",
            "--session",
            "id",
        ],
    );
    assert!(text(&small.stdout).contains("? text data.py:1"));
    let large = run(p.root(), &["find", "--session", "id", "data.py:1-1"]);
    assert!(text(&large.stdout).contains("needlexxx"));
}

#[test]
fn mixed_batch_keeps_existing_targets_when_a_new_api_is_missing() {
    let p = project(
        "=== api.py
def listJoin(): return 18
def listUnlink(): return 24
def listMoveOther(): return 50
",
    );
    let out = run(
        p.root(),
        &["context", "listJoin", "listUnlink", "listMoveRange"],
    );
    let s = text(&out.stdout);
    assert!(
        s.contains("return 18")
            && s.contains("return 24")
            && s.contains("unresolved")
            && !s.contains("return 50"),
        "{s}"
    );
}

#[test]
fn local_edit_shares_only_delivered_anchors_and_keeps_uses_available() {
    let p = project(
        "=== src/api.py
from os import getenv
password = 'sensitive-value'
def first():
    return 21

# keep this separator
def second():
    return 22
marker = 23
=== elsewhere.py
from src.api import first
answer = first()
",
    );
    let args = [
        "context",
        "--local",
        "--session",
        "issue",
        "first",
        "second",
    ];
    let out = run(p.root(), &args);
    let s = text(&out.stdout);
    assert!(out.status.success(), "{}", text(&out.stderr));
    for part in [
        "return 21",
        "return 22",
        "keep this separator",
        "marker = 23",
        "from os import getenv",
    ] {
        assert_eq!(s.matches(part).count(), 1, "{s}");
    }
    assert!(
        !s.contains("sensitive-value") && !s.contains("sample calls:"),
        "{s}"
    );
    let next = run(p.root(), &["find", "--session", "issue", "src/api.py:1-9"]);
    assert!(
        text(&next.stdout).contains("9 lines already shown"),
        "{}",
        text(&next.stdout)
    );
    let regular = run(p.root(), &["find", "first"]);
    assert!(text(&regular.stdout).contains("elsewhere.py"));
    std::fs::write(
        p.root().join("src/api.py"),
        "def first(): return 31\ndef second(): return 32\nmarker = 33\n",
    )
    .unwrap();
    assert!(text(&run(p.root(), &args).stdout).contains("marker = 33"));
}

#[test]
fn local_edit_prioritizes_bodies_and_respects_the_shared_limit() {
    let p = project(
        "=== a.py
before = 1
def compute(): return 2
after = 3
",
    );
    let args = [
        "context",
        "--local",
        "compute",
        "--limit",
        "80",
        "--session",
        "bound",
        "--brake",
        "1000",
    ];
    let out = run(p.root(), &args);
    let s = text(&out.stdout);
    assert!(s.contains("return 2") && !s.contains("after = 3"), "{s}");
    assert!(mapout::render::tokens(&s) <= 80);
    let mut cmd = mapout(p.root());
    cmd.arg("mcp");
    let replies = session(
        cmd,
        &[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"find","arguments":{"name":"a.py:1-3","session":"bound"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"find","arguments":{"mode":"local","name":"compute","session":"other"}}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"find","arguments":{"mode":"local","name":"compute","session":"other"}}}"#,
        ],
    );
    let gaps = replies[0].to_string();
    assert!(
        gaps.contains("before = 1") && gaps.contains("after = 3") && !gaps.contains("return 2"),
        "{gaps}"
    );
    assert!(replies[1].to_string().contains("after = 3"));
    assert!(replies[2].to_string().contains("already shown"));
}

#[test]
fn local_edit_keeps_other_definitions_without_unrelated_imports() {
    let p = project(
        "=== a.py
import time
def shared(): return 11
def unique(): return 12

# Details of the unrelated function
def unrelated(): return 13
=== b.py
import unrelated_module
def shared(): return 21
",
    );
    let out = run(p.root(), &["context", "--local", "shared", "unique"]);
    let s = text(&out.stdout);
    for want in ["return 11", "return 12", "return 21", "import time"] {
        assert!(s.contains(want), "{s}");
    }
    assert!(
        !s.contains("import unrelated_module") && !s.contains("return 13"),
        "{s}"
    );
}

#[test]
fn local_edit_marks_proposed_names_and_excludes_adjacent_functions() {
    let p = project(
        "=== service.py
def save(): return 41
def unrelated(): return 99
",
    );
    let out = run(p.root(), &["context", "--local", "save", "saveBatch"]);
    let s = text(&out.stdout);
    assert!(
        s.contains("return 41")
            && s.contains("saveBatch")
            && s.contains("unresolved")
            && !s.contains("return 99"),
        "{s}"
    );
}

#[test]
fn local_cpp_methods_get_only_their_own_fields() {
    let p = project(
        "=== sample.cpp
class Buffer {
public:
    int len() const { return count_; }
    void reset() { count_ = 0; }
    void reserve(int n);
private:
    int count_;
    char *data_;
};
class Unrelated {
    int secret_field_;
};
",
    );
    let out = run(
        p.root(),
        &[
            "context",
            "--local",
            "--session",
            "change",
            "Buffer.len",
            "Buffer.reset",
        ],
    );
    let s = text(&out.stdout);
    assert!(
        s.contains("int count_;") && s.contains("char *data_;") && !s.contains("secret_field_"),
        "{s}"
    );
    let gap = run(p.root(), &["find", "--session", "change", "sample.cpp:7-8"]);
    assert!(
        text(&gap.stdout).contains("2 lines already shown"),
        "{}",
        text(&gap.stdout)
    );
}
