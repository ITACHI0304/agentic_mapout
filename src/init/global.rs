//! Per-user registration. Never store a project path in a shared config.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Install,
    Remove,
    Doctor,
}

struct Client {
    label: &'static str,
    executable: &'static str,
    marker: &'static str,
    path: &'static str,
    kind: Kind,
}

const JSON: Kind = Kind::Json { typed: false };
const CLIENTS: &[Client] = &[
    Client {
        label: "Codex",
        executable: "codex",
        marker: ".codex",
        path: ".codex/config.toml",
        kind: Kind::Toml,
    },
    Client {
        label: "Claude Code",
        executable: "claude",
        marker: ".claude",
        path: ".claude.json",
        kind: JSON,
    },
    Client {
        label: "Cursor",
        executable: "cursor",
        marker: ".cursor",
        path: ".cursor/mcp.json",
        kind: Kind::Json { typed: true },
    },
    Client {
        label: "Antigravity",
        executable: "agy",
        marker: ".gemini/antigravity",
        path: ".gemini/config/mcp_config.json",
        kind: JSON,
    },
    Client {
        label: "Gemini CLI",
        executable: "gemini",
        marker: ".gemini/settings.json",
        path: GEMINI,
        kind: JSON,
    },
];

impl Client {
    fn config(&self, home: &Path) -> Result<PathBuf> {
        let custom = match self.executable {
            "codex" => Some(("CODEX_HOME", "config.toml")),
            "claude" => Some(("CLAUDE_CONFIG_DIR", ".claude.json")),
            _ => None,
        };
        if let Some((key, name)) = custom
            && let Some(dir) = std::env::var_os(key).filter(|v| !v.is_empty())
        {
            let dir = PathBuf::from(dir);
            if !dir.is_absolute() {
                bail!("{key} must be absolute")
            }
            return Ok(dir.join(name));
        }
        Ok(home.join(self.path))
    }

    fn detected(&self, home: &Path, path: &Path) -> bool {
        path.exists()
            // The command line, the app and the IDE read the same settings.
            || (self.executable == "agy"
                && (home.join(".gemini/antigravity-cli").exists()
                    || home.join(".gemini/antigravity-ide").exists()
                    || home.join("Applications/Antigravity.app").is_dir()
                    || Path::new("/Applications/Antigravity.app").is_dir()))
            || (self.executable == "cursor"
                && (home.join(".cursor-server").is_dir()
                    || home.join("Applications/Cursor.app").is_dir()
                    || Path::new("/Applications/Cursor.app").is_dir()))
            || home.join(self.marker).exists()
            || std::env::var_os("PATH").is_some_and(|paths| {
                std::env::split_paths(&paths)
                    .filter(|p| p.is_absolute())
                    .any(|dir| {
                        let suffixes: &[&str] = if cfg!(windows) {
                            &[".exe", ".cmd", ".bat"]
                        } else {
                            &[""]
                        };
                        suffixes.iter().any(|ext| {
                            is_executable(&dir.join(format!("{}{ext}", self.executable)))
                        })
                    })
            })
    }

