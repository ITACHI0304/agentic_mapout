//! Source-first answers for edits spanning several definitions.

use crate::Engine;
use crate::facts::{Lang, RefKind};
use crate::find::{lines_of, split_names};
use crate::graph::{Confidence, DefId, Edge};
use crate::impact::is_test;
use crate::links;
use crate::query::{Lookup, look_up};
use crate::render::{Page, by_file, count, distance, emit, order, shown, title};
use anyhow::{Result, bail};
use rustc_hash::FxHashSet;
use std::cmp::Reverse;

/// Bound source reads and avoid scanning for callers of very broad names.
const BLOCKS: usize = 32;
const CONTEXT: usize = 12;

struct Span {
    id: DefId,
    first: u32,
    last: u32,
    priority: usize,
}

pub(crate) fn find_edit(
    engine: &Engine,
    names: &[String],
    needle: Option<&str>,
    limit: usize,
    pack: bool,
) -> Result<String> {
    if needle.is_some_and(|s| s.trim().is_empty() || s.contains(['\n', '\r'])) {
        bail!("--match needs non-empty single-line text");
    }
    let g = engine.graph();
    let mut page = Page::new(limit);
    let mut seen = FxHashSet::default();
    let mut matches = Vec::new();
    let mut problems = Vec::new();
    let names = split_names(engine, names);
    // Explicit locations and qualified names can deliberately target distinct
    // definitions that share a short name.
    let compact = pack && names.iter().all(|n| !n.contains([':', '.']));
    let skipped = names.len().saturating_sub(BLOCKS);
    for name in names.into_iter().take(BLOCKS) {
        let symbols = match look_up(engine, &name) {
            Ok(Lookup::Symbols(symbols)) => symbols,
            Ok(Lookup::Inside(symbol)) => vec![symbol],
            Ok(Lookup::File(path)) => {
                problems.push(format!("{} needs a name or line", shown(&path)));
                continue;
            }
            Err(error) => {
                problems.push(error.to_string());
                continue;
            }
        };
        for (rank, symbol) in symbols.into_iter().enumerate() {
            for id in symbol {
                if seen.insert(id) {
                    matches.push((rank, id));
                }
            }
        }
    }
    if skipped > 0 {
        page.note(format!("{} skipped", count(skipped, "name")));
    }
    if matches.is_empty() {
        page.head(
            problems
                .first()
                .map_or("give a symbol name or path:line", String::as_str),
        );
        if problems.len() > 1 {
            page.note(format!("+{} unresolved", problems.len() - 1));
        }
        bail!("{}", page.finish().trim_end());
    }

    // Show an initial match for each name before its less likely alternatives.
    matches.sort_by_key(|&(rank, id)| (distance(&g.file(id.file).path, None), rank));
    let mut spans: Vec<_> = matches
        .into_iter()
        .enumerate()
        .map(|(priority, (_, id))| {
            let d = g.def(id);
            Span {
                id,
                first: d.start_line,
                last: d.end_line,
                priority,
            }
        })
        .collect();
    spans.sort_by_key(|s| (s.id.file, s.first, Reverse(s.last)));
    // A class and a requested method, or multiple names on one line, share text.
    let mut merged: Vec<Span> = Vec::new();
    for span in spans {
        if let Some(prev) = merged.last_mut()
            && prev.id.file == span.id.file
            && (prev.last >= span.first
                || (prev.last.checked_add(1) == Some(span.first)
                    && g.name(prev.id) == g.name(span.id)
                    && g.def(prev.id).parent == g.def(span.id).parent
                    && title(g.file(prev.id.file), prev.id.def)
                        == title(g.file(span.id.file), span.id.def)))
        {
            prev.last = prev.last.max(span.last);
            prev.priority = prev.priority.min(span.priority);
        } else {
            merged.push(span);
        }
    }
    merged.sort_by_key(|s| s.priority);
    let alternatives = if compact {
        compact_spans(engine, &mut merged, &mut seen, &mut page)
    } else {
        Vec::new()
    };
    let mut left = merged.len();
    let mut partial = false;
    for span in merged.iter().take(BLOCKS) {
        let id = span.id;
        let file = g.file(id.file);
        let head = format!(
            "{}:{}-{}  {}",
            shown(&file.path),
            span.first,
            span.last,
            title(file, id.def)
        );
        if !page.line(&head) {
            if left == merged.len() {
                page.head(&head);
            }
            break;
        }
        left -= 1;
        let Some(text) = engine.current(id.file) else {
            partial = true;
            page.note("source unavailable".into());
            break;
        };
        let block = emit(&lines_of(
            &crate::secrets::redact(&text),
            span.first,
            span.last,
        ));
        if !page.line(&block) {
            // Never cut a line mid-token. Redact the entire block before taking a prefix.
            let mut missing = block.lines().count();
            for line in block.lines() {
                if !page.line(line) {
                    break;
                }
                missing -= 1;
            }
            partial = true;
            page.note(format!("{} omitted", count(missing, "line")));
            break;
        }
    }
    if left > 0 {
        page.note(format!("{} omitted", count(left, "source block")));
    }
    if pack && !partial && left == 0 {
        test_anchors(engine, &merged, &mut page);
    }
    if left == 0 && !partial && seen.len() <= CONTEXT && page.room() >= 64 {
        examples(engine, &merged, &seen, needle, &mut page, pack);
    } else if needle.is_some() {
        page.note("call search skipped".into());
    }
    if !alternatives.is_empty() {
        let omitted = page.list("other languages:", &alternatives, ", ", 480);
        if omitted > 0 {
            page.note(format!("+{omitted} other locations"));
        }
    }
    if !problems.is_empty() {
        page.note(format!("{} unresolved: {}", problems.len(), problems[0]));
    }
    Ok(page.finish())
}

