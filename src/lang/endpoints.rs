//! Extract only identifiers, literal paths and socket coordinates. Never
//! serialize an argument expression (it may contain a credential or default).
use super::*;

/// A declaration's text for the index. When it reads the environment, any
/// string in it may be a secret fallback, so it stops at the first one. An
/// ellipsis would ask `find` to restore the original source.
pub(super) fn signature(cx: &Cx, raw: &str) -> String {
    // Some credentials are only recognised by their line, so before squashing.
    let text = squash(&redact(raw));
    match text.find(['"', '\'', '`']) {
        Some(i) if reads_env(cx, &text) => {
            let head = redact(text[..i].trim_end()).into_owned();
            format!("{} [redacted]", shorten(&head, MAX_SIGNATURE - 12))
        }
        _ => shorten(&redact(&text), MAX_SIGNATURE),
    }
}

/// Whether `text` uses something that looks like the environment: a name with
/// `env` in it, an import of one, or a helper called with a key and a fallback.
/// A mere parameter called `environment` is not such a use.
fn reads_env(cx: &Cx, text: &str) -> bool {
    // Spring placeholders: @Value("${KEY:fallback}").
    if text.contains("\"${") {
        return true;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut rest = text;
    let mut before = ' ';
    while let Some(start) = rest.find(word) {
        before = rest[..start].chars().next_back().unwrap_or(before);
        rest = &rest[start..];
        let (name, after) = rest.split_at(rest.find(|c| !word(c)).unwrap_or(rest.len()));
        rest = after;
        let called = after.starts_with('(');
        let used =
            after.starts_with(['(', '[', '.', '!', '<', '?', ';']) || after.starts_with("::");
        let is_env = |s: &str| s.to_ascii_lowercase().contains("env");
        if is_env(name) && (used || before == '.' || after.trim().is_empty())
            || called
                && cx.imports.iter().any(|i| {
                    matches!(i.what, What::Item(s) if is_env(cx.sym_text(s)))
                        && cx.sym_text(i.alias) == name
                })
            || called && key_and_fallback(&after[1..])
        {
            return true;
        }
    }
    false
}

/// `"SOME_KEY", ...`
fn key_and_fallback(args: &str) -> bool {
    let Some(quote) = args.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return false;
    };
    args[1..].split_once(quote).is_some_and(|(key, after)| {
        ident(key) && key == key.to_ascii_uppercase() && after.trim_start().starts_with(',')
    })
}

fn ident(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn clean(s: &str) -> String {
    redact(s).into_owned()
}
fn string<'a>(cx: &Cx<'a>, n: Node) -> Option<&'a str> {
    let s = cx.text(n);
    if !matches!(
        n.kind(),
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "interpreted_string_literal"
            | "template_string"
    ) {
        return None;
    }
    let q = s.chars().next()?;
    if !matches!(q, '\'' | '"' | '`') {
        return None;
    }
    s.strip_prefix(q)?
        .strip_suffix(q)
        .filter(|v| !v.contains(['\n', '\r', '\\']) && !v.contains("${"))
}
fn path(cx: &Cx, n: Node) -> Option<String> {
    let mut stack = vec![n];
    let mut value = String::new();
    for _ in 0..64 {
        let Some(v) = stack.pop() else {
            return (!value.contains(['?', '#', '=', '@']) && !value.contains("://"))
                .then(|| clean(&value));
        };
        if v.kind() == "concatenated_string" {
            stack.extend(children(v).into_iter().rev());
            continue;
        }
        if v.kind() == "binary_operator"
            && field(v, "operator").is_some_and(|op| cx.text(op) == "+")
        {
            stack.push(field(v, "right")?);
            stack.push(field(v, "left")?);
            continue;
        }
        value.push_str(string(cx, v)?);
        if value.len() > 512 {
            return None;
        }
    }
    None
}

