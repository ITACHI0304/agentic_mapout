//! A per-user MCP registration binds to the client workspace at runtime.
//! Never accept a filesystem root from tool arguments or fall back to another
//! project when the client explicitly reports ambiguous or invalid roots.
use super::*;
use crate::Engine;
use anyhow::{Context, bail};
use std::path::{Component, Path, PathBuf};

fn workspace(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() || !path.is_dir() {
        return None;
    }
    let path = path.canonicalize().ok()?;
    let home = std::env::home_dir()?.canonicalize().ok()?;
    if path.parent().is_none() || home.starts_with(&path) {
        return None;
    }
    if let Ok(rel) = path.strip_prefix(&home)
        && let Some(Component::Normal(first)) = rel.components().next()
        && matches!(
            first.to_str(),
            Some(
                ".codex"
                    | ".claude"
                    | ".cursor"
                    | ".gemini"
                    | ".ssh"
                    | ".local"
                    | ".config"
                    | ".aws"
                    | ".cargo"
            )
        )
    {
        return None;
    }
    Some(path)
}

fn from_uri(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    if !raw.starts_with('/') || raw.starts_with("//") || raw.contains(['?', '#', '\\']) {
        return None;
    }
    let decoded = percent_encoding::percent_decode_str(raw)
        .decode_utf8()
        .ok()?;
    if decoded.starts_with("//") || decoded.contains(['\0', '\\']) {
        return None;
    }
    let local: &str = &decoded;
    #[cfg(windows)]
    let local = local.strip_prefix('/')?;
    let path = Path::new(local);
    if path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    workspace(path)
}

#[derive(Default)]
struct Workspace {
    root: Option<PathBuf>,
    engine: Option<Engine>,
}
impl Tools for Workspace {
    fn call(&mut self, name: &str, args: &Object) -> Result<String> {
        let root = self
            .root
            .as_ref()
            .context("Open one project folder in your agent and reconnect Mapout.")?;
        if workspace(root).as_ref() != Some(root) {
            bail!("Workspace moved. Reconnect Mapout.")
        }
        if self.engine.is_none() {
            self.engine = Some(Engine::for_command(root)?)
        }
        self.engine
            .as_mut()
            .context("No workspace")?
            .call(name, args)
    }
}

/// The one workspace a client names, perhaps more than once. Never guess
/// between several.
fn chosen(list: &[Value]) -> Option<PathBuf> {
    let mut roots = list
        .iter()
        .map(|r| from_uri(r.get("uri")?.as_str()?))
        .collect::<Option<Vec<_>>>()?;
    roots.sort();
    roots.dedup();
    match roots.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// Ask clients with MCP roots support on the first tool call and after
/// workspace changes. Keep at most one request pending, queue the calls behind it, never a source cache
/// from the previous workspace.
pub fn serve_auto(
    input: impl BufRead,
    output: impl Write,
    fallback: Option<PathBuf>,
) -> Result<()> {
    let fallback = fallback.as_deref().and_then(workspace);
    let mut tools = Workspace {
        root: fallback.clone(),
        engine: None,
    };
    let mut roots = false;
    let mut dirty = false;
    let mut serial = 0u64;
    let mut pending: Option<String> = None;
    let mut queue: Vec<Value> = Vec::new();
    read_loop(input, output, |req, out| {
        let method = req.get("method").and_then(Value::as_str);
        if let Some(id) = pending.as_ref()
            && method.is_none()
            && req["jsonrpc"] == "2.0"
            && req["id"] == id.as_str()
        {
            pending = None;
            // A client that cannot list roots leaves the launch folder.
            tools.root = if req.get("error").is_some() {
                fallback.clone()
            } else {
                req.pointer("/result/roots")
                    .and_then(Value::as_array)
                    .and_then(|list| chosen(list))
            };
            dirty = false;
            for call in queue.drain(..) {
                respond(call, out, &mut tools)?;
            }
            return Ok(());
        }
        if method == Some("initialize") {
            roots = req
                .pointer("/params/capabilities/roots")
                .is_some_and(Value::is_object);
            dirty = roots;
            tools.engine = None;
            tools.root = if roots { None } else { fallback.clone() };
            pending = None;
            queue.clear();
        }
        let changed = roots && method == Some("notifications/roots/list_changed");
        if changed {
            tools = Workspace::default();
            dirty = true;
            pending = None;
            if queue.is_empty() {
                return Ok(());
            }
        }
        let is_call = method == Some("tools/call") && req.get("id").is_some();
        if dirty && (is_call || changed) {
            if is_call {
                // Far more than a client sends at once; a silent one must not grow this.
                if queue.len() >= 64 {
                    return respond(req, out, &mut tools);
                }
                queue.push(req);
            }
            if pending.is_none() {
                serial += 1;
                let id = format!("mapout-roots-{serial}");
                serde_json::to_writer(
                    &mut *out,
                    &json!({"jsonrpc":"2.0","method":"roots/list","id":id}),
                )?;
                out.write_all(b"\n")?;
                out.flush()?;
                pending = Some(id);
            }
            return Ok(());
        }
        respond(req, out, &mut tools)
    })
}
