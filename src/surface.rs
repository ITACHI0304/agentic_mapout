//! `surface`: how the outside gets in.
use crate::{
    Engine,
    facts::*,
    graph::{Graph, Place},
    lang::is_test_path,
    render::{cost, emit, shown},
    secrets::is_env_file,
    store::read_text,
};
use anyhow::Result;
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

#[derive(Default)]
struct Group<'a> {
    /// Rank (see `add`), line, text.
    files: BTreeMap<&'a str, Vec<(u8, u32, String)>>,
}

impl<'a> Group<'a> {
    /// What may be reachable comes first, so that it is cut last.
    fn add(&mut self, file: &'a str, line: u32, text: String) {
        let rank = match text.split(' ').next() {
            Some("public") => 0,
            Some("local") => 2,
            _ => 1,
        };
        self.files.entry(file).or_default().push((rank, line, text));
    }
    fn rows(self) -> Vec<(&'a str, String)> {
        let mut files: Vec<_> = self.files.into_iter().collect();
        for (_, entries) in &mut files {
            entries.sort();
            entries.dedup();
        }
        let mut rows = Vec::new();
        for (p, entries) in files {
            for (rank, line, text) in entries {
                rows.push((
                    rank,
                    is_test_path(p),
                    p,
                    if line == 0 {
                        format!(" {text}")
                    } else {
                        format!("{line} {text}")
                    },
                ));
            }
        }
        rows.sort_by_key(|r| (r.0, r.1));
        rows.into_iter().map(|(_, _, p, row)| (p, row)).collect()
    }
}

// Take the next row from the group which has spent the fewest bytes.
// A group with no more rows automatically returns its unused share.
fn render(
    ports: Group,
    routes: Group,
    env: Vec<String>,
    warnings: Vec<String>,
    limit: usize,
) -> String {
    let labels = ["ports", "routes", "env"];
    let mut rows = [
        ports.rows().into_iter(),
        routes.rows().into_iter(),
        env.into_iter()
            .map(|name| ("", name))
            .collect::<Vec<_>>()
            .into_iter(),
    ];
    let mut room = limit.saturating_mul(7) / 2;
    let mut left = rows.each_ref().map(|r| r.len());
    if left == [0; 3] && warnings.is_empty() {
        return emit("No ports, routes or env names found.\n")
            .chars()
            .take(room)
            .collect();
    }
    let note = |counts: [usize; 3]| -> String {
        counts
            .into_iter()
            .zip(labels)
            .filter(|(n, _)| *n > 0)
            .map(|(n, label)| format!("+{n} {label} omitted\n"))
            .collect()
    };
    let mut out = String::new();
    let reserve = note(left).len();
    for (i, file) in warnings.iter().enumerate() {
        let line = emit(&format!("{}: could not be fully read\n", shown(file)));
        let size = cost(&line);
        if size + reserve + if i + 1 < warnings.len() { 36 } else { 0 } > room {
            let summary = format!("{} files could not be fully read\n", warnings.len() - i);
            if summary.len() <= room {
                out.push_str(&summary);
                room -= summary.len()
            }
            break;
        }
        room -= size;
        out.push_str(&line);
    }
    let mut parts = [String::new(), String::new(), String::new()];
    let mut spent = [0; 3];
    let mut last = [""; 3];
    let mut width = 0;
    while let Some(i) = (0..3)
        .filter(|&i| rows[i].len() > 0)
        .min_by_key(|&i| spent[i])
    {
        let Some((file, row)) = rows[i].next() else {
            break;
        };
        let mut extra = String::new();
        if parts[i].is_empty() {
            extra.push_str(labels[i]);
            extra.push('\n')
        }
        if i == 2 {
            if width > 0 && width + row.len() + 1 > 80 {
                extra.push('\n');
                width = 0
            }
            if width > 0 {
                extra.push(' ');
                width += 1
            }
            width += row.len();
        } else if last[i] != file {
            extra.push_str(&shown(file));
            extra.push(':');
        } else {
            extra.push_str("  ")
        }
        extra.push_str(&row);
        if i != 2 {
            extra.push('\n')
        }
        let extra = emit(&extra);
        let mut after = left;
        after[i] -= 1;
        let size = cost(&extra) + usize::from(i == 2 && parts[i].is_empty());
        if size + note(after).len() <= room {
            parts[i].push_str(&extra);
            room -= size;
            spent[i] += size;
            left = after;
            last[i] = file;
        } else {
            // Do not let a smaller local listener displace a public one.
            rows[i] = Vec::new().into_iter();
        }
    }
    if !parts[2].is_empty() {
        parts[2].push('\n')
    }
    out.push_str(&parts.concat());
    let note = note(left);
    out.push_str(&note[..room.min(note.len())]);
    emit(&out)
}

