use anyhow::Result;
mod workspace;
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
pub use workspace::serve_auto;

type Object = Map<String, Value>;
pub trait Tools {
    fn call(&mut self, name: &str, args: &Map<String, Value>) -> anyhow::Result<String>;
}

struct Spec {
    name: &'static str,
    description: &'static str,
    fields: &'static [(&'static str, &'static str)],
}
/// Tools that agents should see without searching for them first.
pub(crate) const EAGER: [&str; 2] = ["find", "impact"];

const SPECS: [Spec; 4] = [
    Spec {
        name: "map",
        description: "Key files.",
        fields: &[("path", "string"), ("session", "string")],
    },
    Spec {
        name: "find",
        description: "Class.method path:line (spaces) body guesses. mode local for edits, context for tasks, hybrid for links. pack + session + brake 3000. Grep docs.",
        fields: &[
            ("name", "string"),
            ("mode", "string"),
            ("body", "boolean"),
            ("pack", "boolean"),
            ("nav", "boolean"),
            ("lines", "string"),
            ("session", "string"),
            ("brake", "integer"),
            ("guesses", "boolean"),
        ],
    },
    Spec {
        name: "impact",
        description: "Callers and tests.",
        fields: &[
            ("name", "string"),
            ("base", "string"),
            ("session", "string"),
        ],
    },
    Spec {
        name: "surface",
        description: "Ports, routes, env.",
        fields: &[("session", "string")],
    },
];
impl Spec {
    fn definition(&self) -> Value {
        let mut props = Object::new();
        for &(key, kind) in self.fields {
            props.insert(key.into(), json!({"type":kind}));
        }
        props.insert(
            "budget".into(),
            json!({"type":"integer","minimum":50,"maximum":20000}),
        );
        let mut schema = json!({"type":"object","properties":props,"additionalProperties":false});
        if self.name == "find" {
            schema["required"] = json!(["name"]);
        }
        let mut tool = json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": schema,
            "annotations": {"readOnlyHint":true}
        });
        // code.claude.com/docs/en/mcp: keeps the tool out of tool search.
        if EAGER.contains(&self.name) {
            tool["_meta"] = json!({"anthropic/alwaysLoad": true});
        }
        tool
    }

    /// Reads what agents commonly send: nulls for options left out, numbers
    /// and booleans as text, and several names as a list.
    fn normalized(&self, args: &Object) -> Object {
        let kind = |key: &str| match key {
            "budget" => "integer",
            _ => self
                .fields
                .iter()
                .find(|(field, _)| *field == key)
                .map_or("", |f| f.1),
        };
        let mut out = Object::new();
        for (key, v) in args {
            let v = match (kind(key), v) {
                (kind, Value::Null) if !kind.is_empty() => continue,
                ("integer", Value::String(s)) => s.parse::<u64>().map_or(v.clone(), Value::from),
                ("boolean", Value::String(s)) => s.parse::<bool>().map_or(v.clone(), Value::from),
                ("string", Value::Array(list)) if key == "name" => list
                    .iter()
                    .map(Value::as_str)
                    .collect::<Option<Vec<_>>>()
                    .map_or(v.clone(), |names| names.join(" ").into()),
                _ => v.clone(),
            };
            out.insert(key.clone(), v);
        }
        out
    }

    fn validate(&self, args: &Object) -> Result<(), String> {
        if self.name == "find" && !args.contains_key("name") {
            return Err("Provide name as a string, e.g. Class.method".into());
        }
        for (key, v) in args {
            if key == "brake" && self.name == "find" {
                if !args.contains_key("session")
                    || !v
                        .as_u64()
                        .is_some_and(|n| (50..=u32::MAX as u64).contains(&n))
                {
                    return Err(
                        "brake requires session and an integer from 50 to 4294967295".into(),
                    );
                }
                continue;
            }
            if key == "budget" {
                if !v.as_u64().is_some_and(|n| (50..=20000).contains(&n)) {
                    return Err("Set budget to an integer from 50 to 20000".into());
                }
                continue;
            }
            let Some(&(_, kind)) = self.fields.iter().find(|(field, _)| *field == key) else {
                let keys = self
                    .fields
                    .iter()
                    .map(|(k, _)| *k)
                    .chain(["budget"])
                    .collect::<Vec<_>>();
                return Err(format!("{} accepts only {}", self.name, keys.join(", ")));
            };
            if !matches!(
                (kind, v),
                ("string", Value::String(_)) | ("boolean", Value::Bool(_))
            ) {
                return Err(format!("Set {key} to a {kind}"));
            }
        }
        Ok(())
    }
}

