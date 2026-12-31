use anyhow::{Result, bail};
use mapout::mcp::{Tools, serve};
use serde_json::{Map, Value, json};

#[derive(Default)]
struct Mock(usize);
impl Tools for Mock {
    fn call(&mut self, name: &str, args: &Map<String, Value>) -> Result<String> {
        self.0 += 1;
        match args.get("name").and_then(Value::as_str) {
            Some("panic") => panic!("test"),
            Some("fail") => bail!("missing symbol"),
            _ => Ok(format!("{name} {args:?}")),
        }
    }
}

fn run(data: &[u8], mock: &mut Mock) -> Vec<Value> {
    let mut output = vec![];
    serve(data, &mut output, mock).unwrap();
    String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"id":"abc","params":params})
}

fn send(req: Value) -> Value {
    let mut res = run(req.to_string().as_bytes(), &mut Mock::default());
    assert_eq!(res.len(), 1);
    res.pop().unwrap()
}

fn call(name: &str, args: Value) -> Value {
    request("tools/call", json!({"name":name,"arguments":args}))
}

#[test]
fn discovery() {
    for (v, want) in [
        ("2024-11-05", "2024-11-05"),
        ("2025-03-26", "2025-03-26"),
        ("2025-06-18", "2025-06-18"),
        ("2025-11-25", "2025-11-25"),
        ("future", "2025-11-25"),
    ] {
        let init = send(request("initialize", json!({"protocolVersion":v})));
        assert_eq!(init["result"]["protocolVersion"], want);
        assert!(init["result"]["capabilities"]["tools"].is_object());
        let list = send(request("tools/list", json!({})));
        let tools = &list["result"]["tools"];
        let size = tools.to_string().len()
            + init["result"]
                .get("instructions")
                .map_or(0, |i| i.to_string().len());
        assert!(size <= 1600, "{size} bytes");
        let hints = init["result"]["instructions"].as_str().unwrap();
        for hint in ["current files", "proven", "complete list"] {
            assert!(hints.contains(hint), "{hint}: {hints}");
        }
        assert_eq!(tools.as_array().unwrap().len(), 4);
        for (i, name) in ["map", "find", "impact", "surface"].iter().enumerate() {
            let t = &tools[i];
            assert_eq!(t["name"], *name);
            assert_eq!(t["annotations"]["readOnlyHint"], true);
            let is_eager = ["find", "impact"].contains(name);
            let eager = json!({"anthropic/alwaysLoad": true});
            assert_eq!(t.get("_meta"), is_eager.then_some(&eager));
            let s = &t["inputSchema"];
            assert_eq!(s["additionalProperties"], false);
            assert_eq!(
                s["properties"]["budget"],
                json!({"type":"integer","minimum":50,"maximum":20000})
            );
            if *name == "find" {
                assert_eq!(s["required"], json!(["name"]));
                let description = t["description"].as_str().unwrap();
                for hint in ["Class.method", "path:line", "spaces", "body", "guesses"] {
                    assert!(description.contains(hint), "{hint}: {description}");
                }
                assert!(!description.contains("every use"));
            }
        }
    }
}

#[test]
fn protocol() {
    let notification = json!({"jsonrpc":"2.0","method":"notifications/initialized"});
    assert!(run(notification.to_string().as_bytes(), &mut Mock::default()).is_empty());
    let ping = request("ping", json!({}));
    let result = send(json!([
        notification,
        ping,
        3,
        request("unknown", json!({}))
    ]));
    assert_eq!(result[0], json!({"jsonrpc":"2.0","id":"abc","result":{}}));
    assert_eq!(result[1]["error"]["code"], -32600);
    assert_eq!(result[2]["error"]["code"], -32601);
    for bad in [
        json!([]),
        json!({}),
        json!(null),
        json!({"method":"ping","id":1}),
        json!({"jsonrpc":"2.0","id":false,"method":"ping"}),
    ] {
        assert_eq!(send(bad)["error"]["code"], -32600);
    }
}

#[test]
fn validation_and_recovery() {
    let mut mock = Mock::default();
    for bad in [
        call("map", json!({"path":42})),
        call("find", json!({})),
        call("find", json!({"name":"x","body":1})),
        call("impact", json!({"base":false})),
        call("surface", json!({"extra":true})),
        call("unknown", json!({})),
        call("map", json!([])),
        call("map", json!({"budget":49})),
        call("map", json!({"budget":20001})),
        call("map", json!({"budget":50.5})),
        request("tools/call", json!({})),
    ] {
        let res = run(bad.to_string().as_bytes(), &mut mock);
        assert_eq!(res[0]["error"]["code"], -32602);
        assert!(res[0]["error"]["message"].as_str().unwrap().len() > 8);
    }
    assert_eq!(mock.0, 0);
    let results = send(json!([
        call("find", json!({"name":"fail"})),
        call("find", json!({"name":"panic"})),
        call(
            "find",
            json!({"name":"A.b","body":true,"guesses":false,"budget":50})
        ),
        call("map", json!({"path":"a","budget":20000})),
        call("impact", json!({"base":"main","name":"x"})),
        request("tools/call", json!({"name":"surface"}))
    ]));
    for i in 0..6 {
        assert_eq!(results[i]["result"]["isError"], i < 2);
        assert_eq!(results[i]["result"]["content"][0]["type"], "text");
    }
}