type Key = (u32, TyId);
struct Mounted<'a> {
    parent: Key,
    prefix: Option<&'a str>,
    /// The prefix is given instead of the router's own.
    replaces: bool,
}
#[derive(Default)]
struct Routes<'a> {
    prefixes: BTreeMap<Key, Option<&'a str>>,
    mounts: BTreeMap<Key, Vec<Mounted<'a>>>,
}
fn target(g: &Graph, file: u32, id: TyId, module: Option<&str>) -> Option<Key> {
    let facts = g.file(file);
    if facts.lang == Lang::Rust {
        let name = facts.type_text(id);
        if name.contains("::") {
            let mut f = file;
            let mut parts = name.split("::").peekable();
            while let Some(part) = parts.next() {
                if parts.peek().is_none() {
                    let other = g.file(f);
                    return other.surface.iter().find_map(|s| match s.fact {
                        Fact::Prefix { router, .. } if other.type_text(router) == part => {
                            Some((f, router))
                        }
                        _ => None,
                    });
                }
                f = match part {
                    "self" | "crate" => f,
                    "super" => g.rust_parent(f)?,
                    _ => g.rust_submodule(f, &[], part)?,
                };
            }
        }
        return Some((file, id));
    }
    if let Some(module) = module.filter(|s| !s.is_empty()) {
        return match g.python_module(&facts.path, module, 0)? {
            Place::File(f) => Some((f, UNKNOWN)),
            _ => None,
        };
    }
    let name = facts.type_text(id);
    let (alias, member) = name.split_once('.').unwrap_or((&name, ""));
    for (i, import) in facts.imports.iter().enumerate() {
        if match facts.ty(id) {
            Ty::Import(index) => *index != i as u32,
            _ => facts.str(import.alias) != alias,
        } {
            continue;
        }
        if let [Place::File(f)] = g.places(file, i as u32) {
            let other = g.file(*f);
            let item = match import.what {
                What::Item(s) => facts.str(s),
                _ => member,
            };
            let mut candidates = other.surface.iter().filter_map(|s| match s.fact {
                Fact::Prefix { router, .. }
                    if item.is_empty() || item == "default" || other.type_text(router) == item =>
                {
                    Some(router)
                }
                _ => None,
            });
            let first = candidates.next()?;
            return candidates.next().is_none().then_some((*f, first));
        }
    }
    Some((file, id))
}

