//! Project files that decide what an import refers to.

use crate::facts::Config;
use serde_json::Value;

pub fn is_config(name: &str) -> bool {
    matches!(name, "go.mod" | "Cargo.toml" | "package.json")
        || (name.ends_with(".json")
            && (name.starts_with("tsconfig") || name.starts_with("jsconfig")))
}

pub fn parse(path: &str, text: &str) -> Config {
    let name = path.rsplit('/').next().unwrap_or(path);
    let parsed = match name {
        "go.mod" => go_mod(text),
        "Cargo.toml" => cargo(text),
        "package.json" => npm(text),
        _ => tsconfig(text),
    };
    parsed.unwrap_or_default()
}

fn go_mod(text: &str) -> Option<Config> {
    let line = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("module "))?;
    let module = line.split("//").next()?.trim().trim_matches('"');
    Some(Config::GoMod {
        module: module.to_string(),
    })
}

fn cargo(text: &str) -> Option<Config> {
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let str_at = |table: &str, key: &str| -> Option<String> {
        doc.get(table)?.get(key)?.as_str().map(str::to_string)
    };
    let mut deps = Vec::new();
    for table in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(table) = doc.get(table).and_then(|t| t.as_table_like()) else {
            continue;
        };
        for (alias, spec) in table.iter() {
            // Only renames matter; other dependencies go by their own name.
            if let Some(package) = spec.get("package").and_then(|p| p.as_str()) {
                deps.push((alias.replace('-', "_"), package.replace('-', "_")));
            }
        }
    }
    let name = str_at("lib", "name").or_else(|| str_at("package", "name"))?;
    Some(Config::Cargo {
        name: name.replace('-', "_"),
        lib: str_at("lib", "path"),
        deps,
    })
}

fn npm(text: &str) -> Option<Config> {
    let json: Value = serde_json::from_str(text).ok()?;
    let name = json.get("name")?.as_str()?.to_string();
    let mut entry = Vec::new();
    for key in ["source", "types", "typings", "module", "main"] {
        if let Some(path) = json.get(key).and_then(Value::as_str) {
            entry.push(path.to_string());
        }
    }
    let root = json.get("exports").map(|e| e.get(".").unwrap_or(e));
    collect_strings(root, &mut entry, 0);
    Some(Config::Npm { name, entry })
}

fn collect_strings(value: Option<&Value>, out: &mut Vec<String>, depth: u32) {
    match value {
        Some(Value::String(s)) => out.push(s.clone()),
        Some(Value::Object(map)) if depth < 4 => {
            for (key, v) in map {
                if !key.starts_with("./") {
                    collect_strings(Some(v), out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn tsconfig(text: &str) -> Option<Config> {
    let json: Value = serde_json::from_str(&strip_comments(text)).ok()?;
    let strings = |v: &Value| -> Vec<String> {
        match v {
            Value::String(s) => vec![s.clone()],
            Value::Array(items) => items
                .iter()
                .filter_map(|i| i.as_str().map(str::to_string))
                .collect(),
            _ => Vec::new(),
        }
    };
    let options = json.get("compilerOptions");
    let option = |key: &str| options.and_then(|o| o.get(key));
    let paths = option("paths").and_then(Value::as_object);
    Some(Config::TsConfig {
        extends: json.get("extends").map(strings).unwrap_or_default(),
        base_url: option("baseUrl").and_then(Value::as_str).map(Into::into),
        paths: paths
            .into_iter()
            .flatten()
            .map(|(pattern, targets)| (pattern.clone(), strings(targets)))
            .collect(),
    })
}

/// Turns JSON with comments and trailing commas into plain JSON.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => while chars.next_if(|c| *c != '\n').is_some() {},
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            ('}' | ']', _) => {
                let kept = out.trim_end().trim_end_matches(',').len();
                out.truncate(kept);
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tsconfig_with_comments_and_trailing_commas() {
        let text = r#"{ // note
          "extends": "./base.json", /* x */
          "compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*",], }, },
        }"#;
        assert_eq!(
            parse("tsconfig.json", text),
            Config::TsConfig {
                extends: vec!["./base.json".into()],
                base_url: Some(".".into()),
                paths: vec![("@/*".into(), vec!["src/*".into()])],
            }
        );
    }

    #[test]
    fn broken_config_is_ignored() {
        for name in ["go.mod", "Cargo.toml", "package.json", "tsconfig.json"] {
            assert_eq!(parse(name, "{ not valid"), Config::None);
        }
    }
}
