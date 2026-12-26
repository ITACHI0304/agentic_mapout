use anyhow::Result;
use serde_json::{Map, Value, json};
use std::io::{BufRead, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

type Object = Map<String, Value>;
pub trait Tools {
    fn call(&mut self, name: &str, args: &Map<String, Value>) -> anyhow::Result<String>;
}

struct Spec {
    name: &'static str,
    description: &'static str,
    fields: &'static [(&'static str, &'static str)],
}
const SPECS: [Spec; 4] = [
    Spec {
        name: "map",
        description: "Start here for a ranked repo overview of important files and signatures. Narrow to a path.",
        fields: &[("path", "string")],
    },
    Spec {
        name: "find",
        description: "Definition, callees and every use with its code. name: NAME, Class.method or path:line (best when you know the place), or several separated by spaces. Set body for source or guesses for possible links.",
        fields: &[
            ("name", "string"),
            ("body", "boolean"),
            ("guesses", "boolean"),
        ],
    },
    Spec {
        name: "impact",
        description: "Before editing, trace callers and tests affected by a symbol or the current Git diff (optional base ref).",
        fields: &[("name", "string"), ("base", "string")],
    },
    Spec {
        name: "surface",
        description: "Locate ports, HTTP routes and environment variable names.",
        fields: &[],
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
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": schema,
            "annotations": {"readOnlyHint":true}
        })
    }

    fn validate(&self, args: &Object) -> Result<(), String> {
        if self.name == "find" && !args.contains_key("name") {
            return Err("Provide name as a string, e.g. Class.method".into());
        }
        for (key, v) in args {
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
    let empty = Object::new();
    let args = match params.get("arguments") {
        None => &empty,
        Some(Value::Object(o)) => o,
        _ => return Err("Supply arguments as an object".into()),
    };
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
                "instructions": "Use find before grep for symbols. Every call reads the current files. Uses without ? are proven; a grep adds nothing when find says `complete list`. Budget is in tokens."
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
    mut input: impl BufRead,
    mut output: impl Write,
    tools: &mut impl Tools,
) -> anyhow::Result<()> {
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
            respond(req, &mut output, tools)?;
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
