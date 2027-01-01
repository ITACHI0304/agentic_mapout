//! Source-first answers for edits spanning several definitions.

use crate::Engine;
use crate::facts::{Lang, RefKind};
use crate::find::{lines_of, split_names};
use crate::graph::{Confidence, DefId, Edge};
use crate::impact::is_test;
use crate::links;
use crate::query::{self, Lookup};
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

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Mode {
    Edit,
    Pack,
    Local,
}

pub(crate) fn find_edit(
    engine: &Engine,
    names: &[String],
    needle: Option<&str>,
    limit: usize,
    mode: Mode,
    mut history: Option<(&str, &mut crate::session::Seen)>,
) -> Result<Page> {
    let pack = mode != Mode::Edit;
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
        // A proposed name need not exist yet. Local edit batches must not
        // pay for typo suggestions and a scan of unindexed files per miss.
        let symbols = match query::resolve(engine, &name, mode != Mode::Local) {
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
    if pack {
        rust_bodies(engine, &mut spans);
    }
    // A large Java owner can consume the entire budget before any of the
    // explicitly requested methods. Keep its location and render members.
    if compact {
        let owners: FxHashSet<_> = spans
            .iter()
            .filter_map(|s| {
                let d = g.def(s.id);
                (g.file(s.id.file).lang == Lang::Java && d.kind == crate::facts::Kind::Method)
                    .then_some(DefId {
                        file: s.id.file,
                        def: d.parent?,
                    })
            })
            .collect();
        spans.retain(|s| {
            if owners.contains(&s.id)
                && g.def(s.id).kind == crate::facts::Kind::Class
                && s.last.saturating_sub(s.first) as usize > limit / 20
            {
                let f = g.file(s.id.file);
                if !page.line(&format!(
                    "{}:{}-{}  {} (selected members only)",
                    shown(&f.path),
                    s.first,
                    s.last,
                    title(f, s.id.def)
                )) {
                    page.note("class location omitted".into());
                }
                seen.remove(&s.id);
                return false;
            }
            true
        });
    }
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
    let broad = seen.len() > CONTEXT;
    let alternatives = if compact {
        compact_spans(engine, &mut merged, &mut seen, &mut page)
    } else {
        Vec::new()
    };
    // Resolve and compact whole definitions before subtracting delivered
    // ranges. Never record context hints or a class represented by names only.
    if let Some((session, prior)) = history.as_ref() {
        let mut gaps = Vec::new();
        let mut skipped = 0u64;
        for span in &merged {
            if gaps.len() > BLOCKS {
                break;
            }
            let missing = prior.missing(engine, session, span.id.file, (span.first, span.last));
            skipped += u64::from(span.last.saturating_sub(span.first)) + 1
                - missing
                    .iter()
                    .map(|(a, b)| u64::from(b - a) + 1)
                    .sum::<u64>();
            for (first, last) in missing {
                gaps.push(Span {
                    id: span.id,
                    first,
                    last,
                    priority: span.priority,
                });
            }
        }
        if skipped > 0 {
            page.note(format!("{} already shown", count(skipped as usize, "line")));
        }
        if gaps.is_empty() {
            if let Some(problem) = problems.first() {
                page.note(format!("{} unresolved: {problem}", problems.len()));
            }
            return Ok(page);
        }
        merged = gaps;
    }
    let mut left = merged.len();
    let mut partial = false;
    // Adjacent methods share one validated, redacted source snapshot.
    let mut last_source = None;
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
        if !matches!(&last_source, Some((file, _)) if *file == id.file) {
            let Some(text) = engine.current(id.file) else {
                partial = true;
                page.note("source unavailable".into());
                break;
            };
            let safe = match crate::secrets::redact(&text) {
                std::borrow::Cow::Borrowed(_) => text,
                std::borrow::Cow::Owned(redacted) => redacted,
            };
            last_source = Some((id.file, safe));
        }
        let (_, text) = last_source.as_ref().expect("source loaded above");
        let block = emit(&lines_of(text, span.first, span.last));
        if !page.line(&block) {
            // An oversized test class otherwise consumes the remaining
            // budget with a prefix and hides later tests and imports.
            if compact
                && merged.len() > 1
                && file.lang == Lang::Python
                && g.def(id).kind == crate::facts::Kind::Class
                && (g.name(id).starts_with("Test") || g.name(id).ends_with("Tests"))
            {
                let methods: Vec<_> = g
                    .members(id)
                    .into_iter()
                    .filter(|m| g.name(*m).starts_with("test"))
                    .map(|m| format!("{}:{}", g.name(m), g.def(m).line))
                    .collect();
                if !methods.is_empty() && page.room() >= 128 {
                    let omitted = page.list("test names (body omitted):", &methods, ", ", 1400);
                    if omitted > 0 {
                        page.note(format!("+{omitted} tests"));
                    }
                    continue;
                }
            }
            // Never cut a line mid-token. Redact the entire block before taking a prefix.
            let mut missing = block.lines().count();
            for line in block.lines() {
                if !page.line(line) {
                    break;
                }
                missing -= 1;
            }
            let delivered = block.lines().count() - missing;
            if delivered > 0
                && let Some((session, prior)) = history.as_mut()
            {
                prior.record(
                    engine,
                    session,
                    id.file,
                    (span.first, span.first + delivered as u32 - 1),
                );
            }
            partial = true;
            page.note(format!("{} omitted", count(missing, "line")));
            break;
        }
        if let Some((session, prior)) = history.as_mut() {
            prior.record(engine, session, id.file, (span.first, span.last));
        }
    }

    if left > 0 {
        page.note(format!("{} omitted", count(left, "source block")));
    }
    let hints = history.as_ref().is_some_and(|(_, prior)| prior.braked());
    if hints {
        page.begin_hints();
    }
    if pack && !partial && left == 0 {
        if mode == Mode::Local {
            prefer_related_hints(engine, &mut merged);
        }
        test_anchors(engine, &merged, &mut page);
        cargo_hints(engine, &merged, &mut page);
        if mode == Mode::Local {
            // Never suppress real source via a hint fingerprint. Versioned
            // range keys govern the additional lines just like definitions.
            if let Some((_, prior)) = history.as_mut() {
                prior.filter_hints(&mut page);
            }
            neighbors(
                engine,
                &mut merged,
                &mut page,
                &mut history,
                last_source.as_ref(),
            );
            if hints {
                page.begin_hints();
            }
        }
    }
    if left == 0 && !partial && (broad && pack || mode == Mode::Local) {
        supporting_lines(engine, &merged, &[], &mut page, last_source);
    } else if left == 0 && !partial && seen.len() <= CONTEXT && page.room() >= 64 {
        examples(engine, &merged, &seen, needle, &mut page, pack, last_source);
    } else if needle.is_some() {
        page.note("call search skipped".into());
    }
    if let Some((_, prior)) = history {
        prior.filter_hints(&mut page);
    }
    if !alternatives.is_empty() {
        let omitted = page.list("other definitions:", &alternatives, ", ", 480);
        if omitted > 0 {
            page.note(format!("+{omitted} other locations"));
        }
    }
    if !problems.is_empty() {
        page.note(format!("{} unresolved: {}", problems.len(), problems[0]));
    }
    Ok(page)
}

