//! Keeps credentials out of the index and out of every answer.

use regex::{Captures, Regex};
use std::borrow::Cow;
use std::path::Path;
use std::sync::LazyLock;

const MARK: &str = "[redacted]";

const BLOCKED_EXTENSIONS: &[&str] = &[
    "pem", "key", "p12", "pfx", "p8", "jks", "keystore", "kdbx", "ppk", "gpg", "tfvars", "tfstate",
];
const BLOCKED_NAMES: &[&str] = &[
    ".envrc",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".pypirc",
    ".pgpass",
    ".git-credentials",
    ".htpasswd",
    ".dockercfg",
    "credentials",
    "credentials.json",
    "credentials.toml",
    "secrets.json",
    "secrets.yml",
    "secrets.yaml",
    "secrets.toml",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
];
const BLOCKED_DIRS: &[&str] = &[".ssh", ".aws", ".gnupg"];

/// Files that exist to hold credentials. Their contents are never indexed.
pub fn is_blocked_path(path: &Path) -> bool {
    let in_blocked_dir = path.parent().is_some_and(|dir| {
        dir.components().any(|c| {
            BLOCKED_DIRS
                .iter()
                .any(|b| c.as_os_str().eq_ignore_ascii_case(b))
        })
    });
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let extension = name.rsplit_once('.').map_or("", |(_, ext)| ext);
    in_blocked_dir
        || is_env_file(&name)
        || BLOCKED_NAMES.contains(&name.as_str())
        || BLOCKED_EXTENSIONS.contains(&extension)
        || (name.starts_with("service-account") && extension == "json")
}

/// `.env`, `.env.local`, `.env.example`, `prod.env`.
pub fn is_env_file(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.") || (name.ends_with(".env") && name.len() > 4)
}

fn regex(pattern: &str) -> Regex {
    // Patterns are constants covered by tests, so this never fails at runtime.
    // The default lazy DFA cache cannot hold the start states for the
    // large bounded Unicode patterns and falls back to slower scans.
    // This is a ceiling. Small expressions only allocate what they use.
    regex::RegexBuilder::new(pattern)
        .dfa_size_limit(4 << 20)
        .build()
        .unwrap_or_else(|e| unreachable!("bad built-in pattern: {e}"))
}

/// Cheap test that lets most text skip the full patterns.
static HINT: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)passw|passphrase|pwd|(?:\b|_)pw\b|fromhex|unhexlify|a2b_hex|secret|token|(?:\b|_|[a-z])pass(?:_?[a-z]{2,11}|_?v?[0-9]{1,3}){0,3}["'`]?\s*[:=,)\]\[{]|_pass\b|\bbasic +|api_?-?key|access_?-?key|account_?-?key|private_?-?key|encryption_?-?key|signing_?-?key|credential|auth|bearer|://|-----BEGIN|AKIA|ASIA|ABIA|ACCA|gh[pousr]_|github_pat_|glpat-|sk-|xox|xapp-|AIza|ya29\.|GOCSPX|[rsp]k_(?:live|test)|whsec|eyJ|npm_|pypi-|SG\.|hf_|dop_v1|shp(?:at|ss|ca)_|r8_|sbp_|\bSK[0-9a-f]{32}|/webhooks/"#,
    )
});

/// A private key: the marker alone is only text about keys.
static PEM: LazyLock<Regex> = LazyLock::new(|| {
    let marker = |word: &str| format!("-----{word} [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----");
    let (begin, end) = (marker("BEGIN"), marker("END"));
    let gap = r#"(?:\s|\\[rnt]|["'`+,\\])*"#;
    let data = "[A-Za-z0-9+/=]";
    regex(&format!(
        r#"{begin}(?:(?:\s|\\[rn]){gap}(?:{data}{{6,}}(?:\s|\\|["'`]|\z)|[A-Za-z-]+:\s)|["'`]{gap}{data}{{40,}})[\s\S]*?(?:{end}|\z)"#
    ))
});