fn join(prefix: &str, path: &str) -> String {
    if path.is_empty() {
        return prefix.into();
    }
    format!(
        "{}/{}",
        prefix.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}
impl<'a> Routes<'a> {
    fn collect(g: &'a Graph) -> Self {
        let mut links = Self::default();
        for (i, f) in g.files.iter().enumerate() {
            for s in &f.surface {
                match &s.fact {
                    Fact::Prefix { router, prefix } => {
                        links
                            .prefixes
                            .insert((i as u32, *router), prefix.as_deref());
                    }
                    Fact::Mount {
                        parent,
                        prefix,
                        child,
                        module,
                    } => {
                        if let Some(key) = target(g, i as u32, *child, module.as_deref()) {
                            links.mounts.entry(key).or_default().push(Mounted {
                                parent: (i as u32, *parent),
                                prefix: prefix.as_deref(),
                                replaces: module.as_deref() == Some(""),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        links
    }
    fn paths(&self, key: Key, path: Option<&str>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut stack = vec![(key, path.unwrap_or_default().to_string(), path.is_none(), 0)];
        // Bound cycles and repeated mounts even on broken input.
        for _ in 0..128 {
            let Some((key, path, unknown, depth)) = stack.pop() else {
                return out;
            };
            let own = self.prefixes.get(&key).copied().unwrap_or(Some(""));
            let combined = join(own.unwrap_or_default(), &path);
            if let Some(parents) = self.mounts.get(&key)
                && depth < 16
            {
                for m in parents.iter().take(128 - stack.len()) {
                    let below = if m.replaces { &path } else { &combined };
                    stack.push((
                        m.parent,
                        join(m.prefix.unwrap_or_default(), below),
                        unknown || m.prefix.is_none() || (!m.replaces && own.is_none()),
                        depth + 1,
                    ));
                }
            } else {
                let mut full = join("", &combined);
                if full.is_empty() {
                    full = "/".into()
                }
                if unknown || own.is_none() || depth == 16 {
                    full.push('?')
                }
                out.insert(full);
            }
        }
        if !stack.is_empty() {
            out.insert("?".into());
        }
        out
    }
}

fn socket(host: Option<&str>, port: &str) -> String {
    let Some(h) = host else {
        return format!("?:{port}");
    };
    let mark = match h {
        "localhost" => "local ",
        "" => "public ",
        _ => match h.parse::<IpAddr>() {
            Ok(ip) if ip.is_loopback() => "local ",
            Ok(_) => "public ",
            Err(_) => return format!("?:{port}"),
        },
    };
    if h.contains(':') {
        format!("{mark}[{h}]:{port}")
    } else {
        format!("{mark}{h}:{port}")
    }
}

// .env is commonly ignored by git. Look for ignored names too, only
// in directories the walker visited. The same safe reader handles both.
fn env_files(engine: &Engine) -> BTreeSet<String> {
    let mut paths: BTreeSet<_> = engine.listing.env_files.iter().cloned().collect();
    for dir in &engine.listing.dirs {
        if !dir
            .canonicalize()
            .is_ok_and(|d| d == *dir && d.starts_with(engine.root()))
        {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_str().is_some_and(is_env_file)
                && entry.file_type().is_ok_and(|t| t.is_file())
                && let Ok(rel) = entry.path().strip_prefix(engine.root())
                && let Some(path) = rel.to_str()
            {
                paths.insert(path.replace(std::path::MAIN_SEPARATOR, "/"));
            }
        }
    }
    paths
}

pub fn surface(engine: &Engine, limit: usize) -> Result<String> {
    let g = engine.graph();
    let links = Routes::collect(g);
    let mut ports = Group::default();
    let mut routes = Group::default();
    let mut env = BTreeSet::new();
    let mut required = BTreeSet::new();
    let mut real = false;
    let mut warnings = Vec::new();
    let mut keys = BTreeSet::new();
    let mut complete = true;
    let env_files = env_files(engine);
    for file in &env_files {
        let example = file
            .rsplit('/')
            .next()
            .unwrap_or(file)
            .split('.')
            .any(|s| matches!(s, "example" | "sample" | "template" | "dist"));
        real |= !example;
        let ok = read(engine, file).is_some_and(|src| {
            let (names, ok) = env_keys(&src);
            for key in names {
                if !example {
                    keys.insert(key.to_owned());
                }
                env.insert(key.to_owned());
            }
            ok
        });
        if !ok {
            complete &= example;
            warnings.push(file.clone());
        }
    }
    for file in &engine.listing.containers {
        let name = file.rsplit('/').next().unwrap_or(file).to_ascii_lowercase();
        let yaml = name.ends_with(".yml") || name.ends_with(".yaml");
        let settings = name.starts_with("application");
        let ok = match read(engine, file) {
            Some(src) => {
                let mut add = |line: usize, text: String| ports.add(file, line as u32, text);
                let mut ok = !settings || spring(&src, &mut add);
                if yaml {
                    ok &= kubernetes(&src, &mut add) & compose(&src, &mut add);
                } else if !settings {
                    ok = docker(&src, &mut add);
                }
                ok
            }
            // Lock files and the like are no loss.
            None => yaml && !settings && !name.contains("compose"),
        };
        if !ok {
            warnings.push(file.clone());
        }
    }
    for (i, f) in g.files.iter().enumerate() {
        if f.path.rsplit('/').next() == Some("package.json")
            && let Some(text) = read(engine, &f.path)
            && let Ok(doc) = serde_json::from_str::<serde_json::Value>(&text)
            && let Some(scripts) = doc.get("scripts").and_then(|v| v.as_object())
        {
            for cmd in scripts.values().filter_map(|v| v.as_str()) {
                command(cmd, |text| ports.add(&f.path, 0, text));
            }
        }
        for s in &f.surface {
            match &s.fact {
                Fact::Listen { host, port } => ports.add(
                    &f.path,
                    s.line,
                    socket(host.as_deref(), port.as_deref().unwrap_or("?")),
                ),
                Fact::Port(p) => ports.add(&f.path, s.line, p.clone()),
                Fact::Env(name) => {
                    let key = name.trim_end_matches('?');
                    if key == name {
                        required.insert(key);
                    }
                    env.insert(key.to_owned());
                }
                Fact::Route {
                    router,
                    path,
                    handler,
                    method,
                } => {
                    for url in links.paths((i as u32, *router), path.as_deref()) {
                        routes.add(&f.path, s.line, format!("{method} {url} -> {handler}"));
                    }
                }
                _ => {}
            }
        }
    }
    let (mut unset, other): (Vec<_>, Vec<_>) = env.into_iter().partition(|name| {
        let key = name.as_str();
        complete && real && required.contains(key) && !keys.contains(key) && !runtime(key)
    });
    for key in &mut unset {
        key.push_str(" (not in .env)")
    }
    unset.extend(other);
    Ok(render(ports, routes, unset, warnings, limit))
}

fn runtime(key: &str) -> bool {
    matches!(
        key,
        "NODE_ENV"
            | "PATH"
            | "HOME"
            | "USER"
            | "LOGNAME"
            | "PWD"
            | "OLDPWD"
            | "SHELL"
            | "TERM"
            | "LANG"
            | "TMPDIR"
            | "TEMP"
            | "TMP"
            | "HOSTNAME"
            | "CI"
            | "MODE"
            | "BASE_URL"
            | "DEV"
            | "PROD"
            | "SSR"
            | "PYTHONPATH"
            | "VIRTUAL_ENV"
            | "JAVA_HOME"
            | "OUT_DIR"
            | "PROFILE"
            | "TARGET"
            | "RUST_LOG"
            | "RUST_BACKTRACE"
            | "GOPATH"
            | "GOROOT"
            | "USERPROFILE"
            | "APPDATA"
            | "SYSTEMROOT"
            | "TZ"
    ) || key.starts_with("CARGO_")
        || key.starts_with("npm_")
        || key.starts_with("LC_")
        || key.starts_with("GITHUB_")
}

fn read(engine: &Engine, file: &str) -> Option<String> {
    read_text(engine.root(), file).ok().filter(|s| {
        !s.contains('\0') && (s.len() <= 5000 || s.len() / (1 + s.matches('\n').count()) <= 400)
    })
}

fn identifier(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
/// The keys of an `.env` file, and whether all of it was understood. A line that
/// might be part of a value must never be taken for a key.
fn env_keys(src: &str) -> (Vec<&str>, bool) {
    let mut quote = None;
    let mut pem = None;
    let mut keys = Vec::new();
    let mut ok = true;
    // The line before was no assignment, or went on after a backslash.
    let mut loose = false;
    let mut continued = false;
    for line in src.lines() {
        let mut rest = line.trim_start();
        let inside = quote.is_some() || pem.is_some();
        if !inside {
            if rest.is_empty() || rest.starts_with('#') {
                continue;
            }
            rest = rest.strip_prefix("export ").unwrap_or(rest);
            let pair = rest.split_once('=');
            let pair = pair.map(|(key, value)| (key.trim(), value.trim()));
            let pair = pair.filter(|(k, v)| identifier(k) && !v.starts_with('='));
            // Padding makes the end of a base64 text look like an empty value.
            let base64 = |k: &str| {
                k.len() > 16
                    && k.contains(|c: char| c.is_ascii_lowercase())
                    && k.contains(|c: char| c.is_ascii_uppercase())
            };
            match pair {
                Some((key, value))
                    if !continued && (!value.is_empty() || !loose && !base64(key)) =>
                {
                    keys.push(key);
                    rest = value;
                    loose = false;
                }
                _ => {
                    ok = false;
                    loose = true;
                }
            }
            continued = rest.ends_with('\\');
        }
        // While in a PEM body ignore even quote characters. Resume after
        // the matching end marker so an enclosing quote can close.
        let mut escaped = false;
        while let Some(c) = rest.chars().next() {
            if let Some(label) = pem {
                if let Some((_, end)) = rest.split_once("-----END ")
                    && let Some(after) = end
                        .strip_prefix(label)
                        .and_then(|v| v.strip_prefix("-----"))
                {
                    pem = None;
                    rest = after;
                    continue;
                }
                break;
            }
            if let Some(begin) = rest.strip_prefix("-----BEGIN ") {
                let Some((label, after)) = begin.split_once("-----") else {
                    return (keys, false);
                };
                pem = Some(label);
                rest = after;
                continue;
            }
            rest = &rest[c.len_utf8()..];
            match quote {
                None if c == '#' => break,
                None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
                Some(q) if !escaped && c == q => {
                    quote = None;
                    let after = rest.trim_start();
                    // Then it was opened by mistake, and what was taken for
                    // outside is inside.
                    if inside && !after.is_empty() && !after.starts_with('#') {
                        return (keys, false);
                    }
                }
                _ => {}
            }
            escaped = quote.is_some() && quote != Some('\'') && !escaped && c == '\\';
        }
    }
    (keys, ok && quote.is_none() && pem.is_none())
}

fn range(s: &str) -> bool {
    let (lo, hi) = s.split_once('-').unwrap_or((s, s));
    matches!((lo.parse::<u16>(),hi.parse::<u16>()),(Ok(l),Ok(h)) if l<=h)
}
fn variable(s: &str) -> Option<&str> {
    let key = s.strip_prefix('$')?;
    let key = if let Some(k) = key.strip_prefix('{') {
        k.strip_suffix('}')?.split([':', '-']).next()?
    } else {
        key
    };
    identifier(key).then_some(key)
}
fn protocol(s: &str) -> Option<(&str, &str)> {
    match s.split_once('/') {
        None => Some((s, "")),
        Some((p, v)) if v.eq_ignore_ascii_case("udp") => Some((p, "/udp")),
        Some((p, v)) if v.eq_ignore_ascii_case("tcp") => Some((p, "/tcp")),
        _ => None,
    }
}
fn docker(src: &str, add: &mut impl FnMut(usize, String)) -> bool {
    let mut vars = BTreeMap::new();
    let mut ok = true;
    let mut pending = String::new();
    let mut instructions = Vec::new();
    for (i, line) in src.lines().enumerate() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(part) = line.strip_suffix('\\') {
            pending.push_str(part);
            pending.push(' ');
        } else {
            pending.push_str(line);
            instructions.push((i, std::mem::take(&mut pending)));
        }
    }
    for (i, line) in &instructions {
        let mut words = line.split_whitespace();
        let Some(op) = words.next() else { continue };
        match op.to_ascii_uppercase().as_str() {
            "CMD" | "ENTRYPOINT" => command(line, |text| add(i + 1, text)),
            "ARG" | "ENV" => {
                while let Some(item) = words.next() {
                    let (k, v) = item
                        .split_once('=')
                        .unwrap_or_else(|| (item, words.next().unwrap_or("")));
                    let v = v.trim_matches(['\'', '"']);
                    if !identifier(k) {
                        break;
                    }
                    let value = variable(v)
                        .and_then(|name| vars.get(name).copied())
                        .unwrap_or(v);
                    if range(value) {
                        vars.insert(k, value);
                    } else {
                        vars.remove(k);
                    }
                }
            }
            "EXPOSE" => {
                for word in words {
                    if word.starts_with('#') {
                        break;
                    }
                    if let Some((p, proto)) = protocol(word) {
                        if range(p) {
                            add(i + 1, format!("EXPOSE {p}{proto}"));
                            continue;
                        }
                        if let Some(key) = variable(p) {
                            let value = vars
                                .get(key)
                                .map_or(String::new(), |v| format!(" ({v}{proto})"));
                            add(i + 1, format!("EXPOSE {key}{proto}{value}"));
                            continue;
                        }
                    }
                    ok = false;
                }
            }
            _ => {}
        }
    }
    ok && pending.is_empty()
}

fn scalar(s: &str) -> Option<&str> {
    let s = s.trim();
    if let Some(q) = s.chars().next().filter(|c| matches!(c, '\'' | '"')) {
        s.strip_prefix(q)?
            .strip_suffix(q)
            .filter(|s| !s.contains(q))
    } else {
        Some(s)
    }
}
fn number(s: &str) -> Option<&str> {
    let s = scalar(s)?;
    if range(s) { Some(s) } else { variable(s) }
}
fn spring(src: &str, add: &mut impl FnMut(usize, String)) -> bool {
    let mut ok = true;
    let mut server = false;
    let mut depth = None;
    let mut bind = Some("");
    let mut ports: Vec<(usize, &str)> = Vec::new();
    for (i, line) in src.lines().chain(["---"]).enumerate() {
        let s = line.split('#').next().unwrap_or("").trim();
        if s.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            server = s == "server:";
            depth = None;
            if s == "---" {
                for (line, p) in ports.drain(..) {
                    add(line, socket(bind, p));
                }
                bind = Some("");
                continue;
            }
        }
        let Some((k, v)) = s.split_once(['=', ':']) else {
            continue;
        };
        let name = if indent == 0 {
            k.trim().strip_prefix("server.")
        } else if server && indent == *depth.get_or_insert(indent) {
            Some(k.trim())
        } else {
            None
        };
        match name {
            Some("address") => {
                bind = scalar(v).filter(|h| *h == "localhost" || h.parse::<IpAddr>().is_ok())
            }
            Some("port") => {
                if let Some(p) = number(v) {
                    ports.push((i + 1, p))
                } else {
                    ok = false
                }
            }
            _ => {}
        }
    }
    ok
}

fn mapping(ip: Option<&str>, external: Option<&str>, target: &str, proto: &str) -> Option<String> {
    let host = ip.unwrap_or("").trim_matches(['[', ']']);
    let dest = number(target)?;
    let published = match external {
        None | Some("") => "random",
        Some(p) => number(p)?,
    };
    let mut text = socket(Some(host), published);
    if host.is_empty() {
        text = format!("public {published}")
    }
    text.push(':');
    text.push_str(dest);
    text.push_str(proto);
    Some(text)
}
fn short(s: &str) -> Option<String> {
    if let Some(fields) = s.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        return long(fields.split(','));
    }
    let (s, proto) = protocol(scalar(s)?)?;
    // Split only at colons outside interpolation and IPv6 brackets.
    let mut fields = Vec::new();
    let mut start = 0;
    let mut end = None;
    for (i, c) in s.char_indices() {
        match (end, c) {
            (None, '[') => end = Some(']'),
            (None, '{') => end = Some('}'),
            (Some(close), c) if c == close => end = None,
            (None, ':') => {
                fields.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    fields.push(&s[start..]);
    match fields.as_slice() {
        [dest] => mapping(None, None, dest, proto),
        [p, dest] => mapping(None, Some(p), dest, proto),
        [ip, p, dest] => mapping(Some(ip), Some(p), dest, proto),
        _ => None,
    }
}
fn long<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut fields = BTreeMap::new();
    for s in lines {
        let (key, value) = s.split_once(':')?;
        let key = key.trim();
        if !matches!(
            key,
            "target" | "published" | "host_ip" | "protocol" | "mode" | "app_protocol" | "name"
        ) || fields.insert(key, scalar(value)?).is_some()
        {
            return None;
        }
    }
    let proto = match fields.get("protocol").copied() {
        Some(v) if v.eq_ignore_ascii_case("udp") => "/udp",
        Some(v) if v.eq_ignore_ascii_case("tcp") => "/tcp",
        None => "",
        _ => return None,
    };
    mapping(
        fields.get("host_ip").copied(),
        fields.get("published").copied(),
        fields.get("target")?,
        proto,
    )
}

fn compose(src: &str, add: &mut impl FnMut(usize, String)) -> bool {
    let mut lines = src
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let line = line.split('#').next()?.trim_end();
            let s = line.trim_start();
            (!s.is_empty()).then_some((i + 1, line.len() - s.len(), s))
        })
        .peekable();
    let mut ok = true;
    let mut services = false;
    let mut service_indent = None;
    let mut property_indent = None;
    while let Some((i, indent, s)) = lines.next() {
        if indent == 0 {
            services = s == "services:";
            service_indent = None;
            if s.starts_with("services:") && !services {
                ok = false;
            }
            continue;
        }
        if !services {
            continue;
        }
        if indent == *service_indent.get_or_insert(indent) {
            property_indent = None;
            if s.contains("ports:") {
                ok = false;
            }
            continue;
        }
        if indent != *property_indent.get_or_insert(indent) {
            continue;
        }
        let run = ["command:", "entrypoint:"];
        if let Some(cmd) = run.iter().find_map(|key| s.strip_prefix(key)) {
            let mut cmd = cmd.to_string();
            while let Some((_, _, part)) =
                lines.next_if(|(_, d, s)| *d > indent || (*d == indent && s.starts_with("- ")))
            {
                cmd.push(' ');
                cmd.push_str(part.trim_start_matches("- "));
            }
            command(&cmd, |text| add(i, text));
            continue;
        }
        let Some(rest) = s.strip_prefix("ports:") else {
            if s.starts_with("<<:") || s.starts_with("\"ports\"") || s.starts_with("'ports'") {
                ok = false;
            }
            continue;
        };
        if !rest.trim().is_empty() {
            if let Some(list) = rest
                .trim()
                .strip_prefix('[')
                .and_then(|l| l.strip_suffix(']'))
            {
                let mut depth = 0usize;
                for item in list
                    .split(|c| {
                        match c {
                            '{' => depth += 1,
                            '}' => depth = depth.saturating_sub(1),
                            _ => {}
                        }
                        c == ',' && depth == 0
                    })
                    .filter(|s| !s.trim().is_empty())
                {
                    if let Some(text) = short(item) {
                        add(i, text)
                    } else {
                        ok = false
                    }
                }
            } else {
                ok = false
            }
            continue;
        }
        while let Some((line, depth, s)) =
            lines.next_if(|(_, d, s)| *d > indent || (*d == indent && s.starts_with("- ")))
        {
            let Some(item) = s.strip_prefix("- ") else {
                ok = false;
                continue;
            };
            let mut entry = vec![item.trim()];
            while let Some((_, _, next)) = lines.next_if(|(_, d, _)| *d > depth) {
                entry.push(next);
            }
            let text = if entry.len() > 1 || (item.contains(": ") && !item.starts_with('{')) {
                long(entry.into_iter())
            } else {
                short(item)
            };
            if let Some(text) = text {
                add(line, text)
            } else {
                ok = false
            }
        }
    }
    ok
}

// Never copy command text. Only validated socket coordinates may escape.
fn command(cmd: &str, mut add: impl FnMut(String)) {
    for segment in cmd.split(['&', ';']) {
        let mut words = segment
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | '[' | ']'))
            .filter(|s| !s.is_empty());
        let Some(server) = words.find(|w| {
            matches!(
                w.rsplit('/').next(),
                Some(
                    "vite"
                        | "next"
                        | "uvicorn"
                        | "gunicorn"
                        | "hypercorn"
                        | "flask"
                        | "node"
                        | "bun"
                        | "deno"
                        | "serve"
                        | "http.server"
                        | "runserver"
                        | "fastapi"
                        | "nuxt"
                )
            )
        }) else {
            continue;
        };
        let server = server.rsplit('/').next().unwrap_or(server);
        let mut host = match server {
            "vite" => Some("localhost"),
            "uvicorn" | "gunicorn" | "hypercorn" | "flask" | "runserver" => Some("127.0.0.1"),
            "next" => Some(""),
            _ => None,
        };
        let mut port = None;
        let mut flag = false;
        let mut words = words.peekable();
        while let Some(word) = words.next() {
            let (key, value) = word
                .split_once('=')
                .map_or((word, None), |(k, v)| (k, Some(v)));
            match key {
                "-h" if server != "flask" => {}
                "--host" | "--hostname" | "-H" | "-h" => {
                    flag = true;
                    host = value
                        .or_else(|| words.next_if(|w| !w.starts_with('-')))
                        .or_else(|| (server == "vite").then_some(""));
                }
                // To these, `-p` means print.
                "-p" if matches!(server, "node" | "bun" | "deno") => {}
                "--port" | "-p" => {
                    flag = true;
                    port = Some(value.or_else(|| words.next()).unwrap_or("?"))
                }
                "-b" | "--bind" => {
                    flag = true;
                    let bind = value.or_else(|| words.next()).unwrap_or("");
                    if bind.starts_with("unix:") {
                        add("local socket".into());
                        flag = false;
                        continue;
                    }
                    if let Some((h, p)) = bind.rsplit_once(':') {
                        host = Some(h);
                        port = Some(p)
                    } else {
                        host = Some(bind)
                    }
                }
                // `runserver 0.0.0.0:8000`, `http.server 8000`
                _ if matches!(server, "runserver" | "http.server") && !word.starts_with('-') => {
                    flag = true;
                    let (h, p) = word.rsplit_once(':').unwrap_or(("", word));
                    port = Some(p);
                    if !h.is_empty() {
                        host = Some(h)
                    } else if server == "http.server" {
                        host = host.or(Some(""))
                    }
                }
                _ => {}
            }
        }
        if flag {
            let p = port.unwrap_or(match server {
                "next" => "3000",
                "vite" => "5173",
                "flask" => "5000",
                "uvicorn" | "gunicorn" | "hypercorn" | "runserver" | "http.server" => "8000",
                _ => "?",
            });
            add(socket(host, number(p).unwrap_or("?")))
        }
    }
}

fn kubernetes(src: &str, add: &mut impl FnMut(usize, String)) -> bool {
    let lines: Vec<_> = src
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let line = line.split('#').next()?.trim_end();
            let s = line.trim_start();
            (!s.is_empty()).then_some((i + 1, line.len() - s.len(), s))
        })
        .collect();
    let mut ok = true;
    for doc in lines.split(|(_, d, s)| *d == 0 && *s == "---") {
        let Some((line, kind)) = doc.iter().find_map(|(i, d, s)| {
            if *d == 0 {
                Some((*i, scalar(s.strip_prefix("kind:")?)?))
            } else {
                None
            }
        }) else {
            continue;
        };
        if !matches!(
            kind,
            "Service"
                | "Ingress"
                | "Pod"
                | "Deployment"
                | "DaemonSet"
                | "StatefulSet"
                | "ReplicaSet"
                | "Job"
                | "CronJob"
        ) {
            continue;
        }
        let mut spec = false;
        let mut ty = "";
        let mut external = false;
        let mut ports: Vec<(usize, Option<&str>, Option<&str>)> = Vec::new();
        let mut tls = false;
        let mut host = None;
        let mut host_port = None;
        let mut item_depth = None;
        for &(i, d, s) in doc {
            if d == 0 {
                spec = s == "spec:";
                continue;
            }
            if !spec {
                continue;
            }
            if s.starts_with("- ") && item_depth.is_none_or(|depth| d <= depth) {
                if let Some((at, p)) = host_port.take() {
                    add(
                        at,
                        socket(host.or(Some("")), p).replace("public :", "public "),
                    )
                }
                host = None;
                item_depth = None;
            }
            if kind == "Service" && s.starts_with("- ") {
                ports.push((i, None, None));
            }
            let Some((key, v)) = s.trim_start_matches("- ").split_once(':') else {
                continue;
            };
            let value = scalar(v).unwrap_or("?");
            match (kind, key) {
                ("Ingress", "tls") => tls = true,
                ("Service", "type") => ty = value,
                ("Service", "externalIPs") => external = value != "[]",
                ("Service", "port") => {
                    if let Some(last) = ports.last_mut() {
                        (last.0, last.1) = (i, Some(value))
                    }
                }
                ("Service", "nodePort") => {
                    if let Some(last) = ports.last_mut() {
                        last.2 = Some(value)
                    }
                }
                (_, "hostIP" | "hostPort") => {
                    item_depth = Some(if s.starts_with("- ") {
                        d
                    } else {
                        d.saturating_sub(2)
                    });
                    if key == "hostIP" {
                        host = Some(value)
                    } else {
                        host_port = Some((i, number(value).unwrap_or("?")))
                    }
                }
                _ => {}
            }
        }
        if let Some((at, p)) = host_port {
            add(
                at,
                socket(host.or(Some("")), p).replace("public :", "public "),
            )
        }
        if kind == "Ingress" {
            add(line, "public 80 Ingress".into());
            if tls {
                add(line, "public 443 Ingress".into())
            }
        }
        if kind == "Service" {
            // Other lists, such as addresses, have no port.
            ports.retain(|(_, p, node)| p.is_some() || node.is_some());
            let exposed = external || matches!(ty, "LoadBalancer" | "NodePort");
            ok &= !exposed || !ports.is_empty();
            for (at, p, node) in ports {
                if external || ty == "LoadBalancer" {
                    add(
                        at,
                        format!("public {} Service", p.and_then(number).unwrap_or("?")),
                    )
                }
                if ty == "NodePort" || node.is_some() {
                    add(
                        at,
                        format!(
                            "public {} NodePort",
                            node.and_then(number).unwrap_or("random")
                        ),
                    )
                }
            }
        }
    }
    ok
}