    fn configure(&self, home: &Path, exe: &str, action: Action, dry: bool) -> Result<&'static str> {
        let path = self.config(home)?;
        if !self.detected(home, &path) {
            return Ok("not detected");
        }
        // A shared config may contain credentials. Avoid following links or
        // overwriting a user's custom server, even one called mapout.
        for component in path.ancestors() {
            if component == home || component.parent().is_none() {
                break;
            }
            match component.symlink_metadata() {
                Ok(m) if m.is_symlink() => bail!("linked configuration path"),
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let old = read(&path)?;
        let mut args = vec!["mcp".to_owned(), "--auto".to_owned()];
        match self.executable {
            "cursor" => args.extend(["--root".into(), "${workspaceFolder}".into()]),
            "claude" => args.push("--claude".into()),
            _ => {}
        }
        let server = Server {
            command: exe.to_owned(),
            args,
        };
        let body = old.as_deref().unwrap_or("").trim_start_matches(BOM);
        let parsed = parse(self.kind, body)?;
        let exists = entry(self.kind, &parsed);
        if let Some(value) = exists
            && (!is_same(value, &server.entry(self.kind))
                || entry(self.kind, &parse(self.kind, &cut(self.kind, body)?)?).is_some())
        {
            bail!("existing mapout entry differs, preserving it")
        }
        if action == Action::Doctor {
            return Ok(match exists {
                Some(value) if is_off(value) => TURNED_OFF,
                Some(_) => "registered",
                None => "missing",
            });
        }
        let (new, status) = if action == Action::Remove {
            if exists.is_none() {
                return Ok("absent");
            }
            let new = take_out(self.kind, old.as_deref().unwrap_or(""), None)?
                .context("cannot safely remove entry")?;
            (new, "removed")
        } else {
            let is_lazy = |value: &Value| self.executable == "agy" && value.get("tools").is_none();
            if let Some(value) = exists
                && (is_off(value) || !is_lazy(value))
            {
                return Ok(if is_off(value) {
                    TURNED_OFF
                } else {
                    "registered"
                });
            }
            let target = Target {
                path: self.path,
                kind: self.kind,
                root: Root::Session,
            };
            if exists.is_some() {
                (
                    Some(with_eager_tools(self.kind, old.as_deref().unwrap_or(""))?),
                    "updated",
                )
            } else {
                let added =
                    add(&target, old.as_deref(), None, &server)?.context("cannot insert entry")?;
                if added.replaced {
                    bail!("preserving existing server")
                }
                let text = match self.executable {
                    "agy" => with_eager_tools(self.kind, &added.text)?,
                    _ => added.text,
                };
                (Some(text), "added")
            }
        };
        apply(
            &Edit {
                path: self.path,
                real: path,
                old,
                new,
                replaced: false,
            },
            dry,
        )?;
        Ok(status)
    }
}

/// Adds the setting that shows the main tools of our entry without a search,
/// antigravity.google/docs/mcp. The entry has no `tools` yet.
fn with_eager_tools(kind: Kind, text: &str) -> Result<String> {
    let body = text.strip_prefix(BOM).unwrap_or(text);
    let bom = &text[..text.len() - body.len()];
    let before = parse(kind, body)?;
    let blanked = blank_comments(body);
    let span = entry_spans(kind, body)?.into_iter().next();
    let start = span.context("cannot find the entry")?.start;
    let open = start + blanked[start..].find('{').context("not an object")?;
    let (inside, _) = members(&blanked, open);
    let (first, last) = inside.first().zip(inside.last()).context("empty entry")?;
    let space = match own_line_indent(body, open, first.start) {
        Some(indent) => format!("{}{indent}", newline(body)),
        None => " ".into(),
    };
    let tools = crate::mcp::EAGER.map(|tool| format!("\"{tool}\": {{\"eager\": true}}"));
    let at = last.value.end;
    let text = format!(
        "{bom}{},{space}\"tools\": {{{}}}{}",
        &body[..at],
        tools.join(", "),
        &body[at..]
    );
    let mut after = parse(kind, text.trim_start_matches(BOM))?;
    let ours = after
        .get_mut(servers_key(kind))
        .and_then(|s| s.get_mut(NAME));
    let added = ours
        .and_then(Value::as_object_mut)
        .and_then(|entry| entry.remove("tools"));
    if added.is_none() || after != before {
        bail!("cannot edit this layout safely")
    }
    Ok(text)
}

const TURNED_OFF: &str = "turned off";

/// Whether the user switched the server off in the client.
fn is_off(entry: &Value) -> bool {
    entry.get("enabled") == Some(&Value::Bool(false))
        || entry.get("disabled") == Some(&Value::Bool(true))
}

/// Whether an entry is the one written here, perhaps with settings the client
/// added that change neither what runs nor what it sees.
fn is_same(found: &Value, ours: &Value) -> bool {
    let (Some(found), Some(ours)) = (found.as_object(), ours.as_object()) else {
        return false;
    };
    let harmless = |key: &str, v: &Value| match key {
        "type" => v == "stdio",
        "env" => v.as_object().is_some_and(|env| env.is_empty()),
        "tools"
        | "enabled"
        | "startup_timeout_sec"
        | "startup_timeout_ms"
        | "tool_timeout_sec"
        | "timeout"
        | "disabled"
        | "disabledTools" => true,
        _ => false,
    };
    ours.iter().all(|(key, v)| found.get(key) == Some(v))
        && found
            .iter()
            .all(|(key, v)| ours.contains_key(key) || harmless(key, v))
}

pub fn run(action: Action, dry: bool) -> Result<String> {
    let home = std::env::home_dir()
        .context("cannot locate user home")?
        .canonicalize()?;
    if home.parent().is_none() || !home.is_dir() {
        bail!("invalid user home")
    }
    let exe = plain_path(&std::env::current_exe()?.canonicalize()?)?;
    let mut report = Report::new(
        match action {
            Action::Install => "init --global",
            Action::Remove => "remove --global",
            Action::Doctor => "doctor",
        },
        dry,
    );
    report.note(&format!("{} at {exe}", env!("CARGO_PKG_VERSION")));
    let mut count = 0;
    let mut off = false;
    let mut issues = false;
    for client in CLIENTS {
        match client.configure(&home, &exe, action, dry) {
            Ok(status) => {
                if matches!(status, "registered" | "added" | "updated") {
                    count += 1
                }
                off |= status == TURNED_OFF;
                report.line(status, client.label)
            }
            Err(e) => {
                issues = true;
                report.problem(client.label, &e)
            }
        }
    }
    if off {
        report.note("Agents marked turned off have Mapout registered but disabled. Turn it on in that agent's MCP settings.")
    }
    if action != Action::Remove && count == 0 && !off {
        report.note("No registered agents. Run this executable with init --global after installing a supported client.")
    }
    if action == Action::Install && !dry && count > 0 {
        report.note("Restart open agents. Open a project and ask Mapout to find the entry points.")
    }
    if issues {
        bail!("{}", report.text.trim_end())
    }
    Ok(report.text)
}