/// Keep every selected definition, even when its source overlaps a larger block.
fn examples(
    engine: &Engine,
    spans: &[Span],
    selected: &FxHashSet<DefId>,
    needle: Option<&str>,
    page: &mut Page,
    pack: bool,
) {
    let g = engine.graph();
    let mut ids: Vec<_> = selected.iter().copied().collect();
    ids.sort_unstable();
    let mut seen = FxHashSet::default();
    let mut symbols = Vec::new();
    for id in ids {
        if !seen.contains(&id) {
            let symbol = g.same_symbol(id);
            seen.extend(symbol.iter().copied());
            symbols.push(symbol);
        }
    }
    let mut tests = Vec::new();
    let mut calls = Vec::new();
    for (symbol, mut edges) in symbols.iter().zip(links::uses(g, &symbols)) {
        edges.retain(|e| {
            e.confidence == Confidence::Exact
                && e.kind == RefKind::Call
                && !spans
                    .iter()
                    .any(|s| s.id.file == e.file && (s.first..=s.last).contains(&e.line))
        });
        order(g, &mut edges, Some(symbol[0].file));
        let mut files = FxHashSet::default();
        let mut candidates = Vec::new();
        for e in edges {
            if is_test(g, &e) {
                if files.insert(e.file) {
                    candidates.push(e);
                }
            } else {
                calls.push(e);
            }
        }
        // Give distinct symbols a first choice before adding a second test file.
        let name = g.name(symbol[0]);
        candidates.sort_by_key(|e| {
            !g.file(e.file)
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .contains(name)
        });
        tests.extend(candidates.into_iter().enumerate());
    }
    tests.sort_by_key(|(rank, _)| *rank);
    let places = |edges: &[Edge]| {
        let mut files = FxHashSet::default();
        edges
            .iter()
            .filter(|e| files.insert(e.file))
            .take(2)
            .map(|e| format!("{}:{}", shown(&g.file(e.file).path), e.line))
            .collect::<Vec<_>>()
    };
    let tests: Vec<_> = tests.into_iter().map(|(_, e)| e).collect();
    if pack {
        supporting_lines(engine, spans, &tests, page);
    } else {
        page.list("sample tests:", &places(&tests), ", ", page.room().min(240));
    }
    order(g, &mut calls, Some(spans[0].id.file));
    if let Some(needle) = needle {
        calls.dedup_by_key(|e| (e.file, e.line));
        matching_lines(engine, &calls, needle, page);
    } else {
        page.list("sample calls:", &places(&calls), ", ", page.room().min(240));
    }
}

