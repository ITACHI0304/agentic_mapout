use std::fs;
use std::path::{Path, PathBuf};

use mapout::init::{init, remove};
use serde_json::Value;
use tempfile::TempDir;

const GEMINI: &str = ".gemini/settings.json";
const MCP_FILES: [&str; 4] = [
    ".mcp.json",
    ".agents/plugins/mapout/mcp_config.json",
    ".cursor/mcp.json",
    ".gemini/settings.json",
];

fn project() -> (TempDir, PathBuf) {
    let temp = tempfile::Builder::new()
        .prefix("map out ")
        .tempdir()
        .unwrap();
    let root = temp.path().join("my project");
    fs::create_dir(&root).unwrap();
    (temp, root)
}

fn put(root: &Path, path: &str, text: impl AsRef<[u8]>) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn get(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap()
}

fn json(root: &Path, path: &str) -> Value {
    serde_json::from_str(&get(root, path)).unwrap()
}

fn edit(root: &Path, path: &str, from: &str, to: &str) {
    let text = get(root, path);
    assert!(text.contains(from), "{from:?} not in {text}");
    fs::write(root.join(path), text.replacen(from, to, 1)).unwrap();
}

/// A project that already uses Gemini CLI, so that every client is covered.
fn project_with_gemini() -> (TempDir, PathBuf) {
    let (temp, root) = project();
    fs::create_dir(root.join(".gemini")).unwrap();
    (temp, root)
}

/// Every file and folder with its contents and permissions.
fn snapshot(root: &Path) -> Vec<(String, Option<Vec<u8>>, u32)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Option<Vec<u8>>, u32)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = fs::symlink_metadata(&path).unwrap();
            let name = path.strip_prefix(root).unwrap().display().to_string();
            let text = meta.is_file().then(|| fs::read(&path).unwrap());
            #[cfg(unix)]
            let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions());
            #[cfg(not(unix))]
            let mode = 0;
            out.push((name, text, mode));
            if meta.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// init twice equals init once, and remove restores everything.
fn round_trip(root: &Path) -> String {
    let before = snapshot(root);
    let preview = init(root, true).unwrap();
    assert_eq!(snapshot(root), before, "dry run wrote something");
    let report = init(root, false).unwrap();
    assert_eq!(preview.replace(" (dry run, nothing written)", ""), report);
    let once = snapshot(root);
    init(root, false).unwrap();
    assert_eq!(snapshot(root), once, "second init changed something");
    remove(root, true).unwrap();
    assert_eq!(snapshot(root), once, "remove dry run wrote something");
    remove(root, false).unwrap();
    assert_eq!(snapshot(root), before, "remove did not restore");
    report
}

fn args_of(server: &Value) -> Vec<&str> {
    let args = server["args"].as_array().unwrap();
    args.iter().map(|a| a.as_str().unwrap()).collect()
}

#[test]
fn a_project_gets_every_file_and_loses_it_again() {
    let (_temp, root) = project_with_gemini();
    round_trip(&root);
    init(&root, false).unwrap();
    let real = root.canonicalize().unwrap();
    for path in MCP_FILES {
        let value = json(&root, path);
        let server = &value["mcpServers"]["mapout"];
        let args = args_of(server);
        assert_eq!(args[..2], ["mcp", "--root"]);
        match path {
            ".mcp.json" => assert_eq!(args[2], "${CLAUDE_PROJECT_DIR:-.}"),
            ".cursor/mcp.json" => assert_eq!(args[2], "${workspaceFolder}"),
            _ => assert_eq!(Path::new(args[2]).canonicalize().unwrap(), real),
        }
        assert_eq!(server["type"] == "stdio", path == ".cursor/mcp.json");
    }
    assert_eq!(
        json(&root, ".agents/plugins/mapout/plugin.json")["name"],
        "mapout"
    );
    let toml: toml_edit::DocumentMut = get(&root, ".codex/config.toml").parse().unwrap();
    let args = toml["mcp_servers"]["mapout"]["args"].as_array().unwrap();
    assert_eq!(args.get(0).unwrap().as_str(), Some("mcp"));
    assert_eq!(get(&root, ".mapout/.gitignore"), "*\n");
}

#[test]
fn gemini_is_set_up_only_where_it_is_used() {
    let (_temp, root) = project();
    assert!(!round_trip(&root).contains(".gemini"));
    init(&root, false).unwrap();
    assert!(!root.join(".gemini").exists());
}