fn verbs(cx: &Cx, n: Node) -> Vec<String> {
    let parse = |a: Node| {
        string(cx, a)
            .and_then(method)
            .or_else(|| cx.text(a).strip_prefix("RequestMethod.").and_then(method))
    };
    if let Some(v) = parse(n) {
        return vec![v];
    }
    if matches!(
        n.kind(),
        "array" | "list" | "tuple" | "set" | "element_value_array_initializer"
    ) {
        let values: Option<Vec<_>> = children(n).into_iter().map(parse).collect();
        if let Some(v) = values
            && !v.is_empty()
        {
            return v;
        }
    }
    vec!["ANY".into()]
}
fn env(cx: &mut Cx, node: Node, key: &str) {
    env_read(cx, node, key, false)
}
fn env_read(cx: &mut Cx, node: Node, key: &str, optional: bool) {
    if ident(key) {
        // '?' cannot occur in a key. Keep optionality in the existing fact.
        let mut name = clean(key);
        if optional || fallback(cx, node) {
            name.push('?')
        }
        cx.fact(node, Fact::Env(name));
    }
}
fn fallback(cx: &Cx, mut n: Node) -> bool {
    for _ in 0..10 {
        let Some(p) = n.parent() else { break };
        match p.kind() {
            "binary_expression"
            | "boolean_operator"
            | "conditional_expression"
            | "augmented_assignment_expression"
            | "ternary_expression" => {
                let tail = cx
                    .src
                    .get(n.end_byte()..p.end_byte())
                    .unwrap_or("")
                    .trim_start();
                if ["||", "??", "or ", "?", "else "]
                    .iter()
                    .any(|op| tail.starts_with(op))
                {
                    return true;
                }
            }
            "field_expression" | "member_expression" => {
                if field(p, "field")
                    .or_else(|| field(p, "property"))
                    .is_some_and(|v| {
                        cx.text(v).starts_with("unwrap_or") || cx.text(v).starts_with("orElse")
                    })
                {
                    return true;
                }
            }
            "parenthesized_expression"
            | "arguments"
            | "argument_list"
            | "call_expression"
            | "call"
            | "macro_invocation"
            | "token_tree" => {}
            _ => break,
        }
        n = p
    }
    false
}
fn env_arg(cx: &mut Cx, node: Node, args: &[Node]) {
    if let Some(key) = args.first().and_then(|a| string(cx, *a)) {
        env_read(cx, node, key, args.len() > 1);
    }
}
fn arguments(n: Node) -> Vec<Node> {
    field(n, "arguments").map(children).unwrap_or_default()
}
fn function<'a>(cx: &Cx<'a>, n: Node) -> &'a str {
    field(n, "function").map_or("", |f| cx.text(f))
}
fn option<'t>(cx: &Cx, args: &[Node<'t>], key: &str) -> Option<Node<'t>> {
    args.iter().find_map(|a| {
        if a.kind() == "shorthand_property_identifier" && cx.text(*a) == key {
            return Some(*a);
        }
        let name = field(*a, "name").or_else(|| field(*a, "key"))?;
        (cx.text(name).trim_matches(['\'', '"']) == key)
            .then(|| field(*a, "value"))
            .flatten()
    })
}
fn prefix(cx: &Cx, args: &[Node], key: &str) -> Option<String> {
    option(cx, args, key).map_or(Some(String::new()), |a| path(cx, a))
}
fn method(s: &str) -> Option<String> {
    let m = s.to_ascii_uppercase();
    match m.as_str() {
        "GET" | "PUT" | "POST" | "DELETE" | "HEAD" | "OPTIONS" | "PATCH" | "TRACE" | "CONNECT"
        | "ANY" => Some(m),
        "ALL" | "HANDLE" | "HANDLEFUNC" => Some("ANY".into()),
        _ => None,
    }
}
fn handler(cx: &Cx, n: Node) -> String {
    let s = if function(cx, n).ends_with(".as_view") {
        function(cx, n)
    } else {
        cx.text(n)
    };
    if s.len() < 160 && s.replace("::", ".").split('.').all(ident) {
        clean(s)
    } else if matches!(
        n.kind(),
        "arrow_function" | "function_expression" | "func_literal" | "lambda" | "closure_expression"
    ) {
        "inline".into()
    } else {
        "?".into()
    }
}
fn route(
    cx: &mut Cx,
    node: Node,
    router: TyId,
    method: String,
    path: Option<String>,
    handler: String,
) {
    cx.fact(
        node,
        Fact::Route {
            router,
            method,
            path,
            handler,
        },
    );
}
fn mount(cx: &mut Cx, n: Node, parent: TyId, prefix: Option<String>, child: TyId) {
    cx.fact(
        n,
        Fact::Mount {
            parent,
            prefix,
            child,
            module: None,
        },
    );
}
fn named(cx: &mut Cx, s: &str, scope: u32) -> TyId {
    let sym = cx.sym(s);
    cx.ty(Ty::Name(sym, scope))
}
fn binding<'a>(cx: &Cx<'a>, n: Node) -> Option<&'a str> {
    let mut p = n.parent()?;
    for _ in 0..64 {
        match p.kind() {
            "variable_declarator"
            | "let_declaration"
            | "assignment"
            | "assignment_expression"
            | "short_var_declaration"
            | "var_spec" => {
                let name = field(p, "name")
                    .or_else(|| field(p, "left"))
                    .or_else(|| field(p, "pattern"))?;
                return Some(cx.text(name)).filter(|s| ident(s));
            }
            "call_expression"
            | "field_expression"
            | "member_expression"
            | "expression_list"
            | "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "await_expression" => p = p.parent()?,
            _ => break,
        }
    }
    None
}
fn scope(cx: &Cx) -> u32 {
    cx.cur.map_or(0, |d| d + 1)
}
/// Transient constructor evidence. Two instances of the same constructor
/// often have the same inferred type but different mount points.
#[derive(Default)]
pub(super) struct Routers {
    instances: FxHashMap<(Sym, u32), TyId>,
    addresses: FxHashMap<(u32, String), Fact>,
    fastify: rustc_hash::FxHashSet<TyId>,
    sockets: rustc_hash::FxHashSet<(Sym, u32)>,
    indexed_imports: usize,
    aliases: rustc_hash::FxHashSet<(Sym, Sym)>,
}

fn register(cx: &mut Cx, n: Node, name: &str, prefix: Option<String>) -> TyId {
    register_in(cx, n, name, prefix, scope(cx))
}
fn register_in(cx: &mut Cx, n: Node, name: &str, prefix: Option<String>, owner: u32) -> TyId {
    let sym = cx.sym(name);
    let router = cx.ty(Ty::Name(sym, owner));
    cx.routers.instances.insert((sym, owner), router);
    cx.fact(n, Fact::Prefix { router, prefix });
    router
}
fn declare(cx: &mut Cx, n: Node, prefix: Option<String>) -> Option<TyId> {
    Some(register(cx, n, binding(cx, n)?, prefix))
}
fn router(cx: &Cx, name: &str) -> Option<TyId> {
    let sym = *cx.names.get(name)?;
    if let Some(id) = cx.routers.instances.get(&(sym, scope(cx))) {
        return Some(*id);
    }
    // A parameter or local binding can shadow a module-level router.
    if cx
        .frames
        .iter()
        .skip(1)
        .any(|frame| frame.env.contains_key(&sym))
    {
        return None;
    }
    cx.routers.instances.get(&(sym, 0)).copied()
}
fn child_router(cx: &mut Cx, name: &str) -> Option<TyId> {
    if !name.split('.').all(ident) {
        return None;
    }
    Some(router(cx, name).unwrap_or_else(|| named(cx, name, 0)))
}
fn remember_socket(cx: &mut Cx, n: Node) {
    if let Some(name) = binding(cx, n) {
        let key = (cx.sym(name), scope(cx));
        cx.routers.sockets.insert(key);
    }
}

fn socket_receiver(cx: &Cx, name: &str) -> bool {
    let Some(&sym) = cx.names.get(name) else {
        return false;
    };
    cx.routers.sockets.contains(&(sym, scope(cx)))
        || (cx.routers.sockets.contains(&(sym, 0))
            && !cx.frames.iter().skip(1).any(|f| f.env.contains_key(&sym)))
}