/// Credentials recognisable by their own shape.
static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"\b(?:AKIA|ASIA|ABIA|ACCA)[A-Z0-9]{12,}",
        r"|\bgh[pousr]_[A-Za-z0-9]{16,}|\bgithub_pat_[A-Za-z0-9_]{16,}|\bglpat-[A-Za-z0-9_-]{16,}",
        r"|\bsk-(?:ant|proj|svcacct|admin|or)-[A-Za-z0-9_-]{8,}|\bsk-[A-Za-z0-9]{20,}",
        r"|\bxox[a-z]-[A-Za-z0-9-]{8,}|\bxapp-[A-Za-z0-9-]{8,}",
        r"|hooks\.slack\.com/services/[A-Za-z0-9/_-]+",
        r"|\bAIza[0-9A-Za-z_-]{20,}|\bya29\.[0-9A-Za-z_-]{16,}|\bGOCSPX-[A-Za-z0-9_-]{16,}",
        r"|\b[rsp]k_(?:live|test)_[0-9A-Za-z]{8,}|\bwhsec_[0-9A-Za-z+/=]{16,}",
        r"|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?:\.[A-Za-z0-9_-]*)?",
        r"|\bnpm_[A-Za-z0-9]{30,}|\bpypi-[A-Za-z0-9_-]{30,}|\bSG\.[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}",
        r"|\bhf_[A-Za-z0-9]{24,}|\bdop_v1_[a-f0-9]{32,}|\bshp(?:at|ss|ca)_[a-fA-F0-9]{24,}",
        r"|\br8_[A-Za-z0-9]{30,}|\bSK[0-9a-f]{32}\b|\bsbp_[a-f0-9]{32,}",
        r"|\bdiscord(?:app)?\.com/api/(?:v[0-9]+/)?webhooks/[0-9]+/[A-Za-z0-9_-]+",
    ))
});

static AUTH_HEADER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\b(bearer|basic)( +)([A-Za-z0-9._~+/-]{8,}=*)"));

static URL_PASSWORD: LazyLock<Regex> =
    LazyLock::new(|| regex(r#"([A-Za-z][A-Za-z0-9+.-]*://[^\s/:@"'`<>]*:)([^\s/"'`]+)(@)"#));

/// `Authorization: Token x`, a scheme too common as a word to look for alone.
static AUTHORIZATION: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)(authorization["'`]?\s*[:=,]\s*["'`]?(?:token|apikey|api-key|key|digest)[ =]+)([A-Za-z0-9._~+/-]{8,}=*)"#,
    )
});

/// Key bytes written as hex, `key = bytes.fromhex("...")`.
static HEX_KEY: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"(?i)((?:key|secret|salt|token|password)\w*\s*[:=][^\n"']{0,60}(?:fromhex|unhexlify|a2b_hex)\(\s*b?["'])([0-9a-f\s]{16,})(["'])"#,
    )
});

/// Names that hold credentials, with the endings that keep that meaning.
const SECRET_NAME: &str = concat!(
    r"(?:password|passwd|passphrase|passwort|pwd|secret|token|credential",
    r"|(?:\b|_)pass|(?-i:[a-z]Pass)",
    r"|(?:api|access|secret|private|encryption|signing|auth|account|shared_?-?access)_?-?key)",
    r"(?:s|(?:[_-]?(?:base|prod|production|dev|development|staging|stage|live|old|new|default|fallback|value|id[0-9]{1,3}|v?[0-9]{1,3})){1,3})?",
);

const LITERAL: &str = r##"(?:[A-Za-z]{0,3}|\$?@|@\$)#{0,3}(?:"""[\s\S]*?"""|'''[\s\S]*?'''|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)#{0,3}"##;

/// Space between the parts of a statement, also over a continued line.
const GAP: &str = r"(?:\s|\\\r?\n)*";

/// A quoted literal given to something with a secret name, directly or through
/// one or two calls such as `String::from("...")` or `getenv("NAME", "...")`.
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(?P<name>{SECRET_NAME})(?P<head>(?P<quote>["'`])?\]?\)?(?:\s*\[\s*\w*\s*\])?(?:\s*\??:\s*[\w.:<>&\[\]|'* ]{{1,60}}?)?\s*(?P<link>[!=:?]?={{1,3}}|=>|:|,|\{{){GAP})(?:(?P<call>\(\s*|(?:[\w.:]+!?\(\s*){{1,2}})(?P<first>(?:{LITERAL}\s*,\s*)?(?:\w+\s*=\s*)?))?(?P<value>{LITERAL}(?:{GAP}\+?{GAP}{LITERAL})*)(?P<after>\s*:)?"#
    ))
});