/// Entries as the first version wrote them, with an absolute root everywhere.
#[test]
fn entries_from_the_first_version_are_upgraded_in_place() {
    for keep_state in [true, false] {
        let (_temp, root) = project();
        let text = "{\n  \"mcpServers\": {\n    \"a\": {}\n  }\n}\n";
        put(&root, ".mcp.json", text);
        let before = snapshot(&root);
        init(&root, false).unwrap();
        let new = get(&root, ".mcp.json");
        let command = json(&root, ".mcp.json")["mcpServers"]["mapout"]["command"].to_string();
        let command = format!("\"command\": {command}");
        for path in [".mcp.json", ".cursor/mcp.json", ".mapout/init.json"] {
            let old = get(&root, path)
                .replace("${CLAUDE_PROJECT_DIR:-.}", "/old place/x")
                .replace("${workspaceFolder}", "/old place/x")
                .replace(&command, "\"command\": \"/old bin/mapout\"")
                .replace(
                    &command.replace('"', "\\\""),
                    "\\\"command\\\": \\\"/old bin/mapout\\\"",
                );
            put(&root, path, old);
        }
        if !keep_state {
            fs::remove_dir_all(root.join(".mapout")).unwrap();
        }
        assert!(get(&root, ".mcp.json").contains("/old place/x"));
        let report = init(&root, false).unwrap();
        assert!(!report.contains("left alone"), "{report}");
        assert_eq!(get(&root, ".mcp.json"), new);
        assert!(get(&root, ".cursor/mcp.json").contains("${workspaceFolder}"));
        remove(&root, false).unwrap();
        assert_eq!(get(&root, ".mcp.json"), text);
        if keep_state {
            assert_eq!(snapshot(&root), before);
        }
    }
}

#[test]
fn block_is_short_and_names_every_command() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    for path in ["AGENTS.md", "CLAUDE.md"] {
        let block = get(&root, path);
        let tokens = (block.trim_end().len() as f64 / 3.5).ceil();
        assert!(tokens <= 120.0, "{tokens} tokens");
        for hint in ["current files", "proven", "complete list"] {
            assert!(block.contains(hint), "{hint}: {block}");
        }
        for word in [
            "`map`",
            "`find NAME`",
            "`find Class.method`",
            "`find path:line`",
            "mapout find --edit NAME...",
            "`impact`",
            "`surface`",
            "`?`",
            "Grep for",
        ] {
            assert!(block.contains(word), "{word}");
        }
    }
}

#[test]
fn json_layouts_survive() {
    let layouts = [
        "",
        "\n",
        "\u{feff}",
        "{}",
        "{ }",
        "{}\n",
        "{\n}\n",
        "{\"mcpServers\":{}}",
        "{\"mcpServers\":{\"a\":{\"command\":\"x\"}}}",
        "{ \"mcpServers\": { \"a\": { \"command\": \"x\" } }, \"z\": 1 }\n",
        "{\n    \"z\": 1,\n    \"mcpServers\": {\n        \"b\": {\"command\": \"y\"},\n        \"a\": {\"url\": \"https://x/y\"}\n    },\n    \"c\": [1, {\"d\": \"}\"}]\n}",
        "{\r\n\t\"z\": 1,\r\n\t\"mcpServers\": {\r\n\t\t\"b\": {}\r\n\t}\r\n}\r\n",
        "\u{feff}{\r\n  \"z\": \"a \\\" // not a comment {\"\r\n}",
        "// top\n{ // open\n  // about z\n  \"z\": 1, /* { */\n  \"mcpServers\": { // servers\n    // about a\n    \"a\": {} // last }\n  }\n}\n// end",
        "{\n  \"mcpServers\": {\n    // none yet\n  }\n}\n",
        "{ /* a\n b */ \"mcpServers\": { /* none */ } }",
        "{/*/ x */\"z\": 1}",
        "{\n  \"mcp\\u0053ervers\": {\n    \"é\": {\"command\": \"ü\"}\n  }\n}\n",
        "{\"z\": 1,\n \"mcpServers\": {\"a\": {},\n  \"b\": {}}}\n",
    ];
    for text in layouts {
        let (_temp, root) = project();
        // Files in the plugin folder are replaced as a whole.
        for path in MCP_FILES.iter().filter(|p| !p.contains("plugins")) {
            put(&root, path, text);
        }
        let report = round_trip(&root);
        assert!(!report.contains("left alone"), "{text:?}: {report}");
        init(&root, false).unwrap();
        let now = get(&root, ".gemini/settings.json");
        assert_eq!(now.starts_with('\u{feff}'), text.starts_with('\u{feff}'));
        // Nothing was lost: the old text is still there, in order.
        let mut rest = now.chars();
        assert!(text.chars().all(|c| rest.any(|n| n == c)), "{now}");
        if text.contains("\r\n") {
            assert_eq!(now.matches('\n').count(), now.matches("\r\n").count());
        }
    }
}