fn imported(cx: &mut Cx, name: &str, module: &str) -> bool {
    let Some(&source) = cx.names.get(module) else {
        return false;
    };
    for i in &cx.imports[cx.routers.indexed_imports..] {
        cx.routers.aliases.insert((i.module, i.alias));
    }
    cx.routers.indexed_imports = cx.imports.len();
    let alias = |key: &str| {
        cx.names
            .get(key)
            .is_some_and(|s| cx.routers.aliases.contains(&(source, *s)))
    };
    alias(name) || (cx.lang == Lang::Go && module.rsplit('/').next() == Some(name) && alias(""))
}
fn port(cx: &Cx, n: Node) -> Option<String> {
    port_expr(cx, n, 8)
}
fn port_expr(cx: &Cx, n: Node, depth: u8) -> Option<String> {
    if depth == 0 {
        return None;
    }
    let s = cx.text(n);
    if ident(s) || string(cx, n).unwrap_or(s).parse::<u16>().is_ok() {
        return Some(clean(string(cx, n).unwrap_or(s)));
    }
    if let Some(k) = s
        .strip_prefix("process.env.")
        .or_else(|| s.strip_prefix("import.meta.env."))
        .filter(|k| ident(k))
    {
        return Some(clean(k));
    }
    if s.len() < 128 && s.contains('.') && s.split('.').all(ident) {
        return Some(clean(s));
    }
    if s.starts_with("process.env[") || s.starts_with("os.environ[") {
        return field(n, "index")
            .or_else(|| field(n, "subscript"))
            .and_then(|v| string(cx, v))
            .filter(|v| ident(v))
            .map(clean);
    }
    if matches!(
        function(cx, n),
        "os.getenv" | "os.environ.get" | "os.Getenv" | "env::var" | "std::env::var"
    ) || s.starts_with("System.getenv(")
    {
        return arguments(n)
            .first()
            .and_then(|a| string(cx, *a))
            .filter(|v| ident(v))
            .map(clean);
    }
    if matches!(
        n.kind(),
        "binary_expression" | "boolean_operator" | "call_expression" | "call" | "unary_expression"
    ) {
        let a = field(n, "left")
            .or_else(|| arguments(n).first().copied())
            .or_else(|| field(n, "argument"))?;
        if cx.text(a).starts_with("process.env")
            || cx.text(a).starts_with("os.")
            || ident(cx.text(a))
        {
            return port_expr(cx, a, depth - 1);
        }
    }
    None
}
fn host(s: &str) -> Option<String> {
    let s = s.trim_matches(['[', ']']);
    (s.is_empty() || s == "localhost" || s.parse::<std::net::IpAddr>().is_ok())
        .then(|| s.to_string())
}
fn listen(cx: &mut Cx, n: Node, h: Option<Node>, p: Option<Node>, default: &str) {
    let host = h.map_or_else(
        || Some(default.into()),
        |a| {
            if a.kind() == "array_expression" {
                let bytes = children(a);
                if let [w, x, y, z] = bytes.as_slice() {
                    let ip = format!(
                        "{}.{}.{}.{}",
                        cx.text(*w),
                        cx.text(*x),
                        cx.text(*y),
                        cx.text(*z)
                    );
                    return host(&ip);
                }
            }
            string(cx, a).and_then(host)
        },
    );
    let port = p.and_then(|a| port(cx, a));
    cx.fact(n, Fact::Listen { host, port });
}
/// Fills in the port of the listener that was just added.
fn default_port(cx: &mut Cx, number: &str) {
    if let Some(SurfaceFact {
        fact: Fact::Listen { port, .. },
        ..
    }) = cx.surface.last_mut()
    {
        *port = Some(number.into());
    }
}
/// `port`, `PORT`, `webPort`, `process.env.WEB_PORT`, but not `report`.
fn names_port(s: &str) -> bool {
    let name = s.rsplit('.').next().unwrap_or(s);
    matches!(name, "port" | "PORT")
        || ["Port", "_port", "_PORT"]
            .iter()
            .any(|end| name.ends_with(end))
        || s.starts_with("process.env.") && name.contains("PORT")
}
fn socket_path(s: &str) -> bool {
    s.starts_with('/') || s.starts_with("./") || s.ends_with(".sock") || s.starts_with("unix:")
}
fn address(cx: &mut Cx, n: Node, mut a: Node) {
    for _ in 0..8 {
        if a.kind() == "reference_expression"
            && let Some(v) = field(a, "value")
        {
            a = v
        } else if function(cx, a).ends_with("SocketAddr::from")
            && let Some(v) = arguments(a).first()
        {
            a = *v
        } else {
            break;
        }
    }
    if let Some(fact) = cx.routers.addresses.get(&(scope(cx), cx.text(a).into())) {
        return cx.fact(n, fact.clone());
    }
    if function(cx, a).ends_with("SocketAddr::new")
        && let [h, p] = arguments(a).as_slice()
    {
        let h = match cx.text(*h) {
            "IpAddr::V4(Ipv4Addr::UNSPECIFIED)" | "Ipv4Addr::UNSPECIFIED.into()" => {
                Some("0.0.0.0".into())
            }
            "IpAddr::V4(Ipv4Addr::LOCALHOST)" | "Ipv4Addr::LOCALHOST.into()" => {
                Some("127.0.0.1".into())
            }
            _ => None,
        };
        return cx.fact(
            n,
            Fact::Listen {
                host: h,
                port: port(cx, *p),
            },
        );
    }
    if string(cx, a).is_some_and(socket_path) {
        return cx.fact(n, Fact::Port("local socket".into()));
    }
    let before = cx.surface.len();
    if let Some(s) = string(cx, a) {
        if let Some((h, p)) = s.rsplit_once(':')
            && p.parse::<u16>().is_ok()
        {
            cx.fact(
                n,
                Fact::Listen {
                    host: host(h),
                    port: Some(p.into()),
                },
            );
        }
    } else if matches!(a.kind(), "tuple" | "tuple_expression")
        || function(cx, a) == "net.JoinHostPort"
    {
        let parts = if function(cx, a) == "net.JoinHostPort" {
            arguments(a)
        } else {
            children(a)
        };
        if let [h, p] = parts.as_slice() {
            listen(cx, n, Some(*h), Some(*p), "");
        }
    } else if let (Some(left), Some(right)) = (field(a, "left"), field(a, "right"))
        && let Some(h) = string(cx, left).and_then(|s| s.strip_suffix(':'))
    {
        cx.fact(
            n,
            Fact::Listen {
                host: host(h),
                port: port(cx, right),
            },
        );
    } else if let Some(p) = port(cx, a) {
        cx.fact(
            n,
            Fact::Listen {
                host: None,
                port: Some(p),
            },
        );
    }
    if before == cx.surface.len() {
        cx.fact(
            n,
            Fact::Listen {
                host: None,
                port: None,
            },
        )
    }
}