fn invoke(params: &Object, tools: &mut impl Tools) -> Result<Value, String> {
    if params
        .keys()
        .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
    {
        return Err("Put tool options inside arguments alongside the tool name in params".into());
    }
    let name = params.get("name").and_then(Value::as_str);
    let spec = SPECS
        .iter()
        .find(|s| Some(s.name) == name)
        .ok_or("Set name to map, find, impact or surface")?;
    let args = match params.get("arguments") {
        None | Some(Value::Null) => Object::new(),
        Some(Value::Object(o)) => spec.normalized(o),
        _ => return Err("Supply arguments as an object".into()),
    };
    let args = &args;
    spec.validate(args)?;
    let (failed, text) =
        match catch_unwind(AssertUnwindSafe(|| match tools.call(spec.name, args) {
            Ok(text) => (false, text),
            Err(e) => (true, e.to_string().chars().take(240).collect::<String>()),
        })) {
            Ok(result) => result,
            Err(_) => (true, "Tool panicked while processing this request".into()),
        };
    Ok(json!({"isError":failed,"content":[{"type":"text","text":text}]}))
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn dispatch(req: &Value, tools: &mut impl Tools) -> Option<Value> {
    let invalid = || Some(error(&Value::Null, -32600, "Invalid request"));
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return invalid();
    };
    if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || req.get("result").is_some()
        || req.get("error").is_some()
    {
        return invalid();
    }
    let id = req.get("id")?;
    if !matches!(id, Value::String(_) | Value::Number(_) | Value::Null) {
        return invalid();
    }
    let empty = Object::new();
    let params = match req.get("params") {
        None => &empty,
        Some(Value::Object(p)) => p,
        _ => return Some(error(id, -32602, "Supply params as an object")),
    };
    let result = match method {
        "initialize" => {
            let version = match params.get("protocolVersion") {
                Some(Value::String(v))
                    if matches!(v.as_str(), "2024-11-05" | "2025-03-26" | "2025-06-18") =>
                {
                    v.as_str()
                }
                Some(Value::String(_)) | None => "2025-11-25",
                _ => return Some(error(id, -32602, "Supply protocolVersion as a string")),
            };
            json!({
                "protocolVersion": version,
                "serverInfo": {"name":"mapout","version":env!("CARGO_PKG_VERSION")},
                "capabilities": {"tools":{}},
                "instructions": "Try find/impact before grep. Checks current files. Uses without ? proven. Stop at complete list."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools":SPECS.iter().map(Spec::definition).collect::<Vec<_>>()}),
        "tools/call" => match invoke(params, tools) {
            Ok(result) => result,
            Err(msg) => return Some(error(id, -32602, &msg)),
        },
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn respond(req: Value, out: &mut impl Write, tools: &mut impl Tools) -> Result<()> {
    // Stream batch replies so a line of calls cannot accumulate their results.
    if let Value::Array(batch) = &req
        && !batch.is_empty()
    {
        let mut started = false;
        for item in batch {
            if let Some(response) = dispatch(item, tools) {
                out.write_all(if started { b"," } else { b"[" })?;
                started = true;
                serde_json::to_writer(&mut *out, &response)?;
            }
        }
        if !started {
            return Ok(());
        }
        out.write_all(b"]")?;
    } else if let Some(response) = dispatch(&req, tools) {
        serde_json::to_writer(&mut *out, &response)?;
    } else {
        return Ok(());
    }
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

pub fn serve(
    input: impl BufRead,
    output: impl Write,
    tools: &mut impl Tools,
) -> anyhow::Result<()> {
    read_loop(input, output, |req, out| respond(req, out, tools))
}

fn read_loop<W: Write>(
    mut input: impl BufRead,
    mut output: W,
    mut process: impl FnMut(Value, &mut W) -> Result<()>,
) -> Result<()> {
    const LIMIT: usize = 1024 * 1024;
    let mut line = Vec::new();
    loop {
        let buf = input.fill_buf()?;
        if buf.is_empty() && line.is_empty() {
            return Ok(());
        }
        let end = buf.iter().position(|&b| b == b'\n');
        let n = end.unwrap_or(buf.len());
        let oversized = n > LIMIT - line.len();
        if !oversized {
            line.extend_from_slice(&buf[..n]);
        }
        input.consume(n + usize::from(end.is_some()));
        if oversized && end.is_none() {
            input.skip_until(b'\n')?;
        }
        if !oversized && end.is_none() && n != 0 {
            continue;
        }
        if !oversized && let Ok(req) = serde_json::from_slice(&line) {
            process(req, &mut output)?;
        } else {
            let msg = if oversized {
                "Line exceeds 1 MiB"
            } else {
                "Parse error"
            };
            serde_json::to_writer(&mut output, &error(&Value::Null, -32700, msg))?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
        line.clear();
    }
}