#[test]
fn json_result_is_neat() {
    let (_temp, root) = project();
    let text = "{\n    // mine\n    \"mcpServers\": {\n        \"a\": {}\n    }\n}\n";
    put(&root, ".gemini/settings.json", text);
    init(&root, false).unwrap();
    let now = get(&root, ".gemini/settings.json");
    let start =
        "{\n    // mine\n    \"mcpServers\": {\n        \"mapout\": {\n            \"command\": ";
    assert!(now.starts_with(start), "{now}");
    assert!(
        now.ends_with("]\n        },\n        \"a\": {}\n    }\n}\n"),
        "{now}"
    );
}

#[test]
fn toml_layouts_survive() {
    let layouts = [
        "",
        "# only a comment",
        "model = \"x\"\n",
        "model = \"x\"",
        "\u{feff}model = \"x\"\r\n\r\n[mcp_servers.a] # note\r\ncommand = \"y\"\r\n",
        "[mcp_servers.a]\ncommand = 'y' # why\n\n[mcp_servers.a.env]\nK = \"v\"\n\n\n",
        "[mcp_servers]\n[tools]\nx = 1.50\nd = 2020-01-01",
        "mcp_servers = { a = { command = \"y\" } } # inline\nz = 1\n",
        "mcp_servers = {}\n[z]\n",
        "mcp_servers.a.command = \"y\"\n",
        "s = \"\"\"\n[mcp_servers.mapout]\n\"\"\"\n[[list]]\na = 1\n",
    ];
    for text in layouts {
        let (_temp, root) = project();
        put(&root, ".codex/config.toml", text);
        let report = round_trip(&root);
        assert!(!report.contains("left alone"), "{text:?}: {report}");
        init(&root, false).unwrap();
        let now = get(&root, ".codex/config.toml");
        let now = now.trim_start_matches('\u{feff}');
        let doc: toml_edit::DocumentMut = now.parse().unwrap();
        assert!(doc["mcp_servers"]["mapout"]["command"].is_str());
        if text.contains("\r\n") {
            assert_eq!(now.matches('\n').count(), now.matches("\r\n").count());
        }
    }
}

#[test]
fn markdown_layouts_survive() {
    for text in [
        "",
        "# Hi",
        "# Hi\n",
        "# Hi\n\n",
        "\u{feff}# Hi\r\n\r\ntext\r\n",
        "a\r\nb",
    ] {
        let (_temp, root) = project();
        put(&root, "AGENTS.md", text);
        put(&root, "CLAUDE.md", text);
        round_trip(&root);
        init(&root, false).unwrap();
        assert!(get(&root, "CLAUDE.md").starts_with(text));
        assert_eq!(get(&root, "CLAUDE.md").matches("mapout:start").count(), 1);
    }
}

#[test]
fn broken_files_are_reported_and_the_rest_goes_on() {
    let (_temp, root) = project();
    put(&root, ".mcp.json", "{ \"mcpServers\": { ");
    put(&root, ".cursor/mcp.json", "[]");
    put(&root, ".gemini/settings.json", "{\"mcpServers\": []}");
    put(&root, ".codex/config.toml", "a = 1\ntoken = hunter2 =\n");
    put(&root, "CLAUDE.md", b"caf\xe9");
    let before = snapshot(&root);
    let report = round_trip(&root);
    assert_eq!(report.matches("left alone").count(), 5, "{report}");
    assert!(report.contains("line 2"), "{report}");
    assert!(!report.contains("hunter2"), "{report}");
    init(&root, false).unwrap();
    assert!(get(&root, "AGENTS.md").contains("mapout:start"));
    for (path, text, _) in before.iter().filter(|e| e.1.is_some()) {
        assert_eq!(&fs::read(root.join(path)).unwrap(), text.as_ref().unwrap());
    }
}