/// Being assigned to is not a read.
fn written(n: Node) -> bool {
    n.parent().is_some_and(|p| {
        p.kind() == "assignment_expression" && field(p, "left").is_some_and(|l| l.id() == n.id())
    })
}
pub fn js_member(cx: &mut Cx, n: Node) {
    if let (Some(obj), Some(key)) = (field(n, "object"), field(n, "property"))
        && matches!(cx.text(obj), "process.env" | "import.meta.env" | "Bun.env")
        && !written(n)
    {
        env(cx, n, cx.text(key));
    }
}
pub fn js_subscript(cx: &mut Cx, n: Node) {
    if field(n, "object")
        .is_some_and(|o| matches!(cx.text(o), "process.env" | "import.meta.env" | "Bun.env"))
        && !written(n)
        && let Some(k) = field(n, "index").and_then(|a| string(cx, a))
    {
        env(cx, n, k);
    }
}
fn plugin_router(cx: &mut Cx, mut n: Node, obj: &str) -> Option<TyId> {
    for _ in 0..16 {
        n = n.parent()?;
        if matches!(
            n.kind(),
            "arrow_function" | "function_expression" | "function_declaration"
        ) {
            let param = field(n, "parameter").or_else(|| field(n, "parameters")?.named_child(0))?;
            let param = field(param, "pattern").unwrap_or(param);
            if cx.text(param) != obj {
                return None;
            }
            // A named plugin counts when this file registers it.
            if n.kind() == "function_declaration" {
                let name = cx.text(field(n, "name")?);
                let used = [",", ")"]
                    .iter()
                    .any(|end| cx.src.contains(&format!(".register({name}{end}")));
                return used.then(|| named(cx, name, 0));
            }
            if function(cx, n.parent()?.parent()?).ends_with(".register") {
                return Some(named(cx, &format!("@{}", n.start_byte()), 0));
            }
            return None;
        }
    }
    None
}
pub fn js_call(cx: &mut Cx, n: Node, _callee: TyId, args: &[Node]) {
    let f = function(cx, n);
    let (obj, m) = f.rsplit_once('.').unwrap_or(("", f));
    let factory = f.strip_suffix(".Router").unwrap_or(f);
    if matches!(f, "express" | "express.Router" | "fastify" | "Fastify")
        || imported(cx, factory, "express")
        || imported(cx, factory, "fastify")
        || matches!(
            factory,
            "require('express')"
                | "require(\"express\")"
                | "require('fastify')"
                | "require(\"fastify\")"
        )
    {
        if let Some(r) = declare(cx, n, Some(String::new()))
            && (factory.to_ascii_lowercase().contains("fastify")
                || imported(cx, factory, "fastify"))
        {
            cx.routers.fastify.insert(r);
        }
        return;
    }
    if m == "createServer"
        || (m == "Server" && matches!(obj, "http" | "https" | "net" | "tls" | "http2"))
    {
        remember_socket(cx, n);
    }
    if f == "Deno.env.get" {
        return env_arg(cx, n, args);
    }
    let serve = matches!(f, "Bun.serve" | "Deno.serve")
        || (f == "serve"
            && (imported(cx, f, "@hono/node-server")
                || imported(cx, f, "bun")
                || imported(cx, f, "deno")));
    if (m == "listen" || serve)
        && let Some(&first) = args.first()
    {
        let server = router(cx, obj);
        let is_server =
            server.is_some() || socket_receiver(cx, obj) || obj.contains("createServer(");
        let default = if server.is_some_and(|id| cx.routers.fastify.contains(&id)) {
            "localhost"
        } else {
            ""
        };
        if first.kind() == "object" {
            let opts = children(first);
            let p = option(cx, &opts, "port");
            let path = option(cx, &opts, "path").or_else(|| option(cx, &opts, "unix"));
            let uncertain = opts.iter().any(|a| {
                a.kind() == "spread_element"
                    || field(*a, "key").is_some_and(|k| k.kind() == "computed_property_name")
            });
            if !uncertain && path.and_then(|v| string(cx, v)).is_some_and(socket_path) {
                return cx.fact(n, Fact::Port("local socket".into()));
            }
            if p.is_none() && !serve && !is_server && path.is_none() {
                return;
            }
            // Fastify and Node disagree on the default, so the kind must be known.
            let h = option(cx, &opts, "host").or_else(|| option(cx, &opts, "hostname"));
            let known = serve || is_server;
            if uncertain || path.is_some() || (h.is_none() && !known) {
                return cx.fact(
                    n,
                    Fact::Listen {
                        host: None,
                        port: p.and_then(|v| port(cx, v)),
                    },
                );
            }
            listen(cx, n, h, p, default);
            if p.is_none() && serve {
                default_port(cx, if f == "Deno.serve" { "8000" } else { "3000" });
            }
        } else if string(cx, first).is_some_and(socket_path) {
            cx.fact(n, Fact::Port("local socket".into()))
        } else if serve {
            let handler = matches!(
                first.kind(),
                "arrow_function" | "function_expression" | "identifier" | "member_expression"
            );
            if f == "Deno.serve" && handler {
                listen(cx, n, None, None, "");
                default_port(cx, "8000");
            }
        } else if is_server
            || matches!(obj, "server" | "app")
            || cx.text(first).parse::<u16>().is_ok()
            || names_port(cx.text(first))
        {
            let h = args
                .get(1)
                .copied()
                .filter(|v| !matches!(v.kind(), "arrow_function" | "function_expression"));
            listen(cx, n, h, Some(first), default)
        }
        return;
    }
    if obj.ends_with(')')
        && let Some(verb) = method(m)
        && let Some(h) = args.last()
    {
        let mut call = n;
        for _ in 0..32 {
            let Some(base) = field(call, "function").and_then(|f| field(f, "object")) else {
                break;
            };
            if let Some(receiver) = function(cx, base).strip_suffix(".route") {
                if let Some(r) = router(cx, receiver)
                    && let Some(url) = arguments(base).first()
                {
                    route(cx, n, r, verb, path(cx, *url), handler(cx, *h));
                }
                break;
            }
            call = base;
        }
        return;
    }
    if method(m).is_none() && !matches!(m, "register" | "route" | "use") {
        return;
    }
    let Some(r) = router(cx, obj).or_else(|| plugin_router(cx, n, obj)) else {
        return;
    };
    if m == "register"
        && let Some(plugin) = args.first()
    {
        let child = if matches!(plugin.kind(), "arrow_function" | "function_expression") {
            Some(named(cx, &format!("@{}", plugin.start_byte()), 0))
        } else {
            child_router(cx, cx.text(*plugin))
        };
        if let Some(child) = child {
            let opts = args.get(1).copied().map(children).unwrap_or_default();
            mount(cx, n, r, prefix(cx, &opts, "prefix"), child)
        }
        return;
    }
    if m == "use" {
        if let Some(a) = args.last()
            && let Some(child) = child_router(cx, cx.text(*a)).or_else(|| {
                if function(cx, *a) != "require" {
                    return None;
                }
                let module = string(cx, *arguments(*a).first()?)?;
                let index = cx.imports.iter().position(|i| {
                    cx.sym_text(i.module) == module && cx.sym_text(i.alias).is_empty()
                })?;
                Some(cx.ty(Ty::Import(index as u32)))
            })
        {
            mount(
                cx,
                n,
                r,
                if args.len() == 1 {
                    Some(String::new())
                } else {
                    path(cx, args[0])
                },
                child,
            );
        }
    } else if m == "route"
        && let Some(a) = args.first()
    {
        let opts = children(*a);
        if let (Some(v), Some(url)) = (option(cx, &opts, "method"), option(cx, &opts, "url")) {
            let h = option(cx, &opts, "handler").map_or_else(|| "?".into(), |v| handler(cx, v));
            for verb in verbs(cx, v) {
                route(cx, n, r, verb, path(cx, url), h.clone())
            }
        }
    } else if args.len() >= 2
        && let Some(verb) = method(m)
    {
        route(
            cx,
            n,
            r,
            verb,
            path(cx, args[0]),
            handler(cx, args[args.len() - 1]),
        );
    }
}

