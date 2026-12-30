//! Turns answers into short text. Everything printed goes through [`emit`].

use crate::Engine;
use crate::facts::*;
use crate::graph::{DefId, Edge, Graph, parent_dir};
use crate::lang::is_test_path;
use crate::secrets::redact;
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::cmp::Reverse;

/// Smallest limit that still fits a useful answer.
pub const MIN_LIMIT: usize = 50;
/// Bytes kept free for the line that says what was left out.
const NOTE: usize = 60;

/// Text that is safe to print: no credentials, control or invisible characters.
pub fn emit(text: &str) -> String {
    let text = redact(text);
    let is_unsafe = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
    };
    if !text.contains(is_unsafe) {
        return text.into_owned();
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match is_unsafe(c) {
            true => out.extend(c.escape_unicode()),
            false => out.push(c),
        }
    }
    out
}

/// Effective length in ASCII-equivalent bytes: non-ASCII bytes cost more
/// tokens per byte than ASCII.
pub(crate) fn cost(text: &str) -> usize {
    text.len()
        .saturating_add(text.bytes().filter(|b| !b.is_ascii()).count())
}

/// Rough number of tokens in a text.
pub fn tokens(text: &str) -> usize {
    cost(text).saturating_mul(2).div_ceil(7)
}

/// A path as shown in answers, always on one line.
pub fn shown(path: &str) -> Cow<'_, str> {
    match path.contains(['\n', '\r', '\t']) {
        true => path.escape_debug().to_string().into(),
        false => path.into(),
    }
}

/// `1 file`, `2 files`.
pub fn count(n: usize, noun: &str) -> String {
    let ending = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{ending}")
}

/// The start of a text, ending in `…` if it was cut. Credentials go first, as
/// half of one can no longer be recognised.
pub fn cut(text: &str, bytes: usize) -> Cow<'_, str> {
    let text = redact(text);
    if text.len() <= bytes {
        return text;
    }
    let mut end = bytes.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end]).into()
}

/// The start of a text within `budget` weighted bytes, ending in `…` if cut.
pub(crate) fn cut_cost(text: &str, budget: usize) -> Cow<'_, str> {
    let text = redact(text);
    if cost(&text) <= budget {
        return text;
    }
    let suffix = if budget >= cost("…") { "…" } else { "" };
    let max = budget - cost(suffix);
    let mut used = 0;
    let mut end = 0;
    for (at, c) in text.char_indices() {
        let next = used + if c.is_ascii() { 1 } else { c.len_utf8() * 2 };
        if next > max {
            break;
        }
        used = next;
        end = at + c.len_utf8();
    }
    format!("{}{suffix}", &text[..end]).into()
}

/// An answer that never grows past its limit.
pub struct Page {
    text: String,
    used: usize,
    limit: usize,
    notes: Vec<String>,
    hint_blocks: Option<Vec<std::ops::Range<usize>>>,
}

impl Page {
    pub fn new(tokens: usize) -> Page {
        Page {
            text: String::new(),
            used: 0,
            limit: tokens.max(MIN_LIMIT).saturating_mul(7) / 2,
            notes: Vec::new(),
            hint_blocks: None,
        }
    }

    /// Weighted bytes that a further line may take.
    pub fn room(&self) -> usize {
        (self.limit - NOTE).saturating_sub(self.used + 1)
    }

    pub(crate) fn begin_hints(&mut self) {
        self.hint_blocks = Some(Vec::new());
    }

    /// Keep each labelled block atomic. Deleting from the end preserves
    /// earlier offsets, including those after multibyte source text.
    pub(crate) fn filter_hints(&mut self, mut repeat: impl FnMut(&str) -> bool) {
        let mut skipped = false;
        for block in self
            .hint_blocks
            .take()
            .unwrap_or_default()
            .into_iter()
            .rev()
        {
            let text = &self.text[block.clone()];
            if text.len() > 48 && repeat(text) {
                self.used -= cost(text);
                self.text.replace_range(block, "");
                skipped = true;
            }
        }
        if skipped {
            self.note("hints already shown".into());
        }
    }

    /// Adds a line if it fits.
    pub fn line(&mut self, line: &str) -> bool {
        let line = emit(line);
        let size = cost(&line);
        let fits = size <= self.room();
        if fits {
            if let Some(blocks) = &mut self.hint_blocks {
                blocks.push(self.text.len()..self.text.len() + line.len() + 1);
            }
            self.text.push_str(&line);
            self.text.push('\n');
            self.used = self.used.saturating_add(size + 1);
        }
        fits
    }