static LISTED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)({SECRET_NAME}["'`]?(?:\s*\[\s*\w*\s*\])?(?:\s*:\s*[\w.:<>&\[\]|'* ]{{1,60}}?)?\s*[=:]\s*(?:vec!|&|new \w+\[\]\s*)?[\[({{]\s*){LITERAL}(?:\s*,\s*{LITERAL})+"#
    ))
});

static DEFINED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)(#\s*define\s+\w*{SECRET_NAME}\s+\(?)({LITERAL})"
    ))
});

/// The value used when a credential is not set: `getenv("PW") or "x"`,
/// `process.env.API_KEY ?? "x"`.
static FALLBACK: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)((?:{SECRET_NAME}|(?:\b|_)pw)["'`]?(?:\s*,\s*None)?\s*[\])]{{0,2}}\s*(?:\?\?|\|\||\bor\b)=?\s*|{SECRET_NAME}["'`]\s*\)[\w.()]{{0,20}}\.(?:unwrap_or|or_default|orElse)\(\s*|{SECRET_NAME}["'`][^\n"'`()]{{0,80}}\bdefault\s*=\s*)({LITERAL})(\s*(?:in|not in|==|!=)\b)?"#
    ))
});

/// Part of an expression on one line, without a comma or `=` outside brackets.
const OPERAND: &str = r#"(?:[^\s"'`,;=(){}\[\]?:]|[ \t]|\?\.|::|\((?:[^()\n]|\((?:[^()\n]|\([^()\n]*\))*\))*\)|\[[^\[\]\n]*\]|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')"#;

/// The other value of an expression given to a secret name:
/// `api_key = load() or "x"`, `secret = cfg.value if cfg else "x"`.
static OTHERWISE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)((?P<name>{SECRET_NAME})["'`]?\]?(?:\s*:\s*[\w.:<>&\[\]|'* ]{{1,60}}?)?(?:\s*:?=|\s*:){GAP}(?:\(\s*)?{OPERAND}+?(?:{GAP}(?:\?\?|\|\||\bor\b|\belse\b)|\.(?:unwrap_or|or_default|orElse|getOrElse)\(){GAP})({LITERAL})(\s*(?:in|not in|==|!=)\b)?"#
    ))
});

/// Both values of `secret = test ? "x" : "y"`.
static TERNARY: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)((?P<name>{SECRET_NAME})["'`]?\]?(?:\s*:\s*[\w.:<>&\[\]|'* ]{{1,60}}?)?\s*[:=]\s*(?:\(\s*)?(?:{OPERAND}|[!=]==?)+?\s*\?\s*)(?:(?P<then>{LITERAL})|(?P<kept>{OPERAND}+?))(?P<colon>\s*:\s*)(?P<other>{LITERAL})?"#
    ))
});

/// `"Uid=sa;Pwd = value;"`. Spaces around `=` need the rest of a connection
/// string as proof, since `token = next;` is also code.
static CONNECTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(["'](?:\w[\w .-]*=[^"'`;\n]*;[ \t]*)*\w*{SECRET_NAME}[ \t]*=[ \t]*)([^\s"'`;][^"'`;\n]*)(;)"#
    ))
});

/// A value joined to text that ends in its name, `"password=" + "x"`.
static JOINED: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(["'`][?&]?[\w./:&=?-]*{SECRET_NAME}=["'`]{GAP}\+?{GAP})({LITERAL})"#
    ))
});

/// `password: value` alone on a line, as in YAML and headers.
static YAML_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?im)^([\s#/*-]*[\w.-]*{SECRET_NAME}[ \t]*:[ \t]+)([^\s"'`,;{{}}()\[\]<>|&]{{6,}})[ \t]*$"#
    ))
});