pub fn python_subscript(cx: &mut Cx, n: Node) {
    if field(n, "value").is_some_and(|o| cx.text(o) == "os.environ")
        && let Some(k) = field(n, "subscript").and_then(|a| string(cx, a))
    {
        env(cx, n, k);
    }
}
pub fn python_decorators(cx: &mut Cx, def: u32, decorators: &[Node]) {
    for d in decorators {
        let Some(call) = d.named_child(0) else {
            continue;
        };
        let Some((obj, m)) = function(cx, call).rsplit_once('.') else {
            continue;
        };
        let Some(r) = router(cx, obj) else { continue };
        let args = arguments(call);
        let Some(a) = args.first() else { continue };
        let url = path(
            cx,
            option(cx, &args, "path")
                .or_else(|| option(cx, &args, "rule"))
                .unwrap_or(*a),
        );
        let name = cx.sym_text(cx.defs[def as usize].name).to_string();
        if matches!(m, "route" | "api_route") {
            if let Some(methods) = option(cx, &args, "methods") {
                for verb in verbs(cx, methods) {
                    route(cx, *d, r, verb, url.clone(), name.clone());
                }
            } else {
                route(cx, *d, r, "GET".into(), url, name)
            }
        } else if let Some(verb) = method(m) {
            route(cx, *d, r, verb, url, name)
        }
    }
}
pub fn python_call(cx: &mut Cx, n: Node, _callee: TyId, args: &[Node]) {
    let f = function(cx, n);
    let (obj, m) = f.rsplit_once('.').unwrap_or(("", f));
    match f {
        "getenv" | "os.getenv" | "os.environ.get" => return env_arg(cx, n, args),
        "FastAPI" | "fastapi.FastAPI" | "Flask" | "flask.Flask" | "Blueprint"
        | "flask.Blueprint" | "APIRouter" | "fastapi.APIRouter" => {
            declare(
                cx,
                n,
                prefix(
                    cx,
                    args,
                    if m == "Blueprint" {
                        "url_prefix"
                    } else {
                        "prefix"
                    },
                ),
            );
            return;
        }
        _ => {}
    }
    if f == "socket.socket"
        || (m == "socket" && (imported(cx, obj, "socket") || imported(cx, f, "socket")))
    {
        remember_socket(cx, n);
    }
    if m == "bind"
        && (socket_receiver(cx, obj) || obj.starts_with("socket.socket("))
        && let Some(a) = args.first()
    {
        address(cx, n, *a);
    }
    let uvicorn = obj == "uvicorn" || imported(cx, f, "uvicorn");
    if m == "run" && (uvicorn || router(cx, obj).is_some()) {
        let h = option(cx, args, "host").or_else(|| {
            args.first()
                .copied()
                .filter(|a| !uvicorn && a.kind() != "keyword_argument")
        });
        let p = option(cx, args, "port").or_else(|| {
            args.get(1)
                .copied()
                .filter(|a| !uvicorn && a.kind() != "keyword_argument")
        });
        if args
            .iter()
            .any(|v| matches!(v.kind(), "dictionary_splat" | "list_splat"))
        {
            return cx.fact(
                n,
                Fact::Listen {
                    host: None,
                    port: p.and_then(|v| port(cx, v)),
                },
            );
        }
        if uvicorn && option(cx, args, "uds").is_some() {
            return cx.fact(n, Fact::Port("local socket".into()));
        }
        listen(cx, n, h, p, "127.0.0.1");
        if p.is_none() {
            default_port(cx, if uvicorn { "8000" } else { "5000" });
        }
    }
    if matches!(m, "include_router" | "register_blueprint")
        && let Some(r) = router(cx, obj)
        && let Some(a) = args.first()
        && let Some(child) = child_router(cx, cx.text(*a))
    {
        let flask = m == "register_blueprint";
        let key = if flask { "url_prefix" } else { "prefix" };
        // Empty module denotes a Flask mount replacing the child's prefix.
        let module = (flask && option(cx, args, key).is_some()).then(String::new);
        cx.fact(
            n,
            Fact::Mount {
                parent: r,
                child,
                prefix: prefix(cx, args, key),
                module,
            },
        );
    }
    if m == "add_url_rule"
        && let Some(r) = router(cx, obj)
        && let Some(a) = option(cx, args, "rule").or_else(|| args.first().copied())
    {
        let h = option(cx, args, "view_func")
            .or_else(|| args.get(2).copied())
            .map_or_else(|| "?".into(), |h| handler(cx, h));
        let methods =
            option(cx, args, "methods").map_or_else(|| vec!["GET".to_owned()], |v| verbs(cx, v));
        for v in methods {
            route(cx, n, r, v, path(cx, a), h.clone())
        }
    }
    let is_include = |f: &str| matches!(f, "include" | "django.urls.include");
    if matches!(m, "path" | "re_path")
        && args.len() >= 2
        && ((obj.is_empty() && imported(cx, m, "django.urls"))
            || obj == "django.urls"
            || imported(cx, obj, "django.urls"))
    {
        let url = if m == "re_path" {
            let raw = cx.text(args[0]).trim_start_matches(['r', 'R']);
            raw.strip_prefix(['\'', '"'])
                .and_then(|s| s.strip_suffix(['\'', '"']))
                .filter(|s| s.len() < 512 && !s.contains(['@', '=', '#', '\n']))
                .map(|s| clean(s.trim_start_matches('^').trim_end_matches('$')))
        } else {
            path(cx, args[0])
        };
        let parent = django_list(cx, n);
        if !is_include(function(cx, args[1])) {
            return route(cx, n, parent, "ANY".into(), url, handler(cx, args[1]));
        }
        let Some(mut target) = arguments(args[1]).first().copied() else {
            return;
        };
        if target.kind() == "tuple"
            && let Some(first) = target.named_child(0)
        {
            target = first;
        }
        if let Some(module) = string(cx, target).filter(|s| s.split('.').all(ident)) {
            let module = Some(clean(module));
            cx.fact(
                n,
                Fact::Mount {
                    parent,
                    prefix: url,
                    child: UNKNOWN,
                    module,
                },
            );
        } else if target.kind() == "list" {
            let child = named(cx, &format!("@{}", target.start_byte()), 0);
            mount(cx, n, parent, url, child);
        } else if ident(cx.text(target)) {
            let child = named(cx, cx.text(target), 0);
            mount(cx, n, parent, url, child);
        }
    }
}
/// The list of patterns that holds `n`. `urlpatterns` belongs to the module.
fn django_list(cx: &mut Cx, n: Node) -> TyId {
    let Some(list) = n.parent().filter(|p| p.kind() == "list") else {
        return UNKNOWN;
    };
    if let Some(name) = binding(cx, list) {
        return match name {
            "urlpatterns" => UNKNOWN,
            _ => named(cx, name, 0),
        };
    }
    match list.parent().map(|p| p.kind()) {
        Some("argument_list" | "tuple") => named(cx, &format!("@{}", list.start_byte()), 0),
        _ => UNKNOWN,
    }
}

