//! Credentials in a project reach neither the index nor any answer, and
//! ordinary code that looks a little like them stays readable.

mod common;

use common::{Project, project};
use mapout::secrets::redact;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_mapout");
/// Room for everything, so that nothing is hidden just by being cut off.
const ROOM: &str = "20000";

/// Fake keys of every kind, joined at runtime so that scanners stay quiet.
fn keys() -> Vec<(&'static str, String)> {
    let body = "Zx9Yw8Vu7Ts6Rq5Po4Nm3Lk2Ji1Hg0Fe";
    let hex = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
    let join = |parts: &[&str]| parts.concat();
    vec![
        ("aws", join(&["AK", "IA", "IOSFODNN7", "ABCDEFG"])),
        ("aws_session", join(&["AS", "IA", "IOSFODNN7", "ABCDEFG"])),
        ("github", join(&["gh", "p_", body])),
        ("github_app", join(&["gh", "s_", body])),
        ("github_pat", join(&["github", "_pat_", body])),
        ("gitlab", join(&["gl", "pat-", body])),
        ("openai", join(&["s", "k-", body])),
        ("openai_project", join(&["s", "k-proj-", body])),
        ("anthropic", join(&["s", "k-ant-api03-", body])),
        ("slack", join(&["xo", "xb-123456789012-", body])),
        ("google", join(&["AI", "za", body, "abc"])),
        ("google_oauth", join(&["GOC", "SPX-", body])),
        ("stripe", join(&["s", "k_live_", body])),
        ("stripe_test", join(&["s", "k_test_", body])),
        ("webhook", join(&["wh", "sec_", body])),
        (
            "jwt",
            join(&["ey", "JhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiIxMjM0In0.", body]),
        ),
        ("npm", join(&["np", "m_", body, "abcd"])),
        ("sendgrid", join(&["S", "G.", body, ".", body])),
        ("hugging", join(&["h", "f_", body])),
        ("ocean", join(&["do", "p_v1_", hex, hex])),
        ("shopify", join(&["shp", "at_", hex])),
        ("replicate", join(&["r", "8_", body, "abcde"])),
        ("twilio", join(&["S", "K", hex])),
        ("supabase", join(&["sb", "p_", hex, "0a1b2c3d"])),
        (
            "discord",
            join(&[
                "https://discord.com/api/web",
                "hooks/123456789012345678/",
                body,
            ]),
        ),
    ]
}

/// The password in every example below. Finding it anywhere is a leak.
const PASSWORD: &str = "hunter2";