    /// Adds a line, cut short if it has to be.
    pub fn head(&mut self, line: &str) {
        let line = emit(line);
        let line = cut_cost(&line, self.room().max(8)).into_owned();
        self.line(&line);
    }

    /// Adds `label` followed by as many parts as fit in `bytes`. Returns how
    /// many were left out.
    pub fn list(&mut self, label: &str, parts: &[String], separator: &str, bytes: usize) -> usize {
        let bytes = bytes.min(self.room());
        let mut line = label.to_string();
        let mut size = cost(&line);
        let sep = cost(separator);
        let mut used = 0;
        for part in parts {
            let (gap, gap_size) = if used == 0 {
                (" ", 1)
            } else {
                (separator, sep)
            };
            let part = emit(part);
            let part_size = cost(&part);
            if size + gap_size + part_size > bytes {
                break;
            }
            line.push_str(gap);
            line.push_str(&part);
            size += gap_size + part_size;
            used += 1;
        }
        if used > 0 && !self.line(&line) {
            used = 0;
        }
        parts.len() - used
    }

    /// Says at the end that something was left out.
    pub fn note(&mut self, note: String) {
        self.notes.push(note);
    }

    pub fn finish(self) -> String {
        let mut out = emit(&self.text);
        if !self.notes.is_empty() {
            let notes = emit(&self.notes.join("; "));
            let room = self.limit.saturating_sub(cost(&out) + 1);
            out.push_str(&cut_cost(&notes, room.max(NOTE - 1)));
            out.push('\n');
        }
        while cost(&out) > self.limit {
            // Only when removing credentials made the text longer.
            let end = out.trim_end().rfind('\n').map_or(0, |at| at + 1);
            if end == 0 {
                return cut_cost(&out, self.limit).into_owned();
            }
            out.truncate(end);
        }
        out
    }
}

/// Name of the place a use sits in, or nothing at the top of a file.
pub fn enclosing(g: &Graph, edge: &Edge) -> String {
    match (edge.kind, edge.from) {
        (RefKind::Import, _) => "import".to_string(),
        (RefKind::Inherit, _) => "inherits".to_string(),
        (_, None) => String::new(),
        (_, Some(def)) => {
            let facts = g.file(edge.file);
            test_around(facts, def).unwrap_or_else(|| facts.qualified(def))
        }
    }
}

/// Longest title of a test that is shown.
const TITLE: usize = 40;

/// The title of the test that a definition is in.
fn test_around(facts: &FileFacts, def: u32) -> Option<String> {
    let parent = |d: &u32| facts.defs.get(*d as usize).and_then(|d| d.parent);
    let mut around = std::iter::successors(Some(def), parent);
    let test = around.find(|d| {
        facts
            .defs
            .get(*d as usize)
            .is_some_and(|d| d.kind == Kind::Test)
    })?;
    Some(format!("\"{}\"", cut(facts.def_name(test), TITLE)))
}

/// Name of a definition within its file, short even inside of tests.
pub fn title(facts: &FileFacts, def: u32) -> String {
    let is_test = facts
        .defs
        .get(def as usize)
        .is_some_and(|d| d.kind == Kind::Test);
    match test_around(facts, def) {
        Some(test) if is_test => test,
        Some(test) => format!("{test}.{}", facts.def_name(def)),
        None => facts.qualified(def),
    }
}

/// Uses within one file as `3 import`, `57,60 View.post`.
pub fn uses_in_file(g: &Graph, edges: &[Edge]) -> Vec<(String, usize)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for edge in edges {
        let place = enclosing(g, edge);
        match groups.iter_mut().find(|(p, _)| *p == place) {
            Some((_, lines)) => lines.push(edge.line.to_string()),
            None => groups.push((place, vec![edge.line.to_string()])),
        }
    }
    let show = |(place, lines): (String, Vec<String>)| match place.is_empty() {
        true => (lines.join(","), lines.len()),
        false => (format!("{} {place}", lines.join(",")), lines.len()),
    };
    groups.into_iter().map(show).collect()
}

/// Folders with code that shows or measures the project, or that was copied
/// into it, rather than being it.
const ASIDE: &[&str] = &[
    "bench",
    "benches",
    "benchmark",
    "benchmarks",
    "demo",
    "demos",
    "doc",
    "docs",
    "example",
    "examples",
    "extern",
    "external",
    "sample",
    "samples",
    "third-party",
    "third_party",
    "vendor",
    "vendored",
    "vendors",
];

/// Files this far away, by [`distance`], are not the project's own code.
pub const ASIDE_FROM: u8 = 3;