/// `NAME_TOKEN=value` as written in shell text, env files, connection strings
/// and URLs.
static BARE: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r#"(?i)(?P<before>[?&;]?)(?P<name>\b\w*{SECRET_NAME}=)(?P<value>[^\s"'`;,&<{{}}()=]{{4,}}=*)(?P<after>;?)"#
    ))
});

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r#"^(?:\$\{[\w.]+\}|\$\([\w. -]+\)|\{\{[^}]*\}\}|\{[\w.!\[\]]*\}|<[^<>]*>|%\(\w+\)s|%s|\$[A-Za-z_]+|\$[A-Z_][A-Z0-9_]*|%[A-Z_]+%|\?|\*+|\.{3}|(?i:x{3,}))$"#,
    )
});

/// Words that describe a value in a schema or message.
const DESCRIPTIONS: &[&str] = &[
    "string",
    "str",
    "text",
    "number",
    "integer",
    "int",
    "boolean",
    "bool",
    "object",
    "array",
    "any",
    "null",
    "none",
    "undefined",
    "required",
    "optional",
    "hidden",
    "masked",
    "password",
    "token",
    "secret",
    "bearer",
    "basic",
];

/// The text inside a literal's prefix and quotes.
fn unquoted(literal: &str) -> &str {
    let quote = literal.find(['"', '\'', '`']).unwrap_or(0);
    literal[quote..]
        .trim_matches('#')
        .trim_matches(['"', '\'', '`'])
}

/// Text standing in for a value rather than being one.
fn is_placeholder(value: &str) -> bool {
    !value.chars().any(char::is_alphanumeric) || PLACEHOLDER.is_match(value) || value == MARK
}

fn is_mixed(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_digit()) && value.bytes().any(|b| b.is_ascii_alphabetic())
}

/// Whether the literal in an [`ASSIGNED`] match can stay readable. `before` is
/// the text in front of the match.
fn is_harmless(c: &Captures, before: &str) -> bool {
    let group = |name| c.name(name).map_or("", |m| m.as_str());
    let value = unquoted(group("value"));
    if is_placeholder(value) {
        return true;
    }
    let name = group("name").to_lowercase();
    let call = group("call")
        .trim_end()
        .trim_end_matches('(')
        .to_lowercase();
    let call = call.rsplit(['.', ':', '(']).next().unwrap_or("");
    if !call.is_empty() {
        let wraps = matches!(
            call,
            "from"
                | "field"
                | "secretstr"
                | "str"
                | "string"
                | "bytes"
                | "some"
                | "b64decode"
                | "secret"
                | "new"
                | "of"
                | "fromstring"
                | "buffer"
        );
        let has_default = matches!(
            call,
            "getenv" | "get" | "env" | "config" | "getproperty" | "getordefault" | "str_env"
        ) && group("first").contains(',');
        return !wraps && !has_default;
    }
    match group("link") {
        // The next key rather than a value: `{"type": "password", "label": 1}`.
        "," if !group("after").is_empty() => true,
        // A bare variable followed by a string, `f(token, "utf-8")`, or a
        // branch, `Kind::Token => "a"`. Ruby's `:password =>` is neither.
        "," | "=>" if group("quote").is_empty() => {
            let is_symbol = before.ends_with(':') && !before.ends_with("::");
            !(is_symbol || is_mixed(value) && value.len() >= 12)
        }
        ":" => DESCRIPTIONS.contains(&value.to_lowercase().as_str()),
        // Parsers compare tokens with words all the time.
        "==" | "===" | "!=" | "!==" if name.starts_with("token") => {
            !(is_mixed(value) && value.len() >= 8)
        }
        _ => false,
    }
}

/// Whether an unquoted value is more likely code, as in `f(token=self.token)`.
fn is_code(c: &Captures) -> bool {
    let group = |name| c.name(name).map_or("", |m| m.as_str());
    let (name, value) = (group("name"), group("value"));
    let in_text = !group("before").is_empty() || !group("after").is_empty();
    let is_path = value
        .split('.')
        .all(|part| part.starts_with(|c: char| c.is_alphabetic() || c == '_'))
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.".contains(&b));
    let is_shell = name.bytes().all(|b| !b.is_ascii_lowercase());
    let is_word = is_path && !value.bytes().any(|b| b.is_ascii_digit());
    match (is_path, value.contains('.')) {
        (true, true) => is_word,
        (true, false) => is_word && !in_text && !is_shell,
        _ => false,
    }
}

