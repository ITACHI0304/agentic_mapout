//! Source-first answers for edits spanning several definitions.

use crate::Engine;
use crate::facts::RefKind;
use crate::find::{lines_of, split_names};
use crate::graph::{Confidence, DefId, Graph};
use crate::impact::is_test;
use crate::links;
use crate::query::{Lookup, look_up};
use crate::render::{Page, count, distance, emit, order, shown, title};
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

pub(crate) fn find_edit(engine: &Engine, names: &[String], limit: usize) -> Result<String> {
    let g = engine.graph();
    let mut page = Page::new(limit);
    let mut seen = FxHashSet::default();
    let mut matches = Vec::new();
    let mut problems = Vec::new();
    let names = split_names(engine, names);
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
            && prev.last >= span.first
        {
            prev.last = prev.last.max(span.last);
            prev.priority = prev.priority.min(span.priority);
        } else {
            merged.push(span);
        }
    }
    merged.sort_by_key(|s| s.priority);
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
        let block = emit(&lines_of(&text, span.first, span.last));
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
    } else if !partial && seen.len() <= CONTEXT && page.room() >= 64 {
        examples(g, &merged, &mut page);
    }
    if !problems.is_empty() {
        page.note(format!("{} unresolved: {}", problems.len(), problems[0]));
    }
    Ok(page.finish())
}

/// One location per file, favouring files with repeated calls.
fn examples(g: &Graph, spans: &[Span], page: &mut Page) {
    let mut seen = FxHashSet::default();
    let mut symbols = Vec::new();
    for span in spans {
        if !seen.contains(&span.id) {
            let symbol = g.same_symbol(span.id);
            seen.extend(symbol.iter().copied());
            symbols.push(symbol);
        }
    }
    let mut edges: Vec<_> = links::uses(g, &symbols)
        .into_iter()
        .flatten()
        .filter(|edge| {
            edge.confidence == Confidence::Exact
                && edge.kind == RefKind::Call
                && !spans
                    .iter()
                    .any(|s| s.id.file == edge.file && (s.first..=s.last).contains(&edge.line))
        })
        .collect();
    order(g, &mut edges, Some(spans[0].id.file));
    // Within tests, prefer files whose basename mentions the requested symbol.
    edges.sort_by_key(|e| {
        let name = g.file(e.file).path.rsplit('/').next().unwrap_or_default();
        is_test(g, e) && !spans.iter().any(|s| name.contains(g.name(s.id)))
    });
    for (test, label) in [(true, "sample tests:"), (false, "sample calls:")] {
        let mut files = FxHashSet::default();
        let places: Vec<_> = edges
            .iter()
            .filter(|e| is_test(g, e) == test && files.insert(e.file))
            .take(2)
            .map(|e| format!("{}:{}", shown(&g.file(e.file).path), e.line))
            .collect();
        page.list(label, &places, ", ", page.room().min(240));
    }
}