/// Like fixed-string grep restricted to resolved call lines. Never search raw
/// credentials, follow arbitrary paths or reuse a line from a changed file.
fn matching_lines(engine: &Engine, calls: &[Edge], needle: &str, page: &mut Page) {
    const MAX_FILES: usize = 64;
    const MAX_BYTES: usize = 4 * 1024 * 1024;
    let mut bytes = 0;
    let mut found = false;
    for (i, group) in by_file(calls).enumerate() {
        if i == MAX_FILES || bytes >= MAX_BYTES {
            return page.note("call search truncated".into());
        }
        let file = group[0].file;
        let Some(text) = engine.current(file) else {
            return page.note("call source unavailable".into());
        };
        bytes += text.len();
        let text = crate::secrets::redact(&text);
        let mut lines = text.lines().enumerate();
        for edge in group {
            let Some((_, line)) = lines.find(|(idx, _)| *idx + 1 == edge.line as usize) else {
                return page.note("call source unavailable".into());
            };
            if !line.contains(needle) {
                continue;
            }
            if !found && !page.line("matching non-test call lines:") {
                return page.note("call lines omitted".into());
            }
            found = true;
            if !page.line(&format!(
                "{}:{} {}",
                shown(&engine.graph().file(file).path),
                edge.line,
                line.trim()
            )) {
                return page.note("call lines omitted".into());
            }
        }
    }
    if !found {
        page.note("no matching non-test call lines".into());
    }
}

/// Only show lines outside requested definitions. Choose one call window per
/// test file before imports, so import-heavy modules cannot crowd out tests.
fn supporting_lines(engine: &Engine, spans: &[Span], tests: &[Edge], page: &mut Page) {
    let g = engine.graph();
    let covered = |file, line| {
        spans
            .iter()
            .any(|s| s.id.file == file && (s.first..=s.last).contains(&line))
    };
    let mut seen = FxHashSet::default();
    for edge in tests.iter().filter(|e| seen.insert(e.file)).take(2) {
        let Some(text) = engine.current(edge.file) else {
            page.note("test source unavailable".into());
            continue;
        };
        let text = crate::secrets::redact(&text);
        let mut first = edge.line.saturating_sub(5).max(1);
        let mut last = edge.line + 4;
        for span in spans.iter().filter(|s| s.id.file == edge.file) {
            if span.last < edge.line {
                first = first.max(span.last + 1);
            }
            if span.first > edge.line {
                last = last.min(span.first - 1);
            }
        }
        let label = format!("sample test {}:", shown(&g.file(edge.file).path));
        let block = format!("{label}{first}\n{}", lines_of(&text, first, last));
        if (crate::render::cost(&emit(&block)) > 900 || !page.line(&block))
            && !page.line(&format!("{label}{}", edge.line))
        {
            page.note("test locations omitted".into());
            return;
        }
    }
    let mut seen = FxHashSet::default();
    for file in spans
        .iter()
        .map(|s| s.id.file)
        .filter(|&f| seen.insert(f))
        .take(4)
    {
        if page.room() < 48 {
            break;
        }
        let Some(text) = engine.current(file) else {
            page.note("imports unavailable".into());
            continue;
        };
        let text = crate::secrets::redact(&text);
        let mut imports = Vec::new();
        for (idx, line) in text.lines().take(48).enumerate() {
            let n = idx as u32 + 1;
            if covered(file, n)
                || tests
                    .iter()
                    .any(|e| e.file == file && e.line.abs_diff(n) <= 5)
            {
                continue;
            }
            if ["from ", "import ", "use ", "#include "]
                .iter()
                .any(|p| line.starts_with(p))
            {
                imports.push(format!("{n} {line}"));
            }
        }
        if !imports.is_empty() {
            let label = format!("sample imports {}:", shown(&g.file(file).path));
            page.list(&label, &imports, "\n", 640);
        }
    }
}