/// Replaces the matches for which `replace` gives a text. A match that is left
/// alone may hide the start of another one, so the search goes on right after
/// its name.
fn replace_with(
    re: &Regex,
    text: &str,
    replace: &dyn Fn(&Captures, &str) -> Option<String>,
) -> Option<String> {
    let mut out = String::new();
    let (mut copied, mut at) = (0, 0);
    while let Some(c) = re.captures_at(text, at) {
        let whole = c.get_match();
        match replace(&c, &text[..whole.start()]) {
            Some(new) => {
                out.push_str(&text[copied..whole.start()]);
                out.push_str(&new);
                // Keep line numbers right for what follows.
                let breaks = |text: &str| text.bytes().filter(|b| *b == b'\n').count();
                out.extend(std::iter::repeat_n(
                    '\n',
                    breaks(whole.as_str()).saturating_sub(breaks(&new)),
                ));
                copied = whole.end();
                at = copied;
            }
            None => at = c.name("name").map_or(whole.end(), |name| name.end()),
        }
    }
    (copied > 0).then(|| out + &text[copied..])
}

/// Replaces credentials with `[redacted]`. Safe to apply more than once.
pub fn redact(text: &str) -> Cow<'_, str> {
    if !HINT.is_match(text) {
        return Cow::Borrowed(text);
    }
    let mut out = Cow::Borrowed(text);
    let mut apply = |re: &Regex, replace: &dyn Fn(&Captures, &str) -> Option<String>| {
        if let Some(new) = replace_with(re, &out, replace) {
            out = Cow::Owned(new);
        }
    };
    apply(&PEM, &|_, _| Some(MARK.into()));
    apply(&TOKEN, &|c, _| {
        // `sk_test_connection_pool` is a name, not a key.
        let is_name = c[0].get(1..3) == Some("k_") && !c[0].bytes().any(|b| b.is_ascii_digit());
        (!is_name).then(|| MARK.into())
    });
    apply(&URL_PASSWORD, &|c, _| {
        (!is_placeholder(&c[2])).then(|| format!("{}{MARK}{}", &c[1], &c[3]))
    });
    apply(&AUTH_HEADER, &|c, _| {
        let is_secret = is_mixed(&c[3]) || c[3].len() >= 24;
        is_secret.then(|| format!("{}{}{MARK}", &c[1], &c[2]))
    });
    apply(&AUTHORIZATION, &|c, _| {
        is_mixed(&c[2]).then(|| format!("{}{MARK}", &c[1]))
    });
    apply(&HEX_KEY, &|c, _| Some(format!("{}{MARK}{}", &c[1], &c[3])));
    // Every remaining pattern requires SECRET_NAME, or pw in FALLBACK.
    // Match against the result of the preceding replacements. Ordinary URLs
    // should not force compilation of the large literal matchers.
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| regex(&format!(r"(?i)(?:{SECRET_NAME}|(?:\b|_)pw)")));
    if !NAMED.is_match(&out) {
        return out;
    }
    redact_named(out)
}

/// Whether the literal used when a credential is missing can stay readable.
fn is_plain_default(literal: &str) -> bool {
    let value = unquoted(literal);
    DESCRIPTIONS.contains(&value.to_lowercase().as_str()) || is_placeholder(value)
}

