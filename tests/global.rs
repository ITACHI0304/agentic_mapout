//! Isolate user configuration, even on machines with agents already installed.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn command(home: &Path, dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_mapout"));
    c.current_dir(dir)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("PATH", home);
    c
}

fn run(home: &Path, args: &[&str]) -> String {
    let out = command(home, home).args(args).output().unwrap();
    assert!(out.status.success(), "{:?}", out);
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn register_twice_and_remove_without_touching_other_settings() {
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let files = [
        ".codex/config.toml",
        ".claude.json",
        ".cursor/mcp.json",
        ".gemini/config/mcp_config.json",
        ".gemini/settings.json",
    ];
    for name in files {
        let path = h.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            if name.ends_with("toml") {
                "# keep\nmodel = \"other\"\n"
            } else {
                r#"{"keep":true,"mcpServers":{"other":{"command":"echo"}}}"#
            },
        )
        .unwrap();
    }
    run(h, &["init", "--global", "--dry-run"]);
    assert!(
        fs::read_to_string(h.join(files[0]))
            .unwrap()
            .find("mapout")
            .is_none()
    );
    assert_eq!(run(h, &["init", "--global"]).matches("added").count(), 5);
    let snapshot = || files.map(|p| fs::read_to_string(h.join(p)).unwrap());
    let first = snapshot();
    assert!(
        first
            .iter()
            .all(|s| s.contains("--auto") && s.contains("mapout"))
    );
    assert!(first[2].contains("${workspaceFolder}"));
    assert!(first[1].contains("--claude"));
    assert_eq!(run(h, &["doctor"]).matches("registered").count(), 5);
    run(h, &["init", "--global"]);
    run(h, &["remove", "--global", "--dry-run"]);
    assert_eq!(first, snapshot());
    run(h, &["remove", "--global"]);
    let last = snapshot();
    assert!(
        last.iter()
            .all(|s| s.contains("keep") && s.contains("other") && !s.contains("mapout"))
    );
    assert!(!h.join(".mapout").exists());
    assert!(!h.join("AGENTS.md").exists());
}

#[test]
fn preserve_custom_and_malformed_configs() {
    let h = tempdir().unwrap();
    let h = h.path();
    fs::create_dir(h.join(".codex")).unwrap();
    let json = r#"{"mcpServers":{"mapout":{"command":"custom","args":["mcp"]}}}"#;
    fs::write(h.join(".claude.json"), json).unwrap();
    fs::write(h.join(".codex/config.toml"), "[broken").unwrap();
    for verb in ["init", "remove"] {
        let out = command(h, h).args([verb, "--global"]).output().unwrap();
        assert!(!out.status.success());
        assert_eq!(fs::read_to_string(h.join(".claude.json")).unwrap(), json);
        assert_eq!(
            fs::read_to_string(h.join(".codex/config.toml")).unwrap(),
            "[broken"
        );
    }
}

fn mcp(mut cmd: Command, inputs: &[Value]) -> Vec<Value> {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for line in inputs {
        writeln!(child.stdin.as_mut().unwrap(), "{line}").unwrap()
    }
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn call(id: i32) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"find","arguments":{"name":"probe","pack":true,"session":"shared","brake":1000}}})
}
fn uri(p: &Path) -> String {
    let path = p.to_str().unwrap().replace('\\', "/").replace(' ', "%20");
    format!("file:///{}", path.trim_start_matches('/'))
}
fn project(home: &Path, name: &str) -> std::path::PathBuf {
    let dir = home.join(name);
    fs::create_dir_all(dir.join(".git")).unwrap();
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(
        dir.join("demo.py"),
        format!("def probe(): return '{name}'\n"),
    )
    .unwrap();
    dir
}
#[test]
fn separate_projects_from_nested_working_directories() {
    let home = tempdir().unwrap();
    let h = home.path();
    for name in ["alpha tree", "beta tree"] {
        let dir = project(h, name);
        let mut c = command(h, &dir.join("src"));
        c.args(["mcp", "--auto"])
            .env("CLAUDE_PROJECT_DIR", h.join("alpha tree"));
        let out = mcp(c, &[call(1)]);
        assert!(out[0].to_string().contains(name), "{out:?}");
        assert!(dir.join(".mapout/seen.bin").exists());
        for path in [".mcp.json", "AGENTS.md", ".codex", ".mapout/bin"] {
            assert!(!dir.join(path).exists())
        }
    }
    let mut c = command(h, h);
    c.args(["mcp", "--auto"]);
    assert_eq!(mcp(c, &[call(1)])[0]["result"]["isError"], true);
    assert!(!h.join(".mapout").exists());
}
#[test]
fn switch_workspace_and_fail_closed_on_ambiguous_roots() {
    let home = tempdir().unwrap();
    let h = home.path();
    let a = project(h, "alpha tree");
    let b = project(h, "beta tree");
    let mut c = command(h, &a);
    c.args(["mcp", "--auto"]);
    let change = json!({"jsonrpc":"2.0","method":"notifications/roots/list_changed"});
    let reply = |n, roots: Value| json!({"jsonrpc":"2.0","id":format!("mapout-roots-{n}"),"result":{"roots":roots}});
    let out = mcp(
        c,
        &[
            json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"capabilities":{"roots":{"listChanged":true}}}}),
            call(1),
            reply(1, json!([{"uri":uri(&a)}])),
            change.clone(),
            call(2),
            reply(2, json!([{"uri":uri(&b)}])),
            change.clone(),
            call(3),
            reply(3, json!([{"uri":uri(&a)},{"uri":uri(&b)}])),
            change.clone(),
            call(4),
            reply(4, json!([{"uri":"file://host/share"}])),
            change,
            call(5),
            reply(5, json!([{"uri":uri(h)}])),
        ],
    );
    assert_eq!(out.len(), 11);
    assert_eq!(out[1]["method"], "roots/list");
    assert!(out[2].to_string().contains("alpha tree"));
    assert!(out[4].to_string().contains("beta tree") && !out[4].to_string().contains("alpha tree"));
    for i in [6, 8, 10] {
        assert_eq!(out[i]["result"]["isError"], true)
    }
}