/// Passwords as people write them, one per name, by language.
fn passwords() -> Vec<(&'static str, String)> {
    let python = r##"
def p_url(dsn="postgres://admin:hunter2@db/app"): return dsn
def p_assigned(password="hunter2"): return password
def p_typed(password: str = "hunter2"): return password
def p_dollar(password="$hunter2"): return password
def p_angle(password="<hunter2"): return password
def p_body():
    password = "hunter2"
    api_key = 'hunter2'
    DB_PASS = "hunter2"
    SECRET_KEY_BASE = "hunter2"
    API_KEY_PROD = "hunter2"
    passwords = ["one", "hunter2"]
    return {"pass": "hunter2", "password": "hunter2"}
def p_calls():
    password = os.getenv("PW", "hunter2")
    os.environ.setdefault("API_TOKEN", "hunter2")
    if password == "hunter2":
        return password
def p_field(password: str = Field(default="hunter2")): return password
def p_lines():
    password = (
        "hunter2"
    )
    password = """hunter2
    hunter2"""
def p_headers():
    return {"Authorization": "Bearer hunter2hunter2hunter2"}
def p_text():
    a = "Server=db;User=sa;Password=hunter2;"
    b = "DefaultEndpointsProtocol=https;AccountKey=hunter2abc==;"
    c = "https://x.test/?api_key=hunter2abc"
    # run with db_password=hunter2
PASSWORD = "hunter2"
class Settings:
    """Settings. Default password: "hunter2"."""
    password = "hunter2"
"##;
    let c = "#define DB_PASSWORD \"hunter2\"\nchar password[] = \"hunter2\";\n\
             int c_body(void) { char password[] = \"hunter2\"; return 0; }\n";
    let cpp = "std::string password{\"hunter2\"};\n\
               int cpp_body(std::string password = \"hunter2\") {\n  std::string token{\"hunter2\"};\n  return 0;\n}\n";
    let rust = "const PASSWORD: &str = \"hunter2\";\nfn rust_body() {\n    \
                let password = String::from(\"hunter2\");\n    let secret = r#\"hunter2\"#;\n    \
                let token: &str = \"hunter2\";\n}\n";
    let script = "export const apiKey: string = `hunter2`;\n\
                  export function ts_body(password = 'hunter2') {\n  \
                  const config = { password: 'hunter2', clientSecret: \"hunter2\" };\n  return config;\n}\n\
                  describe('with password=\"hunter2\"', () => { it('token: \"hunter2\"', () => ts_body()); });\n";
    let go = "package app\n\nconst Password = \"hunter2\"\n\n\
              func GoBody() string {\n\tpassword := \"hunter2\"\n\treturn password\n}\n";
    let java = "class Db {\n  static final String PASSWORD = \"hunter2\";\n  \
                String javaBody() { String password = \"hunter2\"; return password; }\n}\n";
    vec![
        ("py/settings.py", python.to_string()),
        ("c/db.c", c.to_string()),
        ("c/db.cpp", cpp.to_string()),
        ("rs/db.rs", rust.to_string()),
        ("ts/db.test.ts", script.to_string()),
        ("ts/db.ts", script.to_string()),
        ("go/db.go", go.to_string()),
        ("java/Db.java", java.to_string()),
    ]
}

fn pem() -> String {
    let marker = |word: &str| ["-----", word, " RSA PRI", "VATE KEY-----"].concat();
    let line = "MIIEpAIBAAKCAQEAfakefakefakefakefakefakefakefakefakefakefake";
    format!("{}\n{line}\n{line}\n{}", marker("BEGIN"), marker("END"))
}

/// Pieces of text that must not show up anywhere.
fn banned() -> Vec<String> {
    // The start of a key says its kind; the rest is what must stay unseen.
    let mut out: Vec<String> = keys()
        .iter()
        .map(|(_, k)| k[k.len() - 12..].into())
        .collect();
    out.push(PASSWORD.into());
    out.push("MIIEpAIBAAKC".into());
    out
}

#[track_caller]
fn check(what: &str, text: &str) {
    for secret in banned() {
        let line = text.lines().find(|l| l.contains(&secret));
        assert!(
            line.is_none(),
            "{what} shows {secret}: {}",
            line.unwrap_or("")
        );
    }
}

/// A project with a secret in every place a secret can be. Each key is a
/// default argument, a constant, in a body, and a test's title.
fn planted() -> Project {
    let p = project("=== .env\nDB_PASSWORD=hunter2\n=== prod.env\nAPI=hunter2\n");
    let mut python = String::new();
    let mut script = String::new();
    for (name, key) in keys() {
        python += &format!(
            "def k_{name}(value='{key}'):\n    # {key}\n    return call('{key}', value)\n\
             C_{name} = '{key}'\n"
        );
        script += &format!(
            "export function j_{name}(value = \"{key}\") {{ return go(`{key}`); }}\n\
             it('works with {key}', () => j_{name}());\n"
        );
    }
    python += &format!(
        "def k_pem(value='''{}'''):\n    return '''{}'''\n",
        pem(),
        pem()
    );
    p.write("py/keys.py", python);
    p.write("ts/keys.test.ts", script);
    for (path, text) in passwords() {
        p.write(path, text);
    }
    p.write("server.pem", pem());
    p.write("credentials.json", "{\"password\": \"hunter2\"}");
    p.write(
        "package.json",
        "{\"name\": \"app\", \"config\": {\"token\": \"hunter2\"}}",
    );
    p
}