#[test]
fn hostile_stream() {
    let mut input = b"bad\n".to_vec();
    input.extend(std::iter::repeat_n(b' ', 2_000_000));
    input.extend_from_slice(b"{}\n");
    let mut seed = 19u32;
    for _ in 0..20000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        input.push((seed >> 24) as u8);
    }
    input.push(b'\n');
    let line = format!("{}\n", call("surface", json!({})));
    input.extend(line.repeat(10000).bytes());
    let mut mock = Mock::default();
    let res = run(&input, &mut mock);
    assert_eq!(res[0]["error"]["code"], -32700);
    assert!(res[1]["error"].is_object());
    assert_eq!(mock.0, 10000);
    assert!(res.last().unwrap()["result"].is_object());
}

#[test]
fn fragmented_lines_and_silent_batches() {
    use std::io::BufReader;
    let mut line = request("ping", json!({})).to_string().into_bytes();
    line.resize(1024 * 1024, b' ');
    let mut data = line.clone();
    data.extend_from_slice(b" \n");
    data.extend_from_slice(&line);
    data.extend_from_slice(b"\n");
    data.extend_from_slice(
        br#"[{"jsonrpc":"2.0","method":"ping"},{"jsonrpc":"2.0","method":"unknown"}]"#,
    );
    let mut out = vec![];
    serve(
        BufReader::with_capacity(23, data.as_slice()),
        &mut out,
        &mut Mock::default(),
    )
    .unwrap();
    let responses: String = String::from_utf8(out).unwrap();
    let replies: Vec<Value> = responses
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(replies.len(), 2);
    assert!(replies[0]["error"].is_object());
    assert_eq!(replies[1]["result"], json!({}));
}

#[test]
fn common_argument_shapes_are_read() {
    let mut mock = Mock::default();
    for args in [
        json!({"name":["a","b"],"budget":"800","body":"true","lines":null}),
        json!({"name":"a","budget":800}),
    ] {
        let answer = run(call("find", args).to_string().as_bytes(), &mut mock);
        assert_eq!(answer[0]["result"]["isError"], false, "{answer:?}");
    }
    let answer = run(
        call("surface", Value::Null).to_string().as_bytes(),
        &mut mock,
    );
    assert_eq!(answer[0]["result"]["isError"], false, "{answer:?}");
}

#[test]
fn forwarding_and_envelopes() {
    let mut mock = Mock::default();
    let mut silent = call("surface", json!({}));
    silent.as_object_mut().unwrap().remove("id");
    assert!(run(silent.to_string().as_bytes(), &mut mock).is_empty());
    assert_eq!(mock.0, 0);
    let mut req = call("find", json!({"name":"src/lib.rs:7","guesses":true}));
    req["id"] = json!(17);
    let answer = send(req);
    assert_eq!(answer["id"], 17);
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("find ") && text.contains("src/lib.rs:7") && text.contains("guesses"));
    for invalid in [
        request("ping", json!(true)),
        request("initialize", json!({"protocolVersion":1})),
        request("tools/call", json!({"name":"map","path":"x"})),
    ] {
        assert_eq!(send(invalid)["error"]["code"], -32602);
    }
    let nested = format!(
        "{}{}\n{}",
        "[".repeat(10000),
        "]".repeat(10000),
        request("ping", json!({}))
    );
    let res = run(nested.as_bytes(), &mut mock);
    assert_eq!(res[0]["error"]["code"], -32700);
    assert!(res[1]["result"].is_object());
}

#[test]
fn nav_then_graph_in_one_server() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("example.py");
    std::fs::write(
        &path,
        "def origin():\n    return 11\ndef next_one(): return origin()\n",
    )?;
    let mut server = mapout::Engine::for_command(tmp.path())?;
    let query = json!({"name":"origin", "lines":"return"});
    let text = server.call("find", query.as_object().unwrap())?;
    assert!(text.contains("2     return 11"));
    assert!(server.files().is_empty());
    assert!(!tmp.path().join(".mapout/index.bin").exists());
    let full = json!({"name":"origin"});
    let text = server.call("find", full.as_object().unwrap())?;
    assert!(text.contains("next_one"), "{text}");
    std::fs::write(&path, "def origin():\n    return 19\n")?;
    assert!(
        server
            .call("find", query.as_object().unwrap())?
            .contains("return 19")
    );
    assert!(
        !server
            .call("find", full.as_object().unwrap())?
            .contains("next_one")
    );
    for bad in [
        json!({"name":"origin","nav":true,"pack":true}),
        json!({"name":"origin","lines":"x","body":true}),
    ] {
        assert!(server.call("find", bad.as_object().unwrap()).is_err());
    }
    Ok(())
}