#[test]
fn settings_added_by_a_client_do_not_orphan_the_entry() {
    let home = tempdir().unwrap();
    let h = home.path();
    fs::create_dir(h.join(".codex")).unwrap();
    let run = |args: &[&str]| {
        let mut c = command(h, h);
        c.args(args).output().unwrap()
    };
    assert!(run(&["init", "--global"]).status.success());
    let path = h.join(".codex/config.toml");
    let added = "startup_timeout_sec = 30\n\n[mcp_servers.mapout.tools.find]\napproval_mode = \"approve\"\n";
    fs::write(&path, fs::read_to_string(&path).unwrap() + added).unwrap();
    for args in [
        &["doctor"][..],
        &["init", "--global"],
        &["remove", "--global"],
    ] {
        let out = run(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
    }
    let left = fs::read_to_string(&path).unwrap();
    assert!(!left.contains("mapout"), "{left}");
}

#[test]
fn calls_wait_together_for_roots() {
    let home = tempdir().unwrap();
    let h = home.path();
    let a = project(h, "alpha tree");
    let start = json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{"capabilities":{"roots":{}}}});
    let reply = |body: (&str, Value)| {
        let mut reply = json!({"jsonrpc":"2.0","id":"mapout-roots-1"});
        reply[body.0] = body.1;
        reply
    };
    // Several parallel calls, and a root listed twice.
    let same = json!({"roots":[{"uri":uri(&a)},{"uri":format!("{}/", uri(&a))}]});
    // A client that cannot list its roots leaves the launch folder.
    let refused = json!({"code":-32601,"message":"no"});
    for answer in [("result", same), ("error", refused)] {
        let mut c = command(h, &a);
        c.args(["mcp", "--auto"]);
        let out = mcp(c, &[start.clone(), call(1), call(2), reply(answer)]);
        assert_eq!(out.len(), 4, "{out:?}");
        for response in &out[2..] {
            assert_eq!(response["result"]["isError"], false, "{response}");
        }
    }
}

#[test]
fn agent_specific_roots_override_launch_directory() {
    let home = tempdir().unwrap();
    let h = home.path();
    let wrong = project(h, "launcher");
    let a = project(h, "cursor");
    let b = project(h, "claude");
    let mut c = command(h, &wrong);
    c.args(["mcp", "--auto", "--root"]).arg(&a);
    assert!(
        mcp(c, &[call(1)])[0]
            .to_string()
            .contains("return 'cursor'")
    );
    let mut c = command(h, &wrong);
    c.args(["mcp", "--auto", "--claude"])
        .env("CLAUDE_PROJECT_DIR", &b);
    assert!(
        mcp(c, &[call(1)])[0]
            .to_string()
            .contains("return 'claude'")
    );
    assert!(!wrong.join(".mapout").exists());
}

#[cfg(unix)]
#[test]
fn linked_user_configs_are_never_followed() {
    use std::os::unix::fs::symlink;
    let tmp = tempdir().unwrap();
    let h = tmp.path();
    let other = h.join("other.json");
    fs::write(&other, "{}").unwrap();
    symlink(&other, h.join(".claude.json")).unwrap();
    let out = command(h, h).args(["init", "--global"]).output().unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(other).unwrap(), "{}");
}