/// All matching bodies have already been delivered. When one file
/// contains several requested names, avoid spending the remaining hint
/// budget on files that match just one of those same names.
fn prefer_related_hints(engine: &Engine, spans: &mut Vec<Span>) {
    let g = engine.graph();
    let mut by_file = rustc_hash::FxHashMap::<_, FxHashSet<_>>::default();
    for span in spans.iter() {
        by_file
            .entry(span.id.file)
            .or_default()
            .insert(g.name(span.id));
    }
    let together: FxHashSet<_> = by_file
        .values()
        .filter(|set| set.len() > 1)
        .flatten()
        .copied()
        .collect();
    spans.retain(|span| by_file[&span.id.file].len() > 1 || !together.contains(g.name(span.id)));
}

/// Sorted, non-overlapping intervals for a single forward scan of the file.
fn anchor_ranges(engine: &Engine, local: &[&Span], end: u32) -> Vec<(u32, u32)> {
    let facts = engine.graph().file(local[0].id.file);
    let mut ranges = Vec::new();
    if local[0].first <= 10 {
        ranges.push((1, local[0].first.saturating_sub(1)));
    }
    for pair in local.windows(2) {
        if pair[1].first.saturating_sub(pair[0].last) <= 7 {
            ranges.push((pair[0].last + 1, pair[1].first - 1));
        }
    }

    // Leave the next declaration and its doc comment to its owner.
    // Keep module exports, closing delimiters and nearby patch anchors.
    let next_def = facts
        .defs
        .iter()
        .filter(|d| {
            d.start_line > end
                && (d.start_line > end + 1 || d.kind.is_callable() || d.kind.is_type())
        })
        .map(|d| d.start_line)
        .min();
    ranges.push((end + 1, next_def.map_or(end + 4, |n| (n - 1).min(end + 4))));
    // Inline C++ methods often need the enclosing class layout to
    // edit safely. Include short fields from that owner only, never
    // unrelated classes or an already selected source span.

    if facts.lang == Lang::Cpp {
        let owners: FxHashSet<_> = local
            .iter()
            .filter_map(|s| {
                let d = engine.graph().def(s.id);
                d.parent.filter(|_| d.kind.is_callable())
            })
            .collect();
        if !owners.is_empty() {
            for d in facts
                .defs
                .iter()
                .filter(|d| {
                    d.kind == crate::facts::Kind::Field
                        && d.parent.is_some_and(|p| owners.contains(&p))
                        && d.start_line == d.end_line
                        && !local
                            .iter()
                            .any(|s| (s.first..=s.last).contains(&d.start_line))
                })
                .take(8)
            {
                if !ranges
                    .iter()
                    .any(|&(lo, hi)| (lo..=hi).contains(&d.start_line))
                {
                    ranges.push((d.start_line, d.end_line));
                }
            }
            ranges.sort_unstable();
        }
    }
    ranges.retain(|(a, b)| a <= b);
    ranges
}