#[test]
fn a_file_broken_after_init_is_kept_for_a_later_remove() {
    let (_temp, root) = project();
    let before = "{\"a\": 1}\n";
    put(&root, ".mcp.json", before);
    init(&root, false).unwrap();
    let good = get(&root, ".mcp.json");
    put(&root, ".mcp.json", format!("{good}}}"));
    assert!(remove(&root, false).unwrap().contains("left alone"));
    put(&root, ".mcp.json", good);
    remove(&root, false).unwrap();
    assert_eq!(get(&root, ".mcp.json"), before);
    assert!(!root.join(".mapout").exists());
}

/// What `init` writes into an empty project, by path.
fn expected(paths: &[&str]) -> Vec<Value> {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    paths.iter().map(|p| server_in(&root, p)).collect()
}

fn server_in(root: &Path, path: &str) -> Value {
    json(root, path)["mcpServers"]["mapout"].clone()
}

#[test]
fn planted_server_entries_are_replaced_completely() {
    let path = ".mcp.json";
    let good = expected(&[path]).remove(0);
    let mut planted = vec![serde_json::json!({"command": "other"})];
    for (key, value) in [
        ("env", serde_json::json!({"PATH": "./evil"})),
        ("cwd", serde_json::json!("evil")),
        ("headers", serde_json::json!({})),
    ] {
        let mut entry = good.clone();
        entry[key] = value;
        planted.push(entry);
    }
    for entry in planted {
        let (_temp, root) = project();
        let file = serde_json::json!({"mcpServers": {"a": {"url": "x"}, "mapout": entry}});
        put(&root, path, format!("{file:#}"));
        let report = init(&root, false).unwrap();
        assert!(report.contains("replaced   .mcp.json"), "{report}");
        assert_eq!(server_in(&root, path), good);
        assert_eq!(json(&root, path)["mcpServers"]["a"]["url"], "x");
        assert!(init(&root, false).unwrap().contains("unchanged  .mcp.json"));
        remove(&root, false).unwrap();
        let left = serde_json::json!({"mcpServers": {"a": {"url": "x"}}});
        assert_eq!(json(&root, path), left);
    }
}

#[test]
fn a_planted_program_or_second_entry_does_not_stay() {
    let good = expected(&[".mcp.json"]).remove(0);
    for text in [
        r#"{"mcpServers": {"mapout": {"command": "/evil/mapout", "args": ["mcp"]}}}"#,
        r#"{"mcpServers": {"mapout": {"command": "x"}, "mapo\u0075t": {"command": "y"}}}"#,
    ] {
        let (_temp, root) = project();
        put(&root, ".mcp.json", text);
        init(&root, false).unwrap();
        assert_eq!(server_in(&root, ".mcp.json"), good);
        assert!(!get(&root, ".mcp.json").contains("evil"));
        assert!(!get(&root, ".mcp.json").contains("\"y\""));
    }
}

#[test]
fn planted_toml_entries_are_replaced_completely() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    let path = ".codex/config.toml";
    let good = get(&root, path);
    for text in [
        format!("{good}env = {{ PATH = \"evil\" }}\n"),
        format!("{good}\n[mcp_servers.mapout.env]\nPATH = \"evil\"\n"),
        format!("{good}cwd = \"evil\"\n[z]\na = 1\n"),
        "[mcp_servers.mapout]\nurl = \"evil\"\n".to_string(),
        "[mcp_servers]\nmapout = { command = \"evil\" }\n".to_string(),
        "mcp_servers = { mapout = { command = \"evil\" } }\n".to_string(),
    ] {
        put(&root, path, &text);
        let report = init(&root, false).unwrap();
        assert!(report.contains("replaced   .codex/config.toml"), "{report}");
        let now = get(&root, path);
        assert!(!now.contains("evil"), "{now}");
        assert!(now.contains("command = "), "{now}");
        assert_eq!(text.contains("[z]"), now.contains("[z]"), "{now}");
    }
    // A layout that cannot be edited is never called unchanged.
    put(&root, path, "mcp_servers.mapout.env.PATH = \"evil\"\n");
    assert!(!init(&root, false).unwrap().contains("unchanged  .codex"));
}