fn redact_named(mut out: Cow<'_, str>) -> Cow<'_, str> {
    let may_choose = out.contains('?');
    let mut apply = |re: &Regex, replace: &dyn Fn(&Captures, &str) -> Option<String>| {
        if let Some(new) = replace_with(re, &out, replace) {
            out = Cow::Owned(new);
        }
    };
    apply(&FALLBACK, &|c, _| {
        // `token or "x" in line` is a test.
        let is_test = c.get(3).is_some();
        (!is_test && !is_plain_default(&c[2])).then(|| format!("{}\"{MARK}\"", &c[1]))
    });
    apply(&OTHERWISE, &|c, _| {
        let is_test = c.get(4).is_some();
        (!is_test && !is_plain_default(&c[3])).then(|| format!("{}\"{MARK}\"", &c[1]))
    });
    if may_choose {
        apply(&TERNARY, &|c, _| {
            let group = |name| c.name(name).map_or("", |m| m.as_str());
            let hidden = |name| {
                let literal = group(name);
                match literal.is_empty() || is_plain_default(literal) {
                    true => literal.to_string(),
                    false => format!("\"{MARK}\""),
                }
            };
            let (then, other) = (hidden("then"), hidden("other"));
            let is_same = then == group("then") && other == group("other");
            (!is_same).then(|| format!("{}{then}{}{}{other}", &c[1], group("kept"), &c["colon"]))
        });
    }
    apply(&CONNECTION, &|c, _| {
        (!is_placeholder(c[2].trim())).then(|| format!("{}{MARK}{}", &c[1], &c[3]))
    });
    apply(&JOINED, &|c, _| {
        (!is_plain_default(&c[2])).then(|| format!("{}\"{MARK}\"", &c[1]))
    });
    apply(&YAML_VALUE, &|c, _| {
        // `token: Sha256` and `key: ed25519.PrivateKey` name a type.
        let is_dotted = c[2].contains('.')
            && c[2]
                .split('.')
                .all(|p| p.starts_with(|f: char| f.is_ascii_alphabetic()))
            && c[2].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.');
        let is_type = is_dotted
            || c[2].starts_with(|f: char| f.is_ascii_uppercase())
                && c[2].bytes().all(|b| b.is_ascii_alphanumeric())
                && c[2]
                    .trim_end_matches(|d: char| d.is_ascii_digit())
                    .bytes()
                    .all(|b| !b.is_ascii_digit());
        (is_mixed(&c[2]) && !is_type && !is_placeholder(&c[2])).then(|| format!("{}{MARK}", &c[1]))
    });
    apply(&LISTED, &|c, _| Some(format!("{}\"{MARK}\"", &c[1])));
    apply(&DEFINED, &|c, _| {
        (!is_placeholder(unquoted(&c[2]))).then(|| format!("{}\"{MARK}\"", &c[1]))
    });
    apply(&ASSIGNED, &|c, before| {
        if is_harmless(c, before) {
            return None;
        }
        let group = |name| c.name(name).map_or("", |m| m.as_str());
        let (name, head, call) = (group("name"), group("head"), group("call"));
        // `Field("value", description="...")` holds the value first.
        let kept = match group("first") {
            f if f.contains(',') && call.to_lowercase().contains("field") => "",
            f => f,
        };
        let after = group("after");
        Some(format!("{name}{head}{call}{kept}\"{MARK}\"{after}"))
    });
    apply(&BARE, &|c, _| {
        let is_plain = is_code(c) || is_placeholder(&c["value"]);
        (!is_plain).then(|| format!("{}{}{MARK}{}", &c["before"], &c["name"], &c["after"]))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_fast_path_preserves_named_redactions() {
        for snippet in [
            "ordinary documentation",
            r#"password = "example-value-42""#,
            r#"getenv("DB_PW") or "fallback1234""#,
            r#"apiKey: "sampleCredential12345""#,
            r#"clientPass = "value1234567""#,
            r#"token = ["first123456", "second123456"]"#,
        ] {
            let text = format!("https://docs.example.org/guide\n{snippet}");
            assert_eq!(redact(&text), redact_named(Cow::Borrowed(&text)));
        }
    }

    /// Fake credentials, joined at runtime so scanners stay quiet.
    fn fakes() -> Vec<String> {
        let body = "Zx9Yw8Vu7Ts6Rq5Po4Nm3Lk2Ji1Hg0Fe";
        vec![
            ["AK", "IA", "IOSFODNN7", "ABCDEFG"].concat(),
            ["gh", "p_", body].concat(),
            ["github", "_pat_", body].concat(),
            ["s", "k-", body].concat(),
            ["s", "k-proj-", body].concat(),
            ["s", "k-ant-api03-", body].concat(),
            ["xo", "xb-123456789012-", body].concat(),
            ["AI", "za", body, "abc"].concat(),
            ["s", "k_live_", body].concat(),
            ["ey", "JhbGciOiJIUzI1NiJ9.", "eyJzdWIiOiIxMjM0In0.", body].concat(),
        ]
    }

    #[test]
    fn fallbacks_headers_and_yaml_values_are_removed() {
        let value = ["zebra-", "Lamp-42x"].concat();
        for text in [
            format!("pw = os.getenv(\"PW\") or \"{value}\""),
            format!("const k = process.env.API_KEY ?? \"{value}\";"),
            format!("k = process.env['API_KEY'] || '{value}'"),
            format!("API_KEY_FALLBACK = \"{value}\""),
            format!("  password: {value}\n  user: me"),
            format!("# api_key: {value}"),
            format!("{{\"Authorization\": \"Token {value}\"}}"),
            format!("Authorization: Token {value}"),
            format!("DB_PASS_PROD = \"{value}\""),
            format!("env::var(\"API_KEY\").unwrap_or(\"{value}\")"),
            format!("add_argument(\"--password\", default=\"{value}\")"),
        ] {
            let out = redact(&text);
            assert!(!out.contains("Lamp") && out.contains(MARK), "{out}");
        }
        let hex = "9f8e7d6c5b4a3928".repeat(2);
        assert!(!redact(&format!("key = bytes.fromhex(\"{hex}\")")).contains(&hex));
        for text in [
            "token = token or \"none\"",
            "    token: Sha256",
            "    password: str",
            "digest = bytes.fromhex(\"00ff00ff00ff00ff00ff\")",
            "if token or other:",
            "if not token or \"foo\" in line:",
            "    private_key: ed25519.PrivateKey",
        ] {
            assert_eq!(redact(text), text);
        }
        assert!(is_blocked_path(Path::new("a/.SSH/x.py")));
    }

    #[test]
    fn known_token_shapes_are_removed() {
        for fake in fakes() {
            let text = format!("connect(\"{fake}\", 3)");
            let out = redact(&text);
            assert!(!out.contains(&fake[6..]), "{fake} leaked: {out}");
            assert!(out.ends_with(", 3)"), "{out}");
        }
    }

    #[test]
    fn private_keys_are_removed_even_when_cut_short() {
        let begin = ["-----BEGIN RSA ", "PRIVATE KEY-----"].concat();
        let end = ["-----END RSA ", "PRIVATE KEY-----"].concat();
        let whole = format!("K = '''{begin}\nMIIabc\nxyz\n{end}'''\nnext");
        assert_eq!(redact(&whole), format!("K = '''{MARK}\n\n\n'''\nnext"));
        assert!(!redact(&format!("{begin}\nMIIabc")).contains("MIIabc"));
    }

    #[test]
    fn passwords_of_letters_only_are_removed() {
        let word = ["correct", "horse"].concat();
        for text in [
            format!("postgres://admin:{word}@db/app"),
            format!("DB_PASSWORD={word}"),
            format!("https://x.test/?token={word}&page=2"),
        ] {
            assert!(!redact(&text).contains(&word), "{text}");
        }
    }

    #[test]
    fn lines_keep_their_numbers() {
        let begin = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        let key = format!("{begin}\n{0}\n{0}\n", "MIIEvQIBADAN".repeat(5));
        let end = begin.replace("BEGIN", "END");
        for text in [
            format!("a = 1\nKEY = '''{key}{end}'''\nb = 2"),
            "password = \"\"\"one\ntwo\nthree\"\"\"\nb = 2".to_string(),
            "passwords = [\n  'one',\n  'two',\n]\nb = 2".to_string(),
        ] {
            let out = redact(&text);
            assert_eq!(out.lines().count(), text.lines().count(), "{out}");
            assert!(out.ends_with("\nb = 2"), "{out}");
        }
    }

    #[test]
    fn text_about_private_keys_stays() {
        let begin = ["-----BEGIN ", "PRIVATE KEY-----"].concat();
        for text in [
            format!("HEADER = \"{begin}\"\nFOOTER = 5\n\ndef load(path): return 1"),
            format!("if data.startswith(\"{begin}\"):\n    return load(data)"),
        ] {
            assert_eq!(redact(&text), text);
        }
    }

    #[test]
    fn assigned_literals_are_removed() {
        for text in [
            r#"password = "hunter2""#,
            r#"def f(db_password: str = "hunter2"):"#,
            r#"{"password": "hunter2"}"#,
            r#"config['api_key'] = 'hunter2'"#,
            r#"password = b"hunter2""#,
            r#"password = "hun" "hunter2""#,
            r#"const apiKey: string = `hunter2`;"#,
            r#"if password == "hunter2":"#,
            r#"password = """hunter2""""#,
            r#"os.environ.setdefault("API_TOKEN", "hunter2")"#,
            "run DB_PASSWORD=hunter2 now",
            "postgres://admin:hunter2@db/app",
            r#"password = "$hunter2""#,
            r#"password = "<hunter2""#,
            r#"password = "${DB_PASSWORD:-hunter2}""#,
            r#"char password[] = "hunter2";"#,
            r#"std::string password{"hunter2"};"#,
            r##"#define DB_PASSWORD "hunter2""##,
            r#"let password = String::from("hunter2");"#,
            r#"password = os.getenv("PW", "hunter2")"#,
            r#"password: str = Field(default="hunter2")"#,
            r##"let secret = r#"hunter2"#;"##,
            r#"var password = @"hunter2";"#,
            r#"DB_PASS = "hunter2""#,
            r#"{"pass": "hunter2"}"#,
            r#"dbPass = "hunter2""#,
            r#"SECRET_KEY_BASE = "hunter2""#,
            r#"API_KEY_PROD = "hunter2""#,
            r#"passwords = ["one", "hunter2"]"#,
            r#"{"token": "string", "password": "hunter2"}"#,
            r#"{"type": "password", "password": "hunter2"}"#,
            r#"{:password => "hunter2"}"#,
            r#"['password' => 'hunter2']"#,
            "Authorization: Bearer hunter2hunter2",
            "Server=db;Password=hunter2;Database=app",
            "AccountName=a;AccountKey=hunter2==;",
            "https://api.test/v1?api_key=hunter2",
            "db_password=hunter2",
        ] {
            let out = redact(text);
            assert!(!out.contains("hunter2"), "{text} -> {out}");
            assert_eq!(redact(&out), out, "not stable for {text}");
        }
    }

    #[test]
    fn ordinary_text_stays_readable() {
        for text in [
            "password: str",
            "def login(user, password=None, token: str | None = None)",
            "password = get_password()",
            "da39a3ee5e6b4b0d3255bfef95601890afd80709",
            "123e4567-e89b-12d3-a456-426614174000",
            r#"PASSWORD_RESET_TEMPLATE = "registration/reset.html""#,
            r#"url = "https://example.com/a?b=c""#,
            r#"password = "${DB_PASSWORD}""#,
            r#"password = """#,
            "fn redact(text: &str) -> Cow<str>",
            "sk-learn-pipeline",
            r#"if token == "(":"#,
            r#"f(token, "utf-8")"#,
            r#"{"token": "string"}"#,
            r#"{"type": "password", "label": "Password"}"#,
            r#"Kind::Token => "a","#,
            "TOKEN=self.tok",
            "f(token=self.token, password=password)",
            "sk_test_connection_pool",
            r#"password = os.getenv("DB_PW")"#,
            "Bearer authentication",
            r#"password = "<your password>""#,
            "try:\n    pass\nexcept E: pass",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn credential_files_are_blocked() {
        for path in [
            ".env",
            "a/.env.local",
            ".env.example",
            "prod.env",
            "certs/server.PEM",
            "id_rsa",
            ".ssh/config",
            "service-account-prod.json",
        ] {
            assert!(is_blocked_path(Path::new(path)), "{path}");
        }
        for path in ["src/env.rs", "environment.py", "src/secrets.rs", "keys.go"] {
            assert!(!is_blocked_path(Path::new(path)), "{path}");
        }
    }
}