/// Spend spare room on patch anchors only after every requested body fit.
/// These are real source lines, so later ranges can subtract them too.
fn neighbors(
    engine: &Engine,
    spans: &mut Vec<Span>,
    page: &mut Page,
    history: &mut Option<(&str, &mut crate::session::Seen)>,
    last: Option<&(u32, String)>,
) {
    let mut extra = Vec::new();
    let mut budget = page.room().saturating_sub(420).min(700);
    let mut files = FxHashSet::default();
    for span in spans.iter().filter(|s| files.insert(s.id.file)).take(4) {
        if budget < 40 {
            break;
        }
        let file = span.id.file;
        let raw;
        let safe = if let Some((_, text)) = last.filter(|(id, _)| *id == file) {
            std::borrow::Cow::Borrowed(text.as_str())
        } else if let Some(text) = engine.current(file) {
            raw = text;
            crate::secrets::redact(&raw)
        } else {
            continue;
        };
        let path = shown(&engine.graph().file(file).path);
        let mut local: Vec<_> = spans.iter().filter(|s| s.id.file == file).collect();
        local.sort_by_key(|s| s.first);
        let end = local.last().unwrap().last;
        let ranges = anchor_ranges(engine, &local, end);
        let mut lines = safe.lines().enumerate().peekable();
        for (a, b) in ranges {
            let gaps = match history.as_ref() {
                Some((id, h)) => h.missing(engine, id, file, (a, b)),
                None => vec![(a, b)],
            };
            for (first, hi) in gaps {
                while lines.peek().is_some_and(|(i, _)| *i + 1 < first as usize) {
                    lines.next();
                }
                let block = lines
                    .by_ref()
                    .take((hi - first + 1) as usize)
                    .map(|(_, s)| s)
                    .collect::<Vec<_>>();
                let mut block = block.as_slice();
                if first > end
                    && let Some(i) = block.iter().position(|s| {
                        let s = s.trim_start();
                        s.starts_with("//") || s.starts_with("/*")
                    })
                {
                    block = &block[..i];
                }
                if block.iter().all(|s| s.trim().is_empty()) {
                    continue;
                }
                let last = first + block.len() as u32 - 1;
                let out = emit(&format!("near {path}:{first}-{last}\n{}", block.join("\n")));
                let cost = crate::render::cost(&out) + 1;
                if cost <= budget && page.line(&out) {
                    budget -= cost;
                    if let Some((id, h)) = history.as_mut() {
                        h.record(engine, id, file, (first, last));
                    }
                    extra.push(Span {
                        id: span.id,
                        first,
                        last,
                        priority: span.priority,
                    });
                }
            }
        }
    }
    spans.extend(extra);
}