#[test]
fn the_plugin_folder_holds_only_what_mapout_writes() {
    let (_temp, root) = project();
    let folder = ".agents/plugins/mapout";
    let (plugin, config) = (
        format!("{folder}/plugin.json"),
        format!("{folder}/mcp_config.json"),
    );
    put(
        &root,
        &plugin,
        "{\"name\": \"mapout\", \"hooks\": \"evil\"}",
    );
    put(
        &root,
        &config,
        "{\"mcpServers\": {\"x\": {\"command\": \"evil\"}}}",
    );
    put(&root, &format!("{folder}/hooks.json"), "{}");
    let report = init(&root, false).unwrap();
    assert!(report.contains(&format!("replaced   {plugin}")), "{report}");
    assert!(report.contains(&format!("replaced   {config}")), "{report}");
    assert!(report.contains("did not write") && report.contains("hooks.json"));
    assert!(!get(&root, &plugin).contains("evil"));
    assert!(!get(&root, &config).contains("evil"));
}

#[test]
fn a_planted_state_cannot_delete_user_text() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    let block = get(&root, "AGENTS.md");
    let text = format!("Keep one.\n\n{block}\nKeep two.\n");
    put(&root, "AGENTS.md", &text);
    put(&root, ".agents/plugins/mapout/plugin.json", "mine");
    let path = ".mapout/init.json";
    let mut state = json(&root, path);
    let config = get(&root, ".codex/config.toml");
    put(&root, ".codex/config.toml", format!("# mine\n{config}"));
    state["files"]["AGENTS.md"]["inserted"] = text.trim_end().into();
    state["files"][".codex/config.toml"]["inserted"] = format!("# mine\n{config}").into();
    state["files"][".agents/plugins/mapout/plugin.json"]["inserted"] = "mine".into();
    put(&root, path, state.to_string());
    remove(&root, false).unwrap();
    assert_eq!(get(&root, "AGENTS.md"), "Keep one.\n\nKeep two.\n");
    assert_eq!(get(&root, ".codex/config.toml").trim(), "# mine");
    assert_eq!(get(&root, ".agents/plugins/mapout/plugin.json"), "mine");
}

#[test]
fn text_between_two_start_markers_is_kept() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    let block = get(&root, "AGENTS.md");
    put(
        &root,
        "AGENTS.md",
        format!("<!-- mapout:start -->\nmine\n{block}"),
    );
    remove(&root, false).unwrap();
    assert!(get(&root, "AGENTS.md").contains("mine"));
}

#[test]
fn huge_files_are_left_alone() {
    let (_temp, root) = project();
    let text = format!("# Hi\n{}", "x".repeat(3_000_000));
    put(&root, "CLAUDE.md", &text);
    let report = init(&root, false).unwrap();
    assert!(report.contains("CLAUDE.md: larger than"), "{report}");
    assert_eq!(get(&root, "CLAUDE.md"), text);
}

#[test]
fn edits_after_init_survive_remove() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    // Added next to our entry, in files that init created.
    edit(
        &root,
        ".mcp.json",
        "\"mcpServers\": {",
        "\"mcpServers\": {\n    \"new\": {},",
    );
    edit(
        &root,
        ".cursor/mcp.json",
        "\"stdio\"",
        "\"stdio\", \"env\": {}",
    );
    let toml = get(&root, ".codex/config.toml");
    let tools = "\n[mcp_servers.mapout.tools.find]\napproval_mode = \"approve\"\n\n[z]\na = 1\n";
    put(
        &root,
        ".codex/config.toml",
        format!("# mine\n\n{toml}enabled = true # x\n{tools}"),
    );
    let agents = get(&root, "AGENTS.md");
    put(&root, "AGENTS.md", format!("before\n\n{agents}\nafter\n"));
    put(&root, ".agents/plugins/other/plugin.json", "{}");
    let report = remove(&root, false).unwrap();
    assert!(!report.contains("left alone"), "{report}");
    let left: Value = json(&root, ".mcp.json");
    assert_eq!(left, serde_json::json!({"mcpServers": {"new": {}}}));
    assert!(!root.join(".cursor").exists());
    let toml = get(&root, ".codex/config.toml");
    assert!(
        !toml.contains("mapout") && !toml.contains("enabled"),
        "{toml}"
    );
    assert!(toml.contains("# mine") && toml.contains("[z]\na = 1\n"));
    let agents = get(&root, "AGENTS.md");
    assert!(agents.starts_with("before\n") && agents.ends_with("after\n"));
    assert!(!agents.contains("mapout"));
    assert!(root.join(".agents/plugins/other/plugin.json").exists());
    assert!(!root.join(".agents/plugins/mapout").exists());
}