pub fn go_call(cx: &mut Cx, n: Node, _callee: TyId, args: &[Node]) {
    let f = function(cx, n);
    let Some((obj, m)) = f.rsplit_once('.') else {
        return;
    };
    let http = imported(cx, obj, "net/http");
    if (matches!(m, "Default" | "New")
        && (obj == "gin" || imported(cx, obj, "github.com/gin-gonic/gin")))
        || (http && m == "NewServeMux")
    {
        declare(cx, n, Some(String::new()));
        return;
    }
    if m == "Run" && args.is_empty() && router(cx, obj).is_some() {
        return cx.fact(
            n,
            Fact::Listen {
                host: Some(String::new()),
                port: Some("8080".into()),
            },
        );
    }
    let Some(&a) = args.first() else { return };
    match f {
        "os.Getenv" | "os.LookupEnv" => return env_arg(cx, n, args),
        "net.Listen" if args.len() > 1 => return address(cx, n, args[1]),
        _ => {}
    }
    if (http || obj == "http") && matches!(m, "ListenAndServe" | "ListenAndServeTLS") {
        return address(cx, n, a);
    }
    let r = if http && matches!(m, "Handle" | "HandleFunc") {
        UNKNOWN
    } else if let Some(r) = router(cx, obj) {
        r
    } else {
        return;
    };
    if m == "Group" {
        if let Some(child) = declare(cx, n, Some(String::new())) {
            mount(cx, n, r, path(cx, a), child);
        }
    } else if m == "Handle" && args.len() >= 3 {
        let verb = string(cx, a)
            .and_then(method)
            .unwrap_or_else(|| "ANY".into());
        route(
            cx,
            n,
            r,
            verb,
            path(cx, args[1]),
            handler(cx, args[args.len() - 1]),
        )
    } else if matches!(m, "Run" | "RunTLS") {
        address(cx, n, a)
    } else if args.len() >= 2
        && let Some(mut verb) = method(m)
    {
        let mut url = path(cx, a);
        if (http || m.starts_with("Handle"))
            && let Some((v, p)) = url.as_deref().and_then(|s| s.split_once(' '))
            && let Some(v) = method(v)
        {
            verb = v;
            url = Some(p.into());
        }
        route(cx, n, r, verb, url, handler(cx, args[args.len() - 1]));
    }
}