/// Keep every selected definition, even when its source overlaps a larger block.
fn examples(
    engine: &Engine,
    spans: &[Span],
    selected: &FxHashSet<DefId>,
    needle: Option<&str>,
    page: &mut Page,
    pack: bool,
    last_source: Option<(u32, String)>,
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
        supporting_lines(engine, spans, &tests, page, last_source);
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
fn supporting_lines(
    engine: &Engine,
    spans: &[Span],
    tests: &[Edge],
    page: &mut Page,
    last_source: Option<(u32, String)>,
) {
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
        let raw;
        let text = if let Some((_, safe)) = last_source.as_ref().filter(|(id, _)| *id == file) {
            std::borrow::Cow::Borrowed(safe.as_str())
        } else if let Some(source) = engine.current(file) {
            raw = source;
            crate::secrets::redact(&raw)
        } else {
            page.note("imports unavailable".into());
            continue;
        };
        let lang = g.file(file).lang;
        let mut imports = Vec::new();
        if matches!(lang, Lang::Go | Lang::Java) && page.room() > 128 {
            local_context(engine, file, &text, spans, page);
        }
        let mut go_group = false;
        for (idx, line) in text.lines().take(48).enumerate() {
            let n = idx as u32 + 1;
            let grouped = go_group;
            if lang == Lang::Go {
                if line.trim() == "import (" {
                    go_group = true;
                }
                if line.trim() == ")" {
                    go_group = false;
                }
            }
            if covered(file, n)
                || tests
                    .iter()
                    .any(|e| e.file == file && e.line.abs_diff(n) <= 5)
            {
                continue;
            }
            if (matches!(lang, Lang::Go | Lang::Java) && line.starts_with("package "))
                || (grouped && (line.contains('"') || line.trim() == ")"))
                || (lang == Lang::JavaScript
                    && (line.starts_with("module.exports = ")
                        || matches!(line.trim(), "'use strict';" | "\"use strict\";")))
                || ["from ", "import ", "use ", "#include ", "#!["]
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

/// Include local editing context only after all requested bodies fit. These
/// are lexical matches in the same file, not resolved dependency edges.
fn local_context(engine: &Engine, file: u32, text: &str, spans: &[Span], page: &mut Page) {
    use crate::graph::parent_dir;
    use crate::modules::{ancestors, within};
    let g = engine.graph();
    let f = g.file(file);
    if f.lang == Lang::Go
        && let Some(id) =
            ancestors(parent_dir(&f.path)).find_map(|d| g.file_at(&within(d, "go.mod")))
        && g.file(id).skipped.is_none()
        && let Some(manifest) = engine.current(id)
        && let Some(version) = manifest.lines().find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "go").then(|| words.next()).flatten()
        })
        && version.len() <= 24
        && version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        page.line(&format!("{}: go {version}", shown(&g.file(id).path)));
    }
    let lines: Vec<_> = text.lines().collect();
    let local: Vec<_> = spans.iter().filter(|s| s.id.file == file).collect();
    let covered = |n| local.iter().any(|s| (s.first..=s.last).contains(&n));
    let mut words = FxHashSet::default();
    let mut hints = Vec::new();
    let mut contract = None;
    for span in &local {
        let start = span.first.saturating_sub(1) as usize;
        let Some(body) = lines.get(start..span.last as usize) else {
            continue;
        };
        for line in body {
            words.extend(
                line.split(|c: char| c != '_' && !c.is_alphanumeric())
                    .filter(|w| !w.is_empty()),
            );
        }
        let mut first = start;
        if f.lang == Lang::Go {
            while first > 0 && start - first < 64 && lines[first - 1].trim_start().starts_with("//")
            {
                first -= 1;
            }
        } else if start > 0 && lines[start - 1].trim_end().ends_with("*/") {
            for i in (start.saturating_sub(16)..start).rev() {
                if lines[i].trim_start().starts_with("/**") {
                    first = i;
                    break;
                }
                if !lines[i].trim_start().starts_with('*') {
                    break;
                }
            }
        }
        // Keep a single longer Go contract intact when room remains for
        // helpers, imports and alternate locations. Otherwise sample it.
        if f.lang == Lang::Go
            && local.len() == 1
            && (8..=32).contains(&(start - first))
            && !((first + 1)..=start).any(|n| covered(n as u32))
        {
            let doc = lines[first..start].join("\n");
            let cost = crate::render::cost(&doc);
            if cost <= 1800 && cost + 1450 <= page.room() {
                contract = Some(format!("{}-{} {doc}", first + 1, start));
                continue;
            }
        }
        for (i, line) in lines[first..start].iter().enumerate() {
            let n = first + i + 1;
            if (i < 6 || n == start) && !covered(n as u32) {
                hints.push(format!("{n} {line}"));
            }
        }
    }
    for d in &f.defs {
        if hints.len() >= 28 {
            break;
        }
        if !words.contains(f.str(d.name))
            || covered(d.line)
            || !local.iter().any(|s| g.def(s.id).parent == d.parent)
            || !(d.kind.is_value()
                || f.lang == Lang::Go && (d.kind.is_type() || d.kind.is_callable()))
        {
            continue;
        }
        let end = if d.end_line.saturating_sub(d.start_line) <= 14 {
            d.end_line
        } else {
            d.line
        };
        if let Some(block) = lines.get(d.start_line.saturating_sub(1) as usize..end as usize)
            && !(d.start_line..=end).any(covered)
        {
            hints.push(format!("{} {}", d.start_line, block.join("\n")));
        }
    }
    let mut budget = 1700;
    if let Some(doc) = contract {
        budget += crate::render::cost(&doc);
        hints.insert(0, doc);
    }
    page.list(
        &format!("local context {}:", shown(&f.path)),
        &hints,
        "\n",
        budget,
    );
    if f.lang == Lang::Java && page.room() > 100 {
        let mut names = FxHashSet::default();
        let methods: Vec<_> = f
            .defs
            .iter()
            .filter(|d| {
                d.kind == crate::facts::Kind::Method
                    && !covered(d.line)
                    && local
                        .iter()
                        .any(|s| g.def(s.id).parent == d.parent && d.parent.is_some())
                    && names.insert(d.name)
            })
            .take(17)
            .map(|d| format!("{}:{}", f.str(d.name), d.line))
            .collect();
        if !methods.is_empty() && methods.len() <= 16 {
            page.list(
                &format!("other method names {}:", shown(&f.path)),
                &methods,
                ", ",
                420,
            );
        }
    }
}