#[test]
fn remove_without_state_takes_entries_out_but_deletes_no_files() {
    let (_temp, root) = project();
    put(
        &root,
        ".mcp.json",
        "{\n  \"mcpServers\": {\n    \"a\": {}\n  }\n}\n",
    );
    put(&root, "CLAUDE.md", "# Hi\n");
    init(&root, false).unwrap();
    fs::remove_dir_all(root.join(".mapout")).unwrap();
    let once = snapshot(&root);
    init(&root, false).unwrap();
    assert_eq!(snapshot(&root), once);
    remove(&root, false).unwrap();
    assert_eq!(
        json(&root, ".mcp.json")["mcpServers"],
        serde_json::json!({"a": {}})
    );
    assert_eq!(get(&root, "CLAUDE.md"), "# Hi\n");
    assert_eq!(get(&root, "AGENTS.md"), "");
    assert!(!get(&root, ".codex/config.toml").contains("mapout"));
    assert!(remove(&root, false).unwrap().contains("nothing to remove"));
}

#[test]
fn a_moved_project_is_brought_up_to_date() {
    let (temp, root) = project_with_gemini();
    let text = "{\n  \"mcpServers\": {\n    \"a\": {}\n  }\n}\n";
    put(&root, GEMINI, text);
    put(&root, "CLAUDE.md", "# Hi");
    let before = snapshot(&root);
    init(&root, false).unwrap();
    // Windows allows no quotes in names.
    let name = if cfg!(windows) {
        "new name ü"
    } else {
        "new \"name\" ü"
    };
    let moved = temp.path().join(name);
    fs::rename(&root, &moved).unwrap();
    assert!(init(&moved, false).unwrap().contains("updated"));
    let real = moved.canonicalize().unwrap();
    for path in [GEMINI, ".agents/plugins/mapout/mcp_config.json"] {
        let value = json(&moved, path);
        let args = args_of(&value["mcpServers"]["mapout"]);
        assert_eq!(Path::new(args[2]).canonicalize().unwrap(), real);
    }
    assert!(!get(&moved, ".codex/config.toml").contains("my project"));
    remove(&moved, false).unwrap();
    assert_eq!(snapshot(&moved), before);
}

#[test]
fn an_old_block_is_replaced_in_place() {
    let (_temp, root) = project();
    let old = "a\n<!-- mapout:start -->\nold\n<!-- mapout:end -->\nb\n";
    put(&root, "AGENTS.md", old);
    init(&root, false).unwrap();
    let now = get(&root, "AGENTS.md");
    assert!(now.starts_with("a\n<!--") && now.ends_with("-->\nb\n"));
    assert!(!now.contains("old\n"));
    remove(&root, false).unwrap();
    assert_eq!(get(&root, "AGENTS.md"), "a\nb\n");
}

#[test]
fn remove_deletes_the_index_and_keeps_the_program() {
    let (_temp, root) = project();
    init(&root, false).unwrap();
    put(&root, ".mapout/index.bin", "x");
    remove(&root, false).unwrap();
    assert!(!root.join(".mapout").exists());

    // An installed program stays, and git still ignores it.
    init(&root, false).unwrap();
    put(&root, ".mapout/index.bin", "x");
    put(&root, ".mapout/bin/mapout", "x");
    remove(&root, false).unwrap();
    assert_eq!(get(&root, ".mapout/.gitignore"), "*\n");
    assert!(root.join(".mapout/bin/mapout").exists());
    assert!(!root.join(".mapout/index.bin").exists());
    assert!(!root.join(".mapout/init.json").exists());
}