/// File-name matches are navigation hints, not verified call edges.
fn test_anchors(engine: &Engine, spans: &[Span], page: &mut Page) {
    use std::path::Path;
    let g = engine.graph();
    let mut names = FxHashSet::default();
    for span in spans.iter().take(BLOCKS) {
        let file = g.file(span.id.file);
        let Some(stem) = Path::new(&file.path).file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        match file.lang {
            Lang::Cpp => {
                for ext in ["cc", "cpp", "cxx"] {
                    names.insert(format!("{stem}_test.{ext}"));
                }
            }
            Lang::Python => {
                names.insert(format!("test_{stem}.py"));
            }
            _ => {}
        }
    }
    if names.is_empty() || page.room() < 64 {
        return;
    }
    for (i, f) in engine
        .files()
        .iter()
        .enumerate()
        .filter(|(i, f)| {
            f.skipped.is_none()
                && names.contains(f.path.rsplit('/').next().unwrap_or_default())
                && !spans.iter().any(|s| s.id.file as usize == *i)
        })
        .take(2)
    {
        let Some(text) = engine.current(i as u32) else {
            continue;
        };
        let text = crate::secrets::redact(&text);
        // Prefer the enclosing test group that actually mentions a requested
        // symbol. These are lexical hints only, even for an exact spelling.
        let targets: FxHashSet<_> = spans.iter().take(BLOCKS).map(|s| g.name(s.id)).collect();
        let mut fallback = Vec::new();
        let mut anchors = Vec::new();
        let mut current = None;
        for (n, line) in text.lines().enumerate() {
            if line.starts_with("class ")
                || line.starts_with("TEST(")
                || line.starts_with("TEST_F(")
            {
                let prefix = line.split(['{', ':']).next().unwrap_or_default().trim();
                current = (prefix.len() <= 120).then(|| format!("{} {prefix}", n + 1));
                if fallback.len() < 3
                    && let Some(hint) = &current
                {
                    fallback.push(hint.clone());
                }
            }
            if current.is_some()
                && line
                    .split(|c: char| c != '_' && !c.is_alphanumeric())
                    .any(|w| targets.contains(w))
                && let Some(hint) = current.take()
            {
                anchors.push(hint);
                if anchors.len() == 8 {
                    break;
                }
            }
        }
        if anchors.is_empty() {
            anchors = fallback;
        }
        if !anchors.is_empty() {
            page.list(
                &format!("possible tests {}:", shown(&f.path)),
                &anchors,
                "\n",
                440,
            );
        }
    }
}

fn compact_spans(
    engine: &Engine,
    merged: &mut Vec<Span>,
    seen: &mut FxHashSet<DefId>,
    page: &mut Page,
) -> Vec<String> {
    let g = engine.graph();
    {
        // Only fold a standalone forward declaration when a matching body
        // is in the same answer. Preserve distinct namespaces and overloads.
        let bodies: FxHashSet<_> = merged
            .iter()
            .filter(|s| s.first < s.last && g.file(s.id.file).lang == Lang::Cpp)
            .map(|s| title(g.file(s.id.file), s.id.def))
            .collect();
        let mut folded = 0;
        let mut checked = 0;
        merged.retain(|s| {
            let f = g.file(s.id.file);
            if checked >= BLOCKS
                || s.first != s.last
                || f.lang != Lang::Cpp
                || !bodies.contains(&title(f, s.id.def))
            {
                return true;
            }
            checked += 1;
            let Some(text) = engine.current(s.id.file) else {
                return true;
            };
            let line = lines_of(&text, s.first, s.last);
            let name = g.name(s.id);
            if line.trim() == format!("class {name};") || line.trim() == format!("struct {name};") {
                folded += 1;
                seen.remove(&s.id);
                return false;
            }
            true
        });
        if folded > 0 {
            page.note(format!("{} folded", count(folded, "forward declaration")));
        }
    }
    let mut alternatives = Vec::new();
    {
        let mut primary = std::collections::HashMap::new();
        merged.retain(|s| {
            let lang = g.file(s.id.file).lang.family();
            if *primary.entry(g.name(s.id)).or_insert(lang) != lang {
                alternatives.push(format!("{}:{}", shown(&g.file(s.id.file).path), s.first));
                seen.remove(&s.id);
                return false;
            }
            true
        });
    }
    alternatives
}