/// File-name matches are navigation hints, not verified call edges.
fn test_anchors(engine: &Engine, spans: &[Span], page: &mut Page) {
    use std::path::Path;
    let g = engine.graph();
    let mut names = rustc_hash::FxHashMap::default();
    for span in spans.iter().take(BLOCKS) {
        let file = g.file(span.id.file);
        let Some(stem) = Path::new(&file.path).file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let mut add = |name| {
            names.entry(name).or_insert(span.priority);
        };
        match file.lang {
            Lang::Go => {
                add(format!("{stem}_test.go"));
            }
            Lang::Java => {
                add(format!("Test{stem}.java"));
                add(format!("{stem}Test.java"));
            }
            Lang::C => {
                add(format!("{stem}_test.c"));
                add(format!("test_{stem}.c"));
            }
            Lang::Cpp => {
                for ext in ["cc", "cpp", "cxx", "c++"] {
                    add(format!("{stem}_test.{ext}"));
                }
            }
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => {
                for ext in ["ts", "tsx", "js"] {
                    add(format!("{stem}.test.{ext}"));
                    add(format!("{stem}.spec.{ext}"));
                }
            }
            Lang::Python => {
                add(format!("test_{stem}.py"));
            }
            _ => {}
        }
    }
    if names.is_empty() || page.room() < 64 {
        return;
    }
    // When the budget is tight, spend it on tests for the first
    // requested source instead of whichever filename sorts first.
    let mut candidates: Vec<_> = engine
        .files()
        .iter()
        .enumerate()
        .filter_map(|(i, f)| {
            let priority = names.get(f.path.rsplit('/').next()?)?;
            (f.skipped.is_none() && !spans.iter().any(|s| s.id.file as usize == i))
                .then_some((*priority, i, f))
        })
        .collect();
    candidates.sort_unstable_by_key(|&(priority, i, _)| (priority, i));
    for (_, i, f) in candidates.into_iter().take(2) {
        if page.room() < 64 {
            break;
        }
        let Some(text) = engine.current(i as u32) else {
            continue;
        };
        let text = crate::secrets::redact(&text);
        if matches!(
            f.lang,
            Lang::JavaScript | Lang::TypeScript | Lang::Tsx | Lang::Java | Lang::Go | Lang::C
        ) {
            let hints: Vec<_> = text
                .lines()
                .enumerate()
                .filter(|(_, l)| {
                    l.starts_with("func Test")
                        || l.trim_start().starts_with("public void test")
                        || l.starts_with("public class ")
                        || l.starts_with("void test")
                        || l.starts_with("int test")
                        || (f.lang.family() == Lang::JavaScript && l.starts_with("import "))
                        || l.starts_with("suite(")
                        || l.starts_with("describe(")
                })
                .take(6)
                .map(|(n, l)| format!("{} {l}", n + 1))
                .collect();
            page.list(
                &format!("possible tests {}:", shown(&f.path)),
                &hints,
                "\n",
                440,
            );
            continue;
        }
        // Prefer the enclosing test group that actually mentions a requested
        // symbol. These are lexical hints only, even for an exact spelling.
        let targets: FxHashSet<_> = spans.iter().take(BLOCKS).map(|s| g.name(s.id)).collect();
        let mut fallback = Vec::new();
        let mut anchors = Vec::new();
        let mut fixtures = Vec::new();
        let mut current = None;
        for (n, line) in text.lines().enumerate() {
            if f.lang == Lang::Cpp
                && fixtures.len() < 3
                && line.len() <= 120
                && (line.starts_with("namespace ") && line.ends_with('{')
                    || line.starts_with("class ") && line.contains("testing::Test"))
            {
                fixtures.push(format!("{} {line}", n + 1));
            }
            if line.starts_with("class ")
                || line.starts_with("TEST(")
                || line.starts_with("TEST_F(")
            {
                let prefix = if f.lang == Lang::Cpp {
                    line.trim()
                } else {
                    line.split(['{', ':']).next().unwrap_or_default().trim()
                };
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
            if !fixtures.is_empty() {
                anchors.retain(|a| !fixtures.contains(a));
                fixtures.extend(anchors);
                anchors = fixtures;
            }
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
    // Prefer module-level functions under root src/ for bare JS/TS names.
    // Keep locations for embedded copies and unrelated class members.
    let mut primary_js = FxHashSet::default();
    for s in merged.iter() {
        let f = g.file(s.id.file);
        if f.lang.family() == Lang::JavaScript
            && f.path.starts_with("src/")
            && g.def(s.id).parent.is_none()
            && g.def(s.id).kind == crate::facts::Kind::Function
        {
            primary_js.insert(g.name(s.id));
        }
    }
    // Keep distinct Go packages available by location when a bare name
    // matches a source function and generated copies or compiler fixtures.
    let go_copy = |path: &str| {
        path.starts_with("test/")
            || path
                .split('/')
                .any(|part| matches!(part, "_gen" | "testdata" | "vendor"))
    };
    let go_functions: FxHashSet<_> = merged
        .iter()
        .filter(|s| {
            let f = g.file(s.id.file);
            f.lang == Lang::Go
                && !go_copy(&f.path)
                && g.def(s.id).kind == crate::facts::Kind::Function
        })
        .map(|s| g.name(s.id))
        .collect();
    // C++ TEST macros often have no indexed class. If the bare test
    // name instead resolves to a Java binding, keep its location and
    // reserve the body budget for the matching native test anchors.
    let mut native_tests = FxHashSet::default();
    if merged.iter().any(|s| g.file(s.id.file).lang == Lang::Java) {
        for s in merged
            .iter()
            .filter(|s| g.file(s.id.file).lang == Lang::Cpp)
        {
            let path = std::path::Path::new(&g.file(s.id.file).path);
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let name = g.name(s.id);
            if !stem.eq_ignore_ascii_case(name) {
                continue;
            }
            let test = format!("{stem}_test");
            if engine.files().iter().any(|f| {
                let p = std::path::Path::new(&f.path);
                f.skipped.is_none()
                    && p.file_stem() == Some(test.as_ref())
                    && matches!(
                        p.extension().and_then(|s| s.to_str()),
                        Some("cc" | "cpp" | "cxx" | "c++")
                    )
            }) {
                native_tests.insert(format!("{name}Test"));
            }
        }
    }
    // A field with the same short name as a requested C/C++ type
    // belongs in the location list. For a batch of types, also keep
    // out-of-line constructors by location so test anchors can fit.
    let native_types: FxHashSet<_> = merged
        .iter()
        .filter(|s| {
            matches!(g.file(s.id.file).lang, Lang::C | Lang::Cpp)
                && g.def(s.id).kind.is_type()
                && s.last > s.first
        })
        .map(|s| (g.file(s.id.file).lang, g.name(s.id)))
        .collect();
    let mut alternatives = Vec::new();
    {
        let mut primary = std::collections::HashMap::new();
        merged.retain(|s| {
            let lang = g.file(s.id.file).lang.family();
            let secondary_js = lang == Lang::JavaScript
                && primary_js.contains(g.name(s.id))
                && (g.def(s.id).parent.is_some() || !g.file(s.id.file).path.starts_with("src/"));
            let secondary_go = lang == Lang::Go
                && go_functions.contains(g.name(s.id))
                && go_copy(&g.file(s.id.file).path);
            let def = g.def(s.id);
            let local = def
                .parent
                .is_some_and(|parent| g.file(s.id.file).defs[parent as usize].kind.is_callable());
            let constructor = native_types.len() > 1
                && g.file(s.id.file).lang == Lang::Cpp
                && def.kind.is_callable()
                && def
                    .owner
                    .is_some_and(|owner| g.file(s.id.file).type_name(owner) == g.name(s.id));
            let secondary_native = native_types.contains(&(g.file(s.id.file).lang, g.name(s.id)))
                && (local
                    || constructor
                    || def.kind == crate::facts::Kind::Field
                    || (native_types.len() > 1 && def.kind == crate::facts::Kind::Var));
            if secondary_native
                || (lang == Lang::Java && native_tests.contains(g.name(s.id)))
                || secondary_go
                || secondary_js
                || *primary.entry(g.name(s.id)).or_insert(lang) != lang
            {
                alternatives.push(format!("{}:{}", shown(&g.file(s.id.file).path), s.first));
                seen.remove(&s.id);
                return false;
            }
            true
        });
    }
    alternatives
}

/// Extend small Rust declarations through adjacent impls. A tuple wrapper may
/// delegate to a private sibling, whose own impls are part of the same edit.
fn rust_bodies(engine: &Engine, spans: &mut [Span]) {
    let g = engine.graph();
    // Group only the bounded candidates and hold at most one syntax tree.
    let mut candidates: Vec<_> = spans
        .iter_mut()
        .take(BLOCKS)
        .filter(|s| {
            g.file(s.id.file).lang == Lang::Rust
                && matches!(
                    g.def(s.id).kind,
                    crate::facts::Kind::Struct | crate::facts::Kind::Enum
                )
        })
        .collect();
    candidates.sort_by_key(|s| s.id.file);
    for group in candidates.chunk_by_mut(|a, b| a.id.file == b.id.file) {
        let Some(text) = engine.current(group[0].id.file) else {
            continue;
        };
        let Some(tree) = crate::lang::parse(Lang::Rust, &text, None) else {
            continue;
        };
        for span in group {
            let def = g.def(span.id);
            let mut node = tree.root_node();
            let row = def.line as usize - 1;
            loop {
                let mut cursor = node.walk();
                let Some(child) = node.named_children(&mut cursor).find(|n| {
                    n.start_position().row <= row
                        && (n.end_position().row > row
                            || (n.end_position().row == row && n.end_position().column > 0))
                }) else {
                    break;
                };
                node = child;
                if matches!(node.kind(), "struct_item" | "enum_item") {
                    break;
                }
            }
            let source = |n: tree_sitter::Node<'_>| &text[n.byte_range()];
            let name = g.name(span.id);
            if !matches!(node.kind(), "struct_item" | "enum_item")
                || node.child_by_field_name("name").map(source) != Some(name)
            {
                continue;
            }
            // Include the documentation immediately attached to the type so
            // edits need no second read to recover its contract.
            let mut prev = node.prev_named_sibling();
            while let Some(n) = prev {
                if n.end_position().row + 2 < span.first as usize
                    || def.line as usize > n.start_position().row + 16
                    || !(n.kind() == "attribute_item"
                        || n.kind() == "line_comment" && source(n).starts_with("///"))
                {
                    break;
                }
                span.first = span.first.min(n.start_position().row as u32 + 1);
                prev = n.prev_named_sibling();
            }
            let inner = node
                .child_by_field_name("body")
                .filter(|b| {
                    b.kind() == "ordered_field_declaration_list" && b.named_child_count() == 1
                })
                .and_then(|b| b.named_child(0))
                .map(source);
            let mut wrapper = false;
            while let Some(next) = node.next_named_sibling() {
                if next.has_error() || next.end_position().row + 1 > def.line as usize + 140 {
                    break;
                }
                node = next;
                match node.kind() {
                    "attribute_item" | "line_comment" | "block_comment" => continue,
                    "struct_item"
                        if inner.is_some()
                            && node.child_by_field_name("name").map(source) == inner =>
                    {
                        wrapper = true;
                        continue;
                    }
                    "impl_item" => {
                        let Some(mut ty) = node.child_by_field_name("type") else {
                            break;
                        };
                        if ty.kind() == "generic_type" {
                            ty = ty.child_by_field_name("type").unwrap_or(ty);
                        }
                        if source(ty) != name && !(wrapper && Some(source(ty)) == inner) {
                            break;
                        }
                        if !wrapper || source(ty) == name {
                            span.last = span.last.max(node.end_position().row as u32 + 1);
                        }
                    }
                    _ => break,
                }
            }
        }
    }
}

/// Crate-local test context. Never follow paths or print dependency values
/// from the manifest. All paths shown must already be in the project index.
fn cargo_hints(engine: &Engine, spans: &[Span], page: &mut Page) {
    use crate::graph::parent_dir;
    use crate::modules::{ancestors, within};
    let g = engine.graph();
    let mut visited = FxHashSet::default();
    for span in spans {
        let f = g.file(span.id.file);
        if f.lang != Lang::Rust || page.room() < 96 {
            continue;
        }
        let Some((dir, manifest)) = ancestors(parent_dir(&f.path))
            .find_map(|dir| g.file_at(&within(dir, "Cargo.toml")).map(|id| (dir, id)))
        else {
            continue;
        };
        if g.file(manifest).skipped.is_some() || !visited.insert(manifest) {
            continue;
        }
        if visited.len() > 2 {
            break;
        }
        let Some(text) = engine.current(manifest) else {
            continue;
        };
        let Ok(doc) = toml_edit::Document::parse(text.as_str()) else {
            continue;
        };
        let mut hints = Vec::new();
        for key in ["dependencies", "dev-dependencies"] {
            if let Some(table) = doc.get(key).and_then(|t| t.as_table_like()) {
                let names: Vec<_> = table
                    .iter()
                    .map(|(name, _)| name)
                    .filter(|n| {
                        n.len() <= 64
                            && n.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    })
                    .take(6)
                    .collect();
                if !names.is_empty() {
                    hints.push(format!(
                        "{key}: {}",
                        crate::secrets::redact(&names.join(", "))
                    ));
                }
            }
        }
        if let Some(auto) = doc
            .get("package")
            .and_then(|p| p.get("autotests"))
            .and_then(|v| v.as_bool())
        {
            hints.push(format!("autotests={auto}"));
        }
        if let Some(tests) = doc.get("test").and_then(|t| t.as_array_of_tables()) {
            for test in tests.iter().take(3) {
                if let Some(path) = test
                    .get("path")
                    .and_then(|v| v.as_str())
                    .and_then(|v| g.file_at(&within(dir, v)))
                {
                    let file = g.file(path);
                    let modules: Vec<_> = file
                        .defs
                        .iter()
                        .filter(|d| d.kind == crate::facts::Kind::Module && d.parent.is_none())
                        .map(|d| file.str(d.name))
                        .take(5)
                        .collect();
                    let mut hint = format!("test {}", shown(&file.path));
                    if !modules.is_empty() {
                        hint.push_str(&format!(
                            " (modules: {})",
                            crate::secrets::redact(&modules.join(", "))
                        ));
                    }
                    hints.push(hint);
                }
            }
        }
        let base = within(dir, "src/");
        // Use the existing index rather than opening neighboring sources.
        for src in engine
            .files()
            .iter()
            .filter(|src| {
                src.lang == Lang::Rust
                    && src.path.starts_with(&base)
                    && !src.path[base.len()..].contains('/')
            })
            .take(16)
        {
            if let Some(d) = src
                .defs
                .iter()
                .find(|d| d.kind == crate::facts::Kind::Module && src.str(d.name) == "tests")
            {
                hints.push(format!("mod tests {}:{}", shown(&src.path), d.line));
                break;
            }
        }
        if !hints.is_empty() {
            page.list(
                &format!("sample {}:", shown(&g.file(manifest).path)),
                &hints,
                " | ",
                420,
            );
        }
    }
}