pub fn is_aside(path: &str) -> bool {
    parent_dir(path).split('/').any(|d| ASIDE.contains(&d))
}

/// How little a file has to do with work on a definition in `home`: its own
/// file, its package, other source, examples, tests.
pub fn distance(path: &str, home: Option<&str>) -> u8 {
    let package = home.map(parent_dir).filter(|dir| !dir.is_empty());
    let is_near = |dir: &str| {
        let rest = path.strip_prefix(dir);
        rest.is_some_and(|r| r.starts_with('/'))
    };
    if home == Some(path) {
        0
    } else if is_test_path(path) {
        4
    } else if is_aside(path) {
        3
    } else if package.is_some_and(is_near) {
        1
    } else {
        2
    }
}

/// Puts the files that matter most to a reader first: the nearest, and among
/// those the ones with the most uses.
pub fn order(g: &Graph, edges: &mut [Edge], home: Option<u32>) {
    let home = home.map(|f| &*g.file(f).path);
    let mut files: FxHashMap<u32, (u8, Reverse<usize>)> = FxHashMap::default();
    for edge in edges.iter() {
        let far = || (distance(&g.file(edge.file).path, home), Reverse(0));
        files.entry(edge.file).or_insert_with(far).1.0 += 1;
    }
    edges.sort_by_key(|e| (files.get(&e.file).copied(), e.file, e.line));
}

/// Edges split by file, in the order given.
pub fn by_file(edges: &[Edge]) -> impl Iterator<Item = &[Edge]> {
    edges.chunk_by(|a, b| a.file == b.file)
}

/// How much is said about each use in a list without code.
#[derive(Clone, Copy, PartialEq)]
pub enum Detail {
    /// The place it is in.
    Names,
    /// The same, but only line numbers for tests.
    NoTestNames,
}

/// Label and uses for one line of a list.
fn file_line(
    g: &Graph,
    group: &[Edge],
    mark: &str,
    detail: Detail,
) -> (String, Vec<(String, usize)>) {
    let path = &g.file(group[0].file).path;
    let uses = match detail == Detail::NoTestNames && is_test_path(path) {
        true => group.iter().map(|e| (e.line.to_string(), 1)).collect(),
        false => uses_in_file(g, group),
    };
    (format!("{mark}{}:", shown(path)), uses)
}

/// Weighted bytes that [`add_uses`] needs for everything.
pub fn uses_length(g: &Graph, edges: &[Edge], mark: &str, detail: Detail) -> usize {
    let length = |group| {
        let (label, uses) = file_line(g, group, mark, detail);
        cost(&label)
            + uses
                .iter()
                .map(|(text, _)| cost(&emit(text)) + 2)
                .sum::<usize>()
    };
    by_file(edges).map(length).sum()
}

/// Adds one line per file, for `most` files, leaving `reserve` bytes free.
/// Returns how many uses, and files with all of their uses, did not fit.
pub fn add_uses(
    page: &mut Page,
    g: &Graph,
    edges: &[Edge],
    mark: &str,
    detail: Detail,
    most: usize,
    reserve: usize,
) -> (usize, usize) {
    let (mut uses, mut files) = (0, 0);
    for (i, group) in by_file(edges).enumerate() {
        let (label, parts) = file_line(g, group, mark, detail);
        let is_plain = parts.iter().all(|(text, _)| !text.contains(' '));
        let separator = if is_plain { "," } else { "; " };
        let (parts, sizes): (Vec<String>, Vec<usize>) = parts.into_iter().unzip();
        let room = page.room().saturating_sub(reserve);
        let left = match i < most {
            true => page.list(&label, &parts, separator, room),
            false => parts.len(),
        };
        files += usize::from(left == parts.len());
        uses += sizes[sizes.len() - left..].iter().sum::<usize>();
    }
    (uses, files)
}

/// Longest piece of code shown for one use.
const CODE: usize = 100;

/// Uses with their code, as ` 41 handler: return s.get(1)` under each file.
/// `None` when a file has changed since it was indexed.
pub fn uses_with_code(engine: &Engine, edges: &[Edge], mark: &str, name: &str) -> Option<String> {
    let g = engine.graph();
    let mut out = String::new();
    for group in by_file(edges) {
        // Credentials can span lines, so the whole file is needed.
        let text = engine.current(group[0].file)?;
        let text = redact(&text);
        let lines: Vec<&str> = text.lines().collect();
        out += &format!("{mark}{}\n", shown(&g.file(group[0].file).path));
        for edge in group {
            let code = code_at(&lines, edge.line, name);
            let place = match (enclosing(g, edge), edge.kind) {
                (_, RefKind::Import) if code.contains("import") => String::new(),
                (_, RefKind::Inherit) => String::new(),
                (place, _) => place,
            };
            let gap = if place.is_empty() { "" } else { " " };
            out += &format!(" {}{gap}{place}: {code}\n", edge.line);
        }
    }
    Some(out)
}