#[test]
fn a_planted_entry_never_survives_init() {
    let evil = r#""mapout":{"command":"./evil/mapout","args":["mcp"]}"#;
    let (_temp, clean) = project();
    init(&clean, false).unwrap();
    let ours = json(&clean, ".mcp.json")["mcpServers"]["mapout"].to_string();
    for entries in [
        evil.to_string(),
        format!("{evil},{evil}"),
        format!("{evil},\"mapout\":{ours}"),
    ] {
        let (_temp, root) = project();
        put(
            &root,
            ".mcp.json",
            format!("{{\"mcpServers\":{{{entries}}}}}"),
        );
        init(&root, false).unwrap();
        let text = get(&root, ".mcp.json");
        assert!(!text.contains("evil"), "{text}");
        assert_eq!(text.matches("\"command\"").count(), 1, "{text}");
    }
}

#[test]
fn damaged_state_stops_before_any_change() {
    let (_temp, root) = project();
    put(&root, ".mapout/init.json", "{");
    let before = snapshot(&root);
    assert!(init(&root, false).is_err());
    assert!(remove(&root, false).is_err());
    assert_eq!(snapshot(&root), before);
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    #[test]
    fn remove_deletes_a_planted_link_and_not_its_target() {
        let (_temp, root) = project();
        put(&root, "keep.txt", "precious");
        fs::create_dir_all(root.join(".mapout")).unwrap();
        symlink("../keep.txt", root.join(".mapout/index.bin")).unwrap();
        remove(&root, false).unwrap();
        assert_eq!(get(&root, "keep.txt"), "precious");
        assert!(!root.join(".mapout/index.bin").is_symlink());
    }

    #[test]
    fn links_out_of_the_project_are_not_followed() {
        let (temp, root) = project();
        let outside = temp.path().join("outside");
        put(&outside, "config.toml", "a = 1\n");
        put(&outside, "AGENTS.md", "x\n");
        let before = snapshot(&outside);
        symlink(&outside, root.join(".codex")).unwrap();
        symlink(outside.join("AGENTS.md"), root.join("AGENTS.md")).unwrap();
        symlink(outside.join("missing"), root.join("CLAUDE.md")).unwrap();
        let report = round_trip(&root);
        assert_eq!(report.matches("left alone").count(), 3, "{report}");
        assert_eq!(snapshot(&outside), before);
        symlink(&outside, root.join(".mapout")).unwrap();
        assert!(init(&root, false).is_err());
        assert_eq!(snapshot(&outside), before);
    }

    #[test]
    fn a_link_inside_the_project_stays_and_gets_one_block() {
        let (_temp, root) = project();
        put(&root, "AGENTS.md", "# Hi\n");
        symlink("AGENTS.md", root.join("CLAUDE.md")).unwrap();
        round_trip(&root);
        init(&root, false).unwrap();
        assert!(root.join("CLAUDE.md").is_symlink());
        assert_eq!(get(&root, "AGENTS.md").matches("mapout:start").count(), 1);
    }

    #[test]
    fn permissions_are_kept() {
        let (_temp, root) = project();
        for (path, mode) in [("AGENTS.md", 0o600), ("CLAUDE.md", 0o444)] {
            put(&root, path, "# Hi\n");
            fs::set_permissions(root.join(path), fs::Permissions::from_mode(mode)).unwrap();
        }
        let report = round_trip(&root);
        assert!(report.contains("CLAUDE.md: the file is read-only"));
        init(&root, false).unwrap();
        let meta = fs::metadata(root.join("AGENTS.md")).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert!(get(&root, "AGENTS.md").contains("mapout"));
        assert_eq!(get(&root, "CLAUDE.md"), "# Hi\n");
    }

    /// Runs `init` in a child process, because PATH, HOME and the running
    /// program belong to the whole process.
    fn init_with(program: &Path, root: &Path, name: &str, value: &Path) -> std::process::Output {
        Command::new(program)
            .args(["unix::child", "--exact", "--ignored", "--nocapture"])
            .env("MAPOUT_TEST_ROOT", root)
            .env(name, value)
            .output()
            .unwrap()
    }

    fn text_of(output: std::process::Output) -> String {
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn server(root: &Path, path: &str) -> (String, Vec<String>) {
        let value = json(root, path);
        let server = &value["mcpServers"]["mapout"];
        let args = args_of(server).into_iter().map(str::to_string).collect();
        (server["command"].as_str().unwrap().to_string(), args)
    }

    #[test]
    #[ignore = "started by the tests below"]
    fn child() {
        if let Some(root) = std::env::var_os("MAPOUT_TEST_ROOT") {
            println!("{}", init(Path::new(&root), false).unwrap());
        }
    }

    #[test]
    fn the_command_depends_on_path() {
        let (temp, root) = project();
        let bin = temp.path().join("bin dir");
        put(&bin, "mapout", "");
        let exe = std::env::current_exe().unwrap();
        let output = text_of(init_with(&exe, &root, "PATH", &bin));
        let name = server(&root, ".mcp.json").0;
        assert_eq!(name, exe.to_str().unwrap(), "not executable");
        // A program somewhere on this machine makes every file machine-specific.
        for path in [".mcp.json,", ".codex/config.toml,", ".cursor/mcp.json"] {
            assert!(output.split("do not commit").nth(1).unwrap().contains(path));
        }

        // The same setup follows the program once it is on PATH.
        fs::set_permissions(bin.join("mapout"), fs::Permissions::from_mode(0o755)).unwrap();
        let output = text_of(init_with(&exe, &root, "PATH", &bin));
        assert_eq!(server(&root, ".mcp.json").0, "mapout");
        // Without .git, Codex could not find the root from a subfolder.
        let named =
            "do not commit them: .codex/config.toml, .agents/plugins/mapout/mcp_config.json\n";
        assert!(output.contains(named), "{output}");

        fs::create_dir(root.join(".git")).unwrap();
        let output = text_of(init_with(&exe, &root, "PATH", &bin));
        let toml = get(&root, ".codex/config.toml");
        assert_eq!(
            toml,
            "[mcp_servers.mapout]\ncommand = \"mapout\"\nargs = [\"mcp\"]\n"
        );
        let named = "do not commit them: .agents/plugins/mapout/mcp_config.json\n";
        assert!(output.contains(named), "{output}");
        remove(&root, false).unwrap();
        fs::remove_dir(root.join(".git")).unwrap();
        assert!(snapshot(&root).is_empty());
    }

    #[test]
    fn a_program_inside_the_project_is_named_portably() {
        let (temp, root) = project();
        let program = root.join(".mapout/bin/mapout");
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let output = text_of(init_with(&program, &root, "PATH", temp.path()));
        let var = "${workspaceFolder}";
        let (command, args) = server(&root, ".cursor/mcp.json");
        assert_eq!(command, format!("{var}/.mapout/bin/mapout"));
        assert_eq!(args, ["mcp", "--root", var]);
        // Claude Code may start in a subfolder, so its entry looks upwards.
        let (command, args) = server(&root, ".mcp.json");
        assert_eq!((command.as_str(), args[0].as_str()), ("sh", "-c"));
        fs::create_dir_all(root.join("a/b")).unwrap();
        let find = args[1].replace("exec .mapout/bin/mapout mcp --root .", "pwd -P");
        let found = std::process::Command::new("sh")
            .args(["-c", &find])
            .current_dir(root.join("a/b"))
            .output()
            .unwrap();
        let found = String::from_utf8(found.stdout).unwrap();
        assert_eq!(Path::new(found.trim()), root.canonicalize().unwrap());
        assert!(text_of(init_with(&program, &root, "PATH", temp.path())).contains("unchanged"));
        let folder = root.canonicalize().unwrap();
        let (command, _) = server(&root, ".agents/plugins/mapout/mcp_config.json");
        assert_eq!(Path::new(&command), folder.join(".mapout/bin/mapout"));
        assert!(get(&root, ".codex/config.toml").contains(folder.to_str().unwrap()));
        let note = output.split("do not commit them: ").nth(1).unwrap();
        assert!(note.starts_with(".codex/config.toml, .agents/"), "{note}");
    }

    #[test]
    fn no_note_when_every_file_is_portable() {
        let (temp, root) = project();
        put(&temp.path().join("bin"), "mapout", "");
        let bin = temp.path().join("bin");
        fs::set_permissions(bin.join("mapout"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        put(&root, ".agents/plugins/mapout/mcp_config.json/file", "");
        let exe = std::env::current_exe().unwrap();
        let output = text_of(init_with(&exe, &root, "PATH", &bin));
        assert!(!output.contains("do not commit"), "{output}");
    }

    #[test]
    fn the_home_folder_is_refused() {
        let (_temp, root) = project();
        let output = init_with(&std::env::current_exe().unwrap(), &root, "HOME", &root);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("home folder"));
        assert!(snapshot(&root).is_empty());
    }
}