#[test]
fn an_entry_that_is_turned_off_is_not_called_registered() {
    let home = tempdir().unwrap();
    let h = home.path();
    fs::create_dir(h.join(".codex")).unwrap();
    fs::write(h.join(".claude.json"), "{}").unwrap();
    run(h, &["init", "--global"]);
    let toml = h.join(".codex/config.toml");
    let text = fs::read_to_string(&toml).unwrap();
    fs::write(&toml, text + "enabled = false\n").unwrap();
    let json = h.join(".claude.json");
    let mut config: Value = serde_json::from_str(&fs::read_to_string(&json).unwrap()).unwrap();
    config["mcpServers"]["mapout"]["disabled"] = true.into();
    fs::write(&json, config.to_string()).unwrap();
    for args in [&["doctor"][..], &["init", "--global"]] {
        let report = run(h, args);
        assert_eq!(report.matches("  turned off ").count(), 2, "{report}");
        // Apps installed on this machine are found as well.
        for agent in ["Codex", "Claude Code"] {
            let line = report.lines().find(|l| l.ends_with(agent)).unwrap();
            assert!(!line.contains("registered"), "{report}");
        }
        assert!(!report.contains("No registered agents"), "{report}");
    }
    let report = run(h, &["remove", "--global"]);
    for agent in ["Codex", "Claude Code"] {
        let line = report.lines().find(|l| l.ends_with(agent)).unwrap();
        assert!(line.contains("removed"), "{report}");
    }
    assert!(!fs::read_to_string(&toml).unwrap().contains("mapout"));
}

#[test]
fn antigravity_shows_the_main_tools_and_old_entries_are_upgraded() {
    let home = tempdir().unwrap();
    let h = home.path();
    fs::create_dir_all(h.join(".gemini/antigravity-ide")).unwrap();
    let path = h.join(".gemini/config/mcp_config.json");
    let read = || -> Value {
        let text = fs::read_to_string(&path).unwrap();
        serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap()
    };
    let eager = json!({"find": {"eager": true}, "impact": {"eager": true}});
    run(h, &["init", "--global"]);
    let fresh = read();
    let entry = &fresh["mcpServers"]["mapout"];
    assert_eq!(entry["tools"], eager);
    let (command, args) = (&entry["command"], &entry["args"]);

    // What an earlier version wrote, and what people make of it.
    let other = json!({"command": "echo", "env": {"A": "b"}});
    let old = json!({"command": command, "args": args, "timeout": 9, "disabledTools": ["map"]});
    let config = json!({"keep": 1, "mcpServers": {"mapout": old, "other": other}});
    let pretty = serde_json::to_string_pretty(&config).unwrap();
    for text in [
        config.to_string(),
        pretty.replace('\n', "\r\n"),
        format!("\u{feff}{pretty}"),
    ] {
        fs::write(&path, &text).unwrap();
        assert!(run(h, &["doctor"]).contains("registered"));
        run(h, &["init", "--global", "--dry-run"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(run(h, &["init", "--global"]).contains("updated"));
        let mut wanted = config.clone();
        wanted["mcpServers"]["mapout"]["tools"] = eager.clone();
        assert_eq!(read(), wanted);
        let after = fs::read_to_string(&path).unwrap();
        assert_eq!(after.starts_with('\u{feff}'), text.starts_with('\u{feff}'));
        assert!(!run(h, &["init", "--global"]).contains("updated"));
        assert_eq!(fs::read_to_string(&path).unwrap(), after);
        run(h, &["remove", "--global"]);
        assert_eq!(read(), json!({"keep": 1, "mcpServers": {"other": other}}));
    }

    // A choice that the user made about tools is theirs.
    let mut chosen = config.clone();
    chosen["mcpServers"]["mapout"]["tools"] = json!({"find": {"eager": false}});
    fs::write(&path, chosen.to_string()).unwrap();
    run(h, &["init", "--global"]);
    assert_eq!(read(), chosen);

    // Other clients do not have this setting.
    fs::write(h.join(".claude.json"), "{}").unwrap();
    run(h, &["init", "--global"]);
    let text = fs::read_to_string(h.join(".claude.json")).unwrap();
    assert!(text.contains("mapout") && !text.contains("eager"), "{text}");
}

#[test]
fn antigravity_is_found_by_any_of_its_folders() {
    for folder in [
        ".gemini/antigravity",
        ".gemini/antigravity-cli",
        ".gemini/antigravity-ide",
        "Applications/Antigravity.app",
    ] {
        let home = tempdir().unwrap();
        fs::create_dir_all(home.path().join(folder)).unwrap();
        run(home.path(), &["init", "--global"]);
        let config = home.path().join(".gemini/config/mcp_config.json");
        assert!(config.exists(), "{folder}");
    }
}