pub fn rust_macro(cx: &mut Cx, n: Node) {
    if field(n, "macro").is_some_and(|m| matches!(cx.text(m), "env" | "option_env"))
        && let Some(t) = child_of(n, "token_tree")
    {
        env_arg(cx, n, &children(t));
    }
}
fn rust_import(cx: &Cx, alias: &str, krate: &str) -> bool {
    cx.imports.iter().any(|i| {
        let What::Path(mut id) = i.what else {
            return false;
        };
        if cx.sym_text(i.alias) != alias {
            return false;
        }
        while let Ty::Attr(parent, _) = cx.ty_of(id) {
            id = *parent;
        }
        matches!(cx.ty_of(id),Ty::Name(sym,_) if cx.sym_text(*sym)==krate)
    })
}
pub fn rust_attribute(cx: &mut Cx, n: Node) {
    let Some(attr) = n.named_child(0) else { return };
    let Some(name) = attr.named_child(0) else {
        return;
    };
    let f = cx.text(name);
    let m = f.strip_prefix("actix_web::").unwrap_or(f);
    if m == f && !rust_import(cx, m, "actix_web") {
        return;
    }
    let Some(tokens) = child_of(attr, "token_tree") else {
        return;
    };
    let Some(a) = tokens.named_child(0) else {
        return;
    };
    let methods = if m == "route" {
        children(tokens)
            .windows(2)
            .filter(|pair| cx.text(pair[0]) == "method")
            .filter_map(|pair| string(cx, pair[1]).and_then(method))
            .collect::<Vec<_>>()
    } else {
        method(m).into_iter().collect()
    };
    let mut next = n.next_named_sibling();
    while let Some(s) = next {
        if s.kind() == "function_item"
            && let Some(h) = field(s, "name")
        {
            // Named after the handler, which is what `.service(handler)` mounts.
            let router = named(cx, cx.text(h), 0);
            cx.fact(
                n,
                Fact::Prefix {
                    router,
                    prefix: Some(String::new()),
                },
            );
            for verb in methods {
                route(cx, n, router, verb, path(cx, a), handler(cx, h));
            }
            break;
        }
        if s.kind() != "attribute_item" && !s.is_extra() {
            break;
        }
        next = s.next_named_sibling();
    }
}
fn rust_constructor(cx: &Cx, f: &str) -> bool {
    matches!(f, "axum::Router::new" | "actix_web::App::new")
        || (f == "Router::new" && rust_import(cx, "Router", "axum"))
        || (f == "App::new" && rust_import(cx, "App", "actix_web"))
}
fn rust_router(cx: &mut Cx, n: Node) -> Option<TyId> {
    let mut base = field(field(n, "function")?, "value")?;
    for _ in 0..64 {
        if base.kind() == "identifier" {
            return router(cx, cx.text(base)).or_else(|| service_config(cx, base));
        }
        let f = function(cx, base);
        if matches!(
            f.strip_prefix("actix_web::").unwrap_or(f),
            "web::scope" | "web::resource"
        ) && (f.starts_with("actix_web::") || rust_import(cx, "web", "actix_web"))
        {
            let name = format!("@{}", base.start_byte());
            return Some(router(cx, &name).unwrap_or_else(|| {
                register(
                    cx,
                    n,
                    &name,
                    arguments(base).first().and_then(|v| path(cx, *v)),
                )
            }));
        }
        if rust_constructor(cx, f) {
            let empty = Some(String::new());
            if let Some(name) = binding(cx, n) {
                return Some(router(cx, name).unwrap_or_else(|| register(cx, n, name, empty)));
            }
            let returned = n
                .parent()
                .is_some_and(|p| matches!(p.kind(), "block" | "return_expression"));
            // A returned router goes by the name of its function, for its callers.
            let name = match cx.cur.filter(|_| returned) {
                Some(d) => cx.sym_text(cx.defs[d as usize].name).to_owned(),
                None => format!("@{}", base.start_byte()),
            };
            return Some(router(cx, &name).unwrap_or_else(|| register_in(cx, n, &name, empty, 0)));
        }
        base = field(field(base, "function")?, "value")?;
    }
    None
}
/// The function that gets `cfg: &mut ServiceConfig` stands for what it adds.
fn service_config(cx: &mut Cx, param: Node) -> Option<TyId> {
    let mut function = param.parent()?;
    while function.kind() != "function_item" {
        function = function.parent()?;
    }
    let takes = children(field(function, "parameters")?)
        .into_iter()
        .any(|p| {
            field(p, "pattern").is_some_and(|v| cx.text(v) == cx.text(param))
                && field(p, "type").is_some_and(|t| cx.text(t).ends_with("ServiceConfig"))
        });
    let name = cx.text(field(function, "name")?);
    takes.then(|| {
        router(cx, name).unwrap_or_else(|| register_in(cx, function, name, Some(String::new()), 0))
    })
}
/// What a call argument adds: a router made on the spot, a variable, or the
/// function that returns one.
fn rust_child(cx: &mut Cx, arg: Node) -> Option<TyId> {
    let name = match function(cx, arg) {
        "" => cx.text(arg),
        f => f,
    };
    if name.split("::").all(ident) && !name.ends_with("::new") {
        let bare = router(cx, name).unwrap_or_else(|| named(cx, name, 0));
        return Some(bare);
    }
    rust_router(cx, arg)
}
pub fn rust_call(cx: &mut Cx, n: Node, _callee: TyId, args: &[Node]) {
    let f = function(cx, n);
    if matches!(
        f,
        "env::var" | "std::env::var" | "env::var_os" | "std::env::var_os"
    ) {
        return env_arg(cx, n, args);
    }
    if (f.ends_with("SocketAddr::from") || f.ends_with("SocketAddr::new"))
        && let Some(name) = binding(cx, n)
    {
        address(cx, n, n);
        if let Some(f) = cx.surface.pop() {
            cx.routers
                .addresses
                .insert((scope(cx), name.into()), f.fact);
        }
    }
    if (f.ends_with("TcpListener::bind")
        || (f.contains("HttpServer::new(")
            && f.rsplit('.').next().is_some_and(|m| {
                m == "bind" || m.starts_with("bind_rustls") || m.starts_with("bind_openssl")
            })))
        && let Some(a) = args.first()
    {
        return address(cx, n, *a);
    }
    if rust_constructor(cx, f) {
        declare(cx, n, Some(String::new()));
    }
    let Some(m) = field(n, "function")
        .and_then(|f| field(f, "field"))
        .map(|m| cx.text(m))
    else {
        return;
    };
    match (m, args) {
        // Actix: `.route(web::get().to(h))` and `.to(h)` on a resource.
        ("route", [call]) => {
            if let Some(r) = rust_router(cx, n) {
                rust_methods(cx, r, Some(String::new()), *call);
            }
        }
        ("to", [h]) => {
            let on = field(n, "function").and_then(|f| field(f, "value"));
            if on.is_some_and(|o| function(cx, o).ends_with("web::resource"))
                && let Some(r) = rust_router(cx, n)
            {
                route(cx, n, r, "ANY".into(), Some(String::new()), handler(cx, *h));
            }
        }
        ("route", [url, call]) => {
            if let Some(r) = rust_router(cx, n) {
                rust_methods(cx, r, path(cx, *url), *call);
            }
        }
        ("nest", [url, child]) => {
            if let Some(r) = rust_router(cx, n)
                && let Some(child) = rust_child(cx, *child)
            {
                mount(cx, n, r, path(cx, *url), child);
            }
        }
        ("merge" | "service" | "configure", [child]) => {
            if let Some(r) = rust_router(cx, n)
                && let Some(child) = rust_child(cx, *child)
            {
                mount(cx, n, r, Some(String::new()), child);
            }
        }
        _ => {}
    }
}
fn rust_methods(cx: &mut Cx, r: TyId, url: Option<String>, mut call: Node) {
    for _ in 0..32 {
        let Some(fun) = field(call, "function") else {
            break;
        };
        let prev = field(fun, "value");
        let name = field(fun, "field").map_or(cx.text(fun), |m| cx.text(m));
        let verb = if name == "to" {
            prev.and_then(|a| function(cx, a).rsplit("::").next())
                .and_then(method)
        } else {
            name.rsplit("::").next().and_then(method)
        };
        if let Some(verb) = verb
            && let Some(h) = arguments(call).first()
        {
            route(cx, fun, r, verb, url.clone(), handler(cx, *h));
        }
        let Some(p) = prev else { break };
        call = p;
    }
}

