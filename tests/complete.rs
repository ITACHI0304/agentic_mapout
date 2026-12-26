//! Checks every claim that a list is complete against a plain text search over
//! all projects that the other tests are made of.

mod common;

use common::*;
use mapout::FindOptions;
use regex::Regex;
use std::collections::HashSet;

/// Every string in a test's source that describes a project.
fn fixtures(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => while chars.next_if(|c| *c != '\n').is_some() {},
            '\'' => {
                // A character, not a string.
                let mut ahead = chars.clone();
                let first = ahead.next();
                let skip = if first == Some('\\') { 3 } else { 2 };
                if chars.clone().nth(skip - 1) == Some('\'') {
                    chars.nth(skip - 1);
                }
            }
            '"' => {
                let mut text = String::new();
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    match c {
                        '\\' => match chars.next() {
                            Some('n') => text.push('\n'),
                            Some('t') => text.push('\t'),
                            Some('\n') => while chars.next_if(|c| c.is_whitespace()).is_some() {},
                            Some(c) => text.push(c),
                            None => {}
                        },
                        c => text.push(c),
                    }
                }
                if text.starts_with("=== ") && text.split("=== ").skip(1).all(|p| p.contains('\n'))
                {
                    out.push(text);
                }
            }
            _ => {}
        }
    }
    out
}

/// The text with comments and strings turned into spaces.
fn code_only(path: &str, text: &str) -> String {
    let is_python = path.ends_with(".py") || path.ends_with(".pyi");
    let pattern = match is_python {
        true => r#"(?s)""".*?"""|'''.*?'''|"(\\.|[^"\\\n])*"|'(\\.|[^'\\\n])*'|#[^\n]*"#,
        false => r#"(?s)/\*.*?\*/|//[^\n]*|"(\\.|[^"\\\n])*"|'(\\.|[^'\\\n])+'"#,
    };
    let blank = |c: &regex::Captures| -> String {
        let keep = |c: char| if c == '\n' { '\n' } else { ' ' };
        c[0].chars().map(keep).collect()
    };
    Regex::new(pattern)
        .unwrap()
        .replace_all(text, blank)
        .into_owned()
}

/// Whether a use of a plain name can only mean a variable, parameter or
/// argument, judging by the text of its file.
fn is_local(code: &str, line: &str, name: &str) -> bool {
    let name = regex::escape(name);
    let has = |text: &str, pattern: String| Regex::new(&pattern).unwrap().is_match(text);
    if has(line, format!(r"(\.|->|::)\s*{name}\b")) {
        return false;
    }
    has(line, format!(r"[(,]\s*{name}\s*="))
        || has(
            code,
            format!(
                r"(?m)(\b(let|const|var|for|mut)\s+|^\s*){name}\s*(:[^=\n]+)?(=|:=|\bin\b)[^=]"
            ),
        )
        || has(
            code,
            format!(r"\b(def|function|fn|func|lambda)\b[^\n]*[(,\s]{name}\s*[,):=]"),
        )
        || has(code, format!(r"\b\w+[ *&]+{name}\s*[,)=;]"))
}

/// Claims that are right although the text does not show it: definition, use
/// and the reason.
const KNOWN: &[(&str, &str, &str)] = &[
    ("b.ts:2 readFile", "c.ts:2 ", "imported from a package"),
    (
        "src/store/mod.rs:1 disk",
        "src/store/mod.rs:8 ",
        "a field, not the module",
    ),
    (
        "storage/helper_test.go:2 Helper",
        "other.go:3 ",
        "Go does not export tests",
    ),
];

#[test]
fn every_claim_of_completeness_holds() {
    let sources = [include_str!("resolution.rs"), include_str!("answers.rs")];
    // Imports, and tags that repeat the opening one.
    let skipped = r"^\s*((from|import|use|export|#include|pub use|\})\b|</)";
    let skipped = Regex::new(skipped).unwrap();
    let mut wrong = Vec::new();
    let (mut asked, mut claimed) = (0, 0);
    for fixture in sources.iter().flat_map(|s| fixtures(s)) {
        let p = project(&fixture);
        let mut engine = p.engine();
        engine.refresh().unwrap();
        let mut defs = Vec::new();
        for file in &engine.graph().files {
            for (i, def) in file.defs.iter().enumerate() {
                defs.push((
                    file.path.clone(),
                    def.line,
                    file.def_name(i as u32).to_string(),
                ));
            }
        }
        for (path, line, name) in &defs {
            let plain = name.chars().all(|c| c.is_alphanumeric() || c == '_');
            let word = Regex::new(&format!(r"\b{}\b", regex::escape(name))).unwrap();
            if name.is_empty() || !plain {
                continue;
            }
            let options = FindOptions {
                body: false,
                guesses: false,
                limit: 5000,
            };
            let Ok(answer) = engine.find(&format!("{path}:{line}"), options) else {
                continue;
            };
            asked += 1;
            // Lines with several definitions give several answers.
            let title = answer.split("  ").next().unwrap_or_default();
            if answer.matches("complete list").count() != 1
                || title.rsplit('.').next() != Some(name)
            {
                continue;
            }
            claimed += 1;
            // Whatever is linked to this or another symbol of the name, and the
            // definitions themselves.
            let mut explained: HashSet<(String, u32)> = HashSet::new();
            for (path, line, _) in defs.iter().filter(|d| d.2 == *name) {
                explained.insert((path.clone(), *line));
                for edge in engine.references(path, *line).unwrap() {
                    let path = engine.graph().file(edge.file).path.clone();
                    explained.insert((path, edge.line));
                }
            }
            for file in &engine.graph().files {
                let text = p.read(&file.path);
                let code = code_only(&file.path, &text);
                for (i, at) in code.lines().enumerate() {
                    if word.is_match(at)
                        && !skipped.is_match(at)
                        && !explained.contains(&(file.path.clone(), i as u32 + 1))
                        && !is_local(&code, at, name)
                    {
                        let claim = format!("{path}:{line} {name}");
                        let place = format!("{}:{} ", file.path, i + 1);
                        if !KNOWN.iter().any(|k| k.0 == claim && k.1 == place) {
                            wrong.push(format!("{claim}: {place}{at}"));
                        }
                    }
                }
            }
        }
    }
    println!("{asked} asked, {claimed} claimed");
    assert!(
        claimed > 100,
        "only {claimed} of {asked} were called complete"
    );
    assert!(
        wrong.is_empty(),
        "{} claims:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