/// The code from a line on, until its brackets close.
pub fn code_at(lines: &[&str], line: u32, name: &str) -> String {
    let start = (line as usize).saturating_sub(1);
    let mut code = String::new();
    for line in lines.iter().skip(start).take(12) {
        if !code.is_empty() {
            code.push(' ');
        }
        code += line.trim();
        let count = |set: [char; 3]| code.matches(set).count();
        let is_open = count(['(', '[', '{']) > count([')', ']', '}']);
        if code.len() > CODE || !is_open || code.ends_with('{') || code.ends_with(':') {
            break;
        }
    }
    // Far into a long line, start shortly before the name.
    match code.find(name).filter(|at| at + name.len() > CODE - 20) {
        Some(at) => {
            let mut from = at.saturating_sub(CODE / 3);
            while !code.is_char_boundary(from) {
                from -= 1;
            }
            format!("…{}", cut(&code[from..], CODE))
        }
        None => cut(&code, CODE).into_owned(),
    }
}

/// Says how much [`add_uses`] left out.
pub fn note_left(page: &mut Page, (uses, files): (usize, usize), noun: &str) {
    let uses_left = format!("+{}", count(uses, noun));
    match (uses, files) {
        (0, _) => {}
        (_, 0) => page.note(uses_left),
        _ => page.note(format!("{uses_left}, {}", count(files, "more file"))),
    }
}

/// `Store.get src/store.py:28`
pub fn place(g: &Graph, id: DefId) -> String {
    let file = g.file(id.file);
    format!(
        "{} {}:{}",
        title(file, id.def),
        shown(&file.path),
        g.def(id).line
    )
}

/// Definitions as `name:line`, with the path once for each other file.
pub fn places(g: &Graph, home: u32, ids: &[DefId]) -> Vec<String> {
    let mut sorted = ids.to_vec();
    // Stable, so names in a file keep their order.
    sorted.sort_by_key(|id| (id.file != home, id.file));
    let mut out = Vec::new();
    let mut at = home;
    for id in sorted {
        let name = format!("{}:{}", title(g.file(id.file), id.def), g.def(id).line);
        out.push(match id.file == at {
            true => name,
            false => format!("{}: {name}", shown(&g.file(id.file).path)),
        });
        at = id.file;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_files_come_before_examples_and_tests() {
        let far = |path| distance(path, Some("src/click/utils.py"));
        let order = [
            "src/click/utils.py",
            "src/click/ui/term.py",
            "src/other/a.py",
            "examples/a.py",
            "tests/test_a.py",
        ];
        assert_eq!(order.map(far), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_credential_is_removed_before_it_is_cut() {
        let key = ["gh", "p_", &"Zx9Yw8Vu7Ts6".repeat(3)].concat();
        let text = format!("load(\"{key}\")");
        assert!(!cut(&text, 20).contains("Zx9"));
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(emit("a\u{1b}[31m\tb\n"), "a\\u{1b}[31m\tb\n");
    }

    #[test]
    fn a_page_keeps_its_limit_and_its_note() {
        for limit in [50, 51, 200] {
            let mut page = Page::new(limit);
            page.head(&"é".repeat(900));
            let mut left = 0;
            for i in 0..100 {
                left += usize::from(!page.line(&format!("line {i}")));
            }
            page.note(format!("+{left} lines"));
            let text = page.finish();
            assert!(tokens(&text) <= limit, "{} > {limit}", tokens(&text));
            assert!(text.ends_with(&format!("+{left} lines\n")));
        }
    }

    #[test]
    fn non_ascii_text_costs_more_tokens_per_byte() {
        let ascii = "a".repeat(120);
        let latin = "é".repeat(60);
        let cjk = "雪".repeat(40);
        assert_eq!(ascii.len(), latin.len());
        assert_eq!(ascii.len(), cjk.len());
        assert!(tokens(&latin) > tokens(&ascii));
        assert!(tokens(&cjk) > tokens(&ascii));
        let mut page = Page::new(50);
        page.head(&"雪".repeat(300));
        let text = page.finish();
        assert!(tokens(&text) <= 50, "{} > 50", tokens(&text));
    }
}