/// Output and errors of the program, whether it succeeds or not.
fn run(p: &Project, args: &[&str]) -> String {
    let command = Command::new(BIN)
        .arg("--root")
        .arg(p.root())
        .args(args)
        .output();
    let out = command.expect("run");
    let text = [out.stdout, out.stderr].concat();
    let text = String::from_utf8(text).expect("UTF-8");
    assert!(!text.contains("panicked"), "{args:?}: {text}");
    text
}

/// Names of everything defined in the project, as `path:line`.
fn everything(p: &Project) -> Vec<String> {
    let mut engine = p.engine();
    engine.refresh().expect("refresh");
    let files = engine.files().iter();
    files
        .flat_map(|f| f.defs.iter().map(|d| format!("{}:{}", f.path, d.line)))
        .collect()
}

/// Answers of one server to many tool calls.
fn ask(p: &Project, calls: &[(&str, Value)]) -> Vec<String> {
    let mut server = Command::new(BIN)
        .arg("--root")
        .arg(p.root())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    let mut input = server.stdin.take().expect("stdin");
    let lines: String = calls
        .iter()
        .enumerate()
        .map(|(id, (name, arguments))| {
            let params = json!({"name": name, "arguments": arguments});
            let call =
                json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params});
            format!("{call}\n")
        })
        .collect();
    let writer = std::thread::spawn(move || input.write_all(lines.as_bytes()));
    let out = server.wait_with_output().expect("wait");
    writer.join().expect("writer").expect("write");
    check("MCP stderr", &String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).expect("UTF-8");
    let answers: Vec<String> = text.lines().map(str::to_string).collect();
    assert_eq!(answers.len(), calls.len());
    answers
}

/// The readable text of an answer, and whether it is an error.
fn content(answer: &str) -> (String, bool) {
    let answer: Value = serde_json::from_str(answer).expect("JSON");
    let result = &answer["result"];
    let text = result["content"][0]["text"].as_str().expect("text");
    (text.to_string(), result["isError"] == true)
}