pub fn java_call(cx: &mut Cx, n: Node) {
    match n.kind() {
        "method_invocation"
            if field(n, "object").is_some_and(|o| cx.text(o) == "System.getenv()")
                && field(n, "name")
                    .is_some_and(|v| matches!(cx.text(v), "get" | "getOrDefault")) =>
        {
            env_arg(cx, n, &arguments(n))
        }
        "method_invocation"
            if field(n, "object").is_some_and(|o| cx.text(o) == "System")
                && field(n, "name").is_some_and(|a| cx.text(a) == "getenv") =>
        {
            env_arg(cx, n, &arguments(n))
        }
        "object_creation_expression"
            if field(n, "type").is_some_and(|a| {
                matches!(cx.text(a), "ServerSocket" | "java.net.ServerSocket")
            }) =>
        {
            let args = arguments(n);
            if !args.is_empty() {
                let h = args.get(2).copied().and_then(|a| {
                    if cx.text(a).starts_with("InetAddress.getByName(") {
                        arguments(a).first().copied()
                    } else {
                        Some(a)
                    }
                });
                listen(cx, n, h, args.first().copied(), "")
            }
        }
        _ => {}
    }
}
pub fn java_annotations(cx: &mut Cx, def: u32, node: Node) {
    for a in children(node) {
        let Some(name) = field(a, "name") else {
            continue;
        };
        let f = cx.text(name);
        let Some(m) = f.rsplit('.').next().and_then(|s| s.strip_suffix("Mapping")) else {
            continue;
        };
        if !f.starts_with("org.springframework.web.bind.annotation.")
            && !cx.imports.iter().any(|i| {
                cx.sym_text(i.module)
                    .starts_with("org.springframework.web.bind.annotation")
            })
        {
            continue;
        }
        let args = arguments(a);
        let url = option(cx, &args, "path")
            .or_else(|| option(cx, &args, "value"))
            .or_else(|| {
                args.first()
                    .copied()
                    .filter(|a| a.kind() == "string_literal")
            })
            .map_or(Some(String::new()), |u| path(cx, u));
        let d = &cx.defs[def as usize];
        if d.kind.is_type() {
            let router = cx.ty(Ty::Def(def));
            cx.fact(
                a,
                Fact::Prefix {
                    router,
                    prefix: url,
                },
            );
        } else if let Some(parent) = d.parent {
            let h = cx.sym_text(d.name).to_owned();
            let r = cx.ty(Ty::Def(parent));
            let methods = if m == "Request" {
                option(cx, &args, "method").map_or_else(|| vec!["ANY".into()], |v| verbs(cx, v))
            } else {
                method(m).into_iter().collect()
            };
            for v in methods {
                route(cx, a, r, v, url.clone(), h.clone())
            }
        }
    }
}

// These declarations need not pass through a language's call visitor.
pub(super) fn declarations(cx: &mut Cx, root: Node, path: &str) {
    let file = path.rsplit('/').next().unwrap_or(path);
    let vite = file.starts_with("vite.config.");
    let next = file.starts_with("next.config.");
    if !matches!(cx.lang.family(), Lang::Go | Lang::Java | Lang::JavaScript)
        && file != "gunicorn.conf.py"
    {
        return;
    }
    let mut stack = vec![(root, 0)];
    while let Some((n, depth)) = stack.pop() {
        if depth < MAX_DEPTH {
            stack.extend(children(n).into_iter().rev().map(|v| (v, depth + 1)))
        }
        match n.kind() {
            "object" if vite || next => {
                let key = n.parent().and_then(|p| field(p, "key")).map(|k| cx.text(k));
                if (next && key.is_none()) || matches!(key, Some("server" | "preview")) {
                    let opts = children(n);
                    if let Some(p) = option(cx, &opts, "port") {
                        let h = option(cx, &opts, "host").or_else(|| option(cx, &opts, "hostname"));
                        let host = if opts.iter().any(|o| o.kind() == "spread_element") {
                            None
                        } else if let Some(h) = h {
                            match cx.text(h) {
                                "true" => Some(String::new()),
                                "false" if vite => Some("localhost".into()),
                                _ => string(cx, h).and_then(host),
                            }
                        } else if vite {
                            Some("localhost".into())
                        } else {
                            None
                        };
                        cx.fact(
                            n,
                            Fact::Listen {
                                host,
                                port: port(cx, p),
                            },
                        );
                    }
                }
            }
            "variable_declarator" | "assignment_expression"
                if field(n, "value")
                    .or_else(|| field(n, "right"))
                    .is_some_and(|v| {
                        matches!(cx.text(v), "process.env" | "Bun.env" | "import.meta.env")
                    }) =>
            {
                if let Some(pattern) = field(n, "name")
                    .or_else(|| field(n, "left"))
                    .filter(|p| p.kind() == "object_pattern")
                {
                    for item in children(pattern) {
                        let k = field(item, "key")
                            .or_else(|| field(item, "left"))
                            .unwrap_or(item);
                        env_read(
                            cx,
                            item,
                            string(cx, k).unwrap_or(cx.text(k)),
                            item.kind() == "object_assignment_pattern"
                                || field(item, "value")
                                    .is_some_and(|v| v.kind() == "assignment_pattern"),
                        )
                    }
                }
            }
            "assignment"
                if file == "gunicorn.conf.py"
                    && field(n, "left").is_some_and(|v| cx.text(v) == "bind") =>
            {
                if let Some(v) = field(n, "right") {
                    if matches!(v.kind(), "list" | "tuple") {
                        for a in children(v) {
                            address(cx, a, a)
                        }
                    } else {
                        address(cx, n, v)
                    }
                }
            }
            "composite_literal"
                if field(n, "type").is_some_and(|v| cx.text(v) == "http.Server") =>
            {
                if let Some(body) = field(n, "body") {
                    for item in children(body) {
                        if field(item, "key").is_some_and(|v| cx.text(v) == "Addr")
                            && let Some(v) = field(item, "value").and_then(|v| v.named_child(0))
                        {
                            address(cx, item, v)
                        }
                    }
                }
            }
            "annotation"
                if field(n, "name")
                    .is_some_and(|v| cx.text(v).rsplit('.').next() == Some("Value")) =>
            {
                if let Some(value) = arguments(n)
                    .first()
                    .map(|v| cx.text(*v).trim_matches('"'))
                    .and_then(|s| s.strip_prefix("${"))
                    .and_then(|s| s.strip_suffix('}'))
                {
                    let (key, optional) = value
                        .split_once(':')
                        .map_or((value, false), |(k, _)| (k, true));
                    env_read(cx, n, key, optional);
                }
            }
            _ => {}
        }
    }
}