fn git(p: &Project, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t.invalid"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(p.root())
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_index_holds_no_credentials() {
    let p = planted();
    let found = everything(&p);
    assert!(found.len() > 80, "only {} definitions", found.len());
    let mut seen = 0;
    for entry in std::fs::read_dir(p.root().join(".mapout")).expect("folder") {
        let path = entry.expect("entry").path();
        let bytes = std::fs::read(&path).expect("read");
        check(
            &path.display().to_string(),
            &String::from_utf8_lossy(&bytes),
        );
        seen += 1;
    }
    assert_eq!(seen, 2);
}

#[test]
fn no_command_prints_credentials() {
    let p = planted();
    let limit = ["--limit", ROOM];
    let map = run(&p, &["map", limit[0], limit[1]]);
    assert!(
        map.contains("k_openai") && map.contains("[redacted]"),
        "{map}"
    );
    check("map", &map);
    for path in ["py/keys.py", "ts/keys.test.ts", ".env"] {
        check(path, &run(&p, &["map", path, limit[0], limit[1]]));
    }
    for name in ["k_pem", "p_body", "ts_body"] {
        for args in [
            &["find", name][..],
            &["find", name, "--body", limit[0], limit[1]],
            &["find", name, "--json"],
            &["impact", name],
        ] {
            let text = run(&p, args);
            assert!(text.contains(name), "{args:?}: {text}");
            check(&format!("{args:?}"), &text);
        }
    }
}

#[test]
fn no_error_prints_credentials() {
    let p = planted();
    let mut queries: Vec<String> = keys().into_iter().map(|(_, key)| key).take(1).collect();
    queries.push("postgres://admin:hunter2@db/app".into());
    queries.push("password=\"hunter2\"".into());
    for query in &queries {
        for args in [&["find", query][..], &["map", query], &["impact", query]] {
            let text = run(&p, args);
            assert!(!text.is_empty(), "{args:?}");
            check(&format!("{args:?}"), &text);
        }
    }
    let command = Command::new(BIN)
        .args(["--root", &queries[0], "map"])
        .output();
    check(
        "--root",
        &String::from_utf8_lossy(&command.expect("run").stderr),
    );

    git(&p, &["init", "-q"]);
    git(&p, &["commit", "-q", "--allow-empty", "-m", "one"]);
    check("--base", &run(&p, &["impact", "--base", &queries[0]]));
}

#[test]
fn changes_are_reported_without_credentials() {
    let p = planted();
    git(&p, &["init", "-q"]);
    git(
        &p,
        &["add", "-A", "--", "py", "ts", "c", "rs", "go", "java"],
    );
    git(&p, &["commit", "-qm", "one"]);
    // Changes every signature, and removes some symbols.
    let text = p.read("py/keys.py").replace("(value=", "(extra, value=");
    p.write("py/keys.py", text);
    let text = p
        .read("py/settings.py")
        .replace("(password", "(extra, password");
    p.write("py/settings.py", text.replace("p_typed", "renamed"));
    let text = run(&p, &["impact", "--limit", ROOM]);
    assert!(
        text.contains("k_openai") && text.contains("p_typed"),
        "{text}"
    );
    check("impact", &text);
    check(
        "impact --base",
        &run(&p, &["impact", "--base", "HEAD", "--limit", ROOM]),
    );
}

#[test]
fn no_mcp_answer_holds_credentials() {
    let p = planted();
    let mut calls = vec![("map", json!({"budget": 20000}))];
    for place in everything(&p) {
        calls.push((
            "find",
            json!({"name": place, "body": true, "budget": 20000}),
        ));
        calls.push(("find", json!({"name": place, "guesses": true})));
        calls.push(("impact", json!({"name": place})));
    }
    let (good, first_bad) = (calls.len(), calls.len());
    for (_, key) in keys() {
        calls.push(("find", json!({"name": key})));
        calls.push(("impact", json!({"name": key})));
        calls.push(("map", json!({"path": key})));
        calls.push(("impact", json!({"base": key})));
        // Rejected before any tool runs.
        calls.push((Box::leak(key.clone().into_boxed_str()), json!({})));
        calls.push(("find", json!({"name": 1, key: 2})));
    }
    let answers = ask(&p, &calls);
    for (answer, call) in answers.iter().zip(&calls) {
        check(&format!("{call:?}"), answer);
    }
    let failed = answers[..good]
        .iter()
        .zip(&calls)
        .find(|(a, _)| content(a).1);
    assert!(failed.is_none(), "{failed:?}");
    assert!(answers[first_bad..].iter().all(|a| a.contains("rror")));
}

#[test]
fn every_way_to_write_a_password_is_removed() {
    for text in [
        r#"password[] = "hunter2""#,
        r#"password = @"hunter2""#,
        r#"password = b"hunter2""#,
        r#"password = f"hunter2""#,
        r#"config['api_key'] = 'hunter2'"#,
        r#"password = "one" "hunter2""#,
        "export API_TOKEN='hunter2'",
        "run DB_PASSWORD=hunter2 now",
        "db_password=hunter2",
        "postgres://admin:abc{hunter2@db/app",
        "redis://:hunter2@cache",
        "Password=hunter2;",
        r#"password = "${DB_PASSWORD:-hunter2}""#,
        r#"api_key = os.environ.get("K") or "hunter2""#,
        r#"api_token = load() or "hunter2""#,
        r#"api_token: str = load(a, b=1) or 'hunter2'"#,
        r#"secret = cfg.value if cfg else "hunter2""#,
        r#"secret = "hunter2" if debug else "hunter2""#,
        "api_key = (\n    os.environ.get(\"K\")\n    or \"hunter2\"\n)",
        r#"const apiKey = process.env.K || "hunter2";"#,
        r#"const apiKey = process.env.K || `hunter2`;"#,
        r#"const apiKey: string = cfg?.key ?? "hunter2";"#,
        r#"const o = { apiKey: process.env.K || "hunter2" };"#,
        r#"const secret = isProd ? load() : "hunter2";"#,
        r#"const secret = env === "prod" ? "hunter2" : 'hunter2';"#,
        r#"let token = load().unwrap_or("hunter2");"#,
        r#"AWS_SECRET_ACCESS_KEY_ID2 = "hunter2""#,
        r#"client_secret_value_prod = "hunter2""#,
        r#"DJANGO_SECRET_KEY_V2 = "hunter2""#,
        r#"DB_PASS_PROD_V2 = "hunter2""#,
        "API_TOKEN = \\\n    \"hunter2\"",
        "API_TOKEN = load() or \\\n    \"hunter2\"",
        r#"c = "Server=db;Uid=sa;Pwd = hunter2;""#,
        r#"c = "Pwd = hunter2; Server = db;""#,
        r#"q = 'password=' 'hunter2'"#,
        r#"q = "?user=x&password=" + "hunter2""#,
    ] {
        let out = redact(text);
        assert!(!out.contains(PASSWORD), "{text} -> {out}");
        assert_eq!(redact(&out), out, "changes again: {text}");
    }
    let letters = ["super", "secret", "pw"].concat();
    let url = format!("postgres://admin:{letters}@db/app");
    assert!(!redact(&url).contains(&letters), "{}", redact(&url));
}

#[test]
fn ordinary_code_stays_readable() {
    let marker = ["-----BEGIN PRI", "VATE KEY-----"].concat();
    let lines = [
        r#"    if token == "(": return 1"#,
        r#"    if token == "if" or token == "else": return 2"#,
        r#"    parse(token, "utf-8")"#,
        r#"    schema = {"token": "string"}"#,
        r#"    field = {"type": "password", "label": "Password"}"#,
        r#"    sk_test_connection_pool()"#,
        r#"    call(token=self.token, password=password)"#,
        r#"    token = get_token()"#,
        r#"    password: str"#,
        r#"    password = os.getenv("DB_PW")"#,
        r#"    url = "postgres://user:${DB_PASSWORD}@db/app""#,
        r#"    sha = "da39a3ee5e6b4b0d3255bfef95601890afd80709""#,
        r#"    md5 = "d41d8cd98f00b204e9800998ecf8427e""#,
        r#"    uuid = "123e4567-e89b-12d3-a456-426614174000""#,
        &format!(r#"    if text.startswith("{marker}"): return 3"#),
        r#"    token = self.next() or "none""#,
        r#"    token = first; pwd = other;"#,
        r#"    found = token or "x" in line"#,
        r#"    call(token=self.token, mode=mode or "fast")"#,
        r#"    token = parse(text); kind = "a" if token else "b""#,
        r#"    secret_id = "projects/one""#,
        r#"    log("no password given", "token=" + token)"#,
        r#"    return "the end""#,
    ];
    let p = project("");
    p.write(
        "a.py",
        format!(
            "def ordinary(self, token: str, password=None):\n{}\n",
            lines.join("\n")
        ),
    );
    p.write(
        "a.js",
        "export function names(t) {\n  const m = { Token: (x) => \"a\" };\n  TOKEN=self.tok\n}\n",
    );
    p.write("a.rs", "fn arms(t: Kind) -> &'static str {\n    match t {\n        Kind::Token => \"a\",\n    }\n}\n");
    p.write("b.py", "def sk_test_connection_pool(): pass\n");
    let mut hidden = Vec::new();
    let mut expect = |name: &str, wanted: &[&str]| {
        let text = run(&p, &["find", name, "--body", "--limit", ROOM]);
        for line in wanted {
            if !text.contains(line.trim()) {
                hidden.push(line.trim().to_string());
            }
        }
    };
    let signature = "def ordinary(self, token: str, password=None)";
    expect("ordinary", &[&[signature][..], &lines].concat());
    expect("names", &["TOKEN=self.tok"]);
    expect("arms", &[r#"Kind::Token => "a","#]);
    expect(
        "sk_test_connection_pool",
        &["def sk_test_connection_pool(): pass"],
    );
    let map = run(&p, &["map", "--limit", ROOM]);
    assert!(
        map.contains("sk_test_connection_pool") && map.contains(signature),
        "{map}"
    );
    assert!(hidden.is_empty(), "wrongly hidden: {hidden:#?}");
}
