use crate::spelling::Kind;
use crate::{Dictionary, Parser, Token};
use inkflow_lexicon::Constraint;
use inkflow_project_data::schemes::Source;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Lexeme {
    pub(crate) phonetic: Option<Kind>,
    pub convert: bool,
    pub learnable: bool,
    pub span: Range<usize>,
    pub text: String,
    pub reading: String,
    pub source: String,
    pub weight: f64,
    pub boundaries: Vec<usize>,
}
#[derive(Clone, Debug)]
pub struct Candidate {
    pub parts: Vec<Part>,
    pub end: usize,
    pub text: String,
    pub reading: String,
    pub source: String,
    pub score: f64,
    pub boundaries: Vec<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Part {
    pub(crate) phonetic: Option<Kind>,
    pub convert: bool,
    pub learnable: bool,
    pub span: Range<usize>,
    pub source: String,
    pub reading: String,
    pub text: String,
}
fn part(w: &Lexeme) -> Part {
    Part {
        phonetic: w.phonetic,
        learnable: w.learnable,
        convert: w.convert,
        span: w.span.clone(),
        source: w.source.clone(),
        reading: w.reading.clone(),
        text: w.text.clone(),
    }
}
pub trait Scorer {
    fn score(&self, word: &Lexeme) -> f64;
    fn sort(&self, words: &mut [Lexeme]) {
        words.sort_by(|a, b| self.score(b).total_cmp(&self.score(a)));
    }
}
pub struct Length;
impl Scorer for Length {
    fn score(&self, w: &Lexeme) -> f64 {
        w.weight + w.text.chars().count() as f64 * 4.0
    }
}
pub struct Frequency;
impl Scorer for Frequency {
    fn score(&self, w: &Lexeme) -> f64 {
        w.weight
    }
}
#[derive(Clone, Copy)]
pub enum Spacing {
    Auto,
    Never,
    Always,
}
impl Spacing {
    fn between(self, a: &str, b: &str) -> bool {
        match self {
            Self::Never => false,
            Self::Always => true,
            Self::Auto => {
                a.ends_with(|c: char| c.is_ascii_alphanumeric())
                    != b.starts_with(|c: char| c.is_ascii_alphanumeric())
            }
        }
    }
}
#[path = "sentence.rs"]
mod sentence;

pub(crate) struct Options<'a> {
    pub beam: usize,
    pub nbest: usize,
    pub model: Option<&'a crate::resources::Ngram>,
    pub trigram: Option<&'a crate::resources::Ngram>,
    pub trigram_scale: f64,
    pub reserve: usize,
    pub recall: usize,
    pub prune_gap: Option<f64>,
    pub before: &'a str,
    pub scale: f64,
    pub bonus: bool,
    pub context: Option<&'a crate::context::Pairs>,
    pub char_weight: f64,
    pub exact_bias: f64,
    pub word_bias: f64,
    pub previous: &'a str,
    pub transitions: &'a [(usize, usize, f64)],
}

impl Options<'_> {
    // In a sparse corpus a missing pair need not be better than an observed
    // negative pair. Curated author tables can still explicitly penalize it.
    #[inline]
    fn gain(&self, before: &str, previous: &str, text: &str) -> f64 {
        let mut gain = 0.;
        if let Some(table) = self.trigram
            && !before.is_empty()
            && !previous.is_empty()
        {
            gain = self.trigram_scale * table.score(Some(before), previous, text);
        }
        let Some(model) = self.model else {
            return gain;
        };
        if self.bonus && previous.is_empty() {
            return gain;
        }
        let v = model.score(None, previous, text);
        gain + self.scale * if self.bonus { v.max(0.) } else { v }
    }
}

fn restore(edges: &[&Lexeme], score: f64, spacing: Spacing) -> Candidate {
    let first = edges[0];
    let mut row = Candidate {
        parts: vec![part(first)],
        end: first.span.end,
        text: first.text.clone(),
        reading: first.reading.clone(),
        source: first.source.clone(),
        score,
        boundaries: first.boundaries.clone(),
    };
    for &edge in &edges[1..] {
        if spacing.between(&row.text, &edge.text) {
            row.text.push(' ');
        }
        row.text.push_str(&edge.text);
        row.reading.push(' ');
        row.reading.push_str(&edge.reading);
        row.parts.push(part(edge));
        row.boundaries.extend_from_slice(&edge.boundaries);
        row.end = edge.span.end;
        row.source = "sentence".into();
    }
    row
}

#[derive(Hash, PartialEq, Eq)]
enum Unit {
    Exact(String),
    Set(std::sync::Arc<[String]>),
}
type Matches = Vec<(String, String, f64)>;

#[derive(Default)]
pub struct Decoder {
    pub(crate) graph: std::sync::Arc<Vec<Vec<Lexeme>>>,
    truncated: bool,
    recall: usize,

    // This cache contains static lookups only. Never insert personal or plugin data.
    cache: HashMap<String, (bool, Matches)>,
    constrained: HashMap<Vec<Unit>, Matches>,
}
impl Decoder {
    pub(crate) fn expose(&self, input: &mut serde_json::Value, offset: usize) {
        use serde_json::json;
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        input["graph_status"] = json!("unavailable");
        // Keep the native graph intact even when the event cannot carry it.
        let mut remaining =
            65536usize.saturating_sub(serde_json::to_vec(input).map_or(65536, |b| b.len()) + 128);
        let mut edges = Vec::new();
        for (id, e) in self.graph.iter().flatten().enumerate() {
            let edge = json!({"id":id,"start":e.span.start+offset,"end":e.span.end+offset,
                "source":e.source,"text":e.text,"reading":e.reading,"weight":e.weight,
                "boundaries":e.boundaries.iter().map(|b| b+offset).collect::<Vec<_>>(),
                "match":e.phonetic.map(|k|format!("{k:?}").to_ascii_lowercase())});
            let size = serde_json::to_vec(&edge).map_or(65536, |b| b.len() + 1);
            if size > remaining {
                return;
            }
            remaining -= size;
            edges.push(edge);
        }
        input["graph"] = serde_json::Value::Array(edges);
        input["graph_status"] = json!(if self.truncated { "truncated" } else { "ok" });
        input["graph_id"] = json!(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    }

    fn selected_paths(
        frozen: &[Vec<Lexeme>],
        paths: &[Vec<usize>],
        spacing: Spacing,
    ) -> Option<Vec<Candidate>> {
        let graph: Vec<_> = frozen.iter().flatten().collect();
        paths
            .iter()
            .map(|ids| {
                let mut end = 0;
                let mut edges = Vec::with_capacity(ids.len());
                for &id in ids {
                    let edge = *graph.get(id)?;
                    if edge.span.start != end {
                        return None;
                    }
                    end = edge.span.end;
                    edges.push(edge);
                }
                (!edges.is_empty()).then(|| restore(&edges, 0., spacing))
            })
            .collect()
    }
    fn entries(&mut self, d: &Dictionary, key: &str) -> &(bool, Vec<(String, String, f64)>) {
        if self.cache.len() > 8192 {
            self.cache.clear()
        }
        self.cache.entry(key.to_owned()).or_insert_with(|| {
            let mut entries = Vec::new();
            let mut collect = |e: crate::dictionary::Entry<'_>| {
                entries.push((e.word.into(), e.reading.into(), e.frequency));
            };
            let more = d.lookup(key, &mut collect);
            entries.sort_by(|a, b| b.2.total_cmp(&a.2));
            (more, entries)
        })
    }
    pub(crate) fn decode(
        &mut self,
        raw: &str,
        parsers: &[Box<dyn Parser>],
        output: Option<&crate::module::Output>,
        offset: usize,
        sources: &[crate::composition::algorithms::Lookup],
        entries: &[std::sync::Arc<crate::config::Entries>],
        extra: &[Lexeme],
        opts: Option<&Options<'_>>,
        scorer: &dyn Scorer,
        expose: bool,
        spacing: Spacing,
    ) -> Vec<Candidate> {
        if let Some(out) = output
            && let Some(graph) = out.frozen.as_ref()
        {
            if let Some(paths) = &out.paths {
                return Self::selected_paths(graph, paths, spacing).unwrap_or_default();
            }
            return Self::rank(graph, raw, opts, scorer, spacing);
        }
        self.truncated = false;
        self.recall = opts.map_or(16, |o| o.recall);
        if expose {
            self.graph = Default::default();
        }
        if raw.is_empty() || raw.len() > 512 {
            return vec![];
        }
        let mut edges = vec![Vec::new(); raw.len() + 1];
        for w in extra {
            if w.span.start < w.span.end
                && raw.get(w.span.clone()).is_some()
                && w.weight.is_finite()
                && !w.text.is_empty()
            {
                edges[w.span.start].push(w.clone())
            }
        }
        {
            let mut tokens = vec![Vec::new(); raw.len() + 1];
            let script = output.and_then(|o| o.tokens.as_ref());
            let augment = output.and_then(|o| o.token_mode.as_deref()) == Some("augment");
            for (i, _) in raw.char_indices() {
                if let Some(units) = script {
                    // augment keeps the native parse and adds the script's units;
                    // replace (default) uses only the script, so no native abbrev leaks.
                    if augment {
                        for parser in parsers {
                            parser.tokens(raw, i, &mut tokens[i]);
                        }
                    }
                    tokens[i].extend(units.iter().filter(|t| t.start == offset + i).map(|t| {
                        Token {
                            end: t.end - offset,
                            reading: t.reading.clone(),
                            cost: t.cost,
                            kind: Kind::Exact,
                            alternatives: None,
                        }
                    }));
                } else {
                    for parser in parsers {
                        parser.tokens(raw, i, &mut tokens[i]);
                    }
                }
                tokens[i]
                    .retain(|t| t.end > i && raw.is_char_boundary(t.end) && t.cost.is_finite());
            }
            if script.is_none() || augment {
                for parser in parsers {
                    parser.correct(raw, &mut tokens);
                }
            }
            if entries.iter().any(|map| !map.is_empty()) {
                // Personal pronunciation packs ride the same syllable lattice. Only
                // complete, equivalent and legal-abbreviation paths are opened; no
                // automatic correction is applied to private entries.
                for (i, _) in raw.char_indices() {
                    let mut queue = vec![(i, String::new(), Vec::new())];
                    let mut budget = 256;
                    while let Some((start, key, points)) = queue.pop() {
                        for t in &tokens[start] {
                            if !matches!(t.kind, Kind::Exact | Kind::Alias | Kind::Abbreviation) {
                                continue;
                            }
                            let readings: &[String] = match &t.alternatives {
                                Some(alts) => alts,
                                None => std::slice::from_ref(&t.reading),
                            };
                            for reading in readings {
                                if budget == 0 {
                                    break;
                                }
                                budget -= 1;
                                let next = format!("{key}{reading}");
                                let mut stops = points.clone();
                                stops.push(t.end);
                                let mut deeper = false;
                                for map in entries {
                                    if let Some(items) = map.get(&next) {
                                        for (word, source) in items
                                            .iter()
                                            .filter(|(_, s)| s == "pack")
                                            .take(if i == 0 { usize::MAX } else { self.recall })
                                        {
                                            edges[i].push(Lexeme {
                                                phonetic: None,
                                                convert: true,
                                                learnable: false,
                                                span: i..t.end,
                                                text: word.clone(),
                                                reading: next.clone(),
                                                source: source.clone(),
                                                weight: if i == 0 && t.end == raw.len() {
                                                    100.0
                                                } else {
                                                    -14.0
                                                },
                                                boundaries: stops.clone(),
                                            });
                                        }
                                    }
                                    deeper |= map
                                        .range(next.clone()..)
                                        .next()
                                        .is_some_and(|(k, _)| k.starts_with(&next));
                                }
                                if deeper && t.end < raw.len() {
                                    queue.push((t.end, next, stops))
                                }
                            }
                        }
                    }
                }
            }
            let repairs = if script.is_none() || augment { parsers } else { &[] };
            for source in sources {
                source(self, raw, &tokens, &mut edges, repairs)
            }
        }
        let mut remaining = 16384usize;
        let mut reachable = vec![false; edges.len()];
        reachable[0] = true;
        // Only identical matches are redundant. Preserve the semantics of
        // different readings, alignments, sources and correction types.
        for (i, list) in edges.iter_mut().enumerate() {
            if !reachable[i] {
                list.clear();
                continue;
            }
            if let Some(out) = output {
                for edge in list.iter_mut() {
                    if let Some(w) = out.weights.get(&edge.text) {
                        edge.weight += w;
                    }
                }
            }
            scorer.sort(list);
            if opts.is_some() {
                list.dedup_by(|a, b| {
                    a.text == b.text
                        && a.span == b.span
                        && a.reading == b.reading
                        && a.phonetic == b.phonetic
                        && a.source == b.source
                        && a.boundaries == b.boundaries
                        && a.convert == b.convert
                        && a.learnable == b.learnable
                });
            }
            if i > 0 && list.len() > self.recall {
                let mut counts = HashMap::new();
                list.retain(|w| {
                    let n = counts.entry((w.span.end, w.phonetic)).or_insert(0);
                    *n += 1;
                    self.truncated |= *n > self.recall;
                    *n <= self.recall
                });
            }
            if opts.is_some() {
                // Leave a share of the graph budget for every remaining byte.
                let allowance = remaining.saturating_sub((raw.len() - i).saturating_sub(1) * 8);
                if list.len() > allowance {
                    self.truncated = true;
                    let mut ends = std::collections::HashSet::new();
                    let mut primary = Vec::new();
                    let mut other = Vec::new();
                    for edge in list.drain(..) {
                        if ends.insert(edge.span.end) {
                            primary.push(edge);
                        } else {
                            other.push(edge);
                        }
                    }
                    list.extend(primary.into_iter().chain(other).take(allowance));
                }
                remaining -= list.len();
            }
            for e in list {
                reachable[e.span.end] = true;
            }
        }
        let rows = Self::rank(&edges, raw, opts, scorer, spacing);
        if expose {
            self.graph = std::sync::Arc::new(edges);
        }
        rows
    }
    fn rank(
        edges: &[Vec<Lexeme>],
        raw: &str,
        opts: Option<&Options<'_>>,
        scorer: &dyn Scorer,
        spacing: Spacing,
    ) -> Vec<Candidate> {
        let mut rows: Vec<_> = edges
            .first()
            .into_iter()
            .flatten()
            .map(|w| {
                let mut score = scorer.score(w);
                if let Some(o) = opts {
                    score += o.gain(o.before, o.previous, &w.text);
                    if let Some(table) = o.context && w.phonetic.is_some() && w.source != "abbreviation" {
                        score += o.char_weight * table.boundary(o.previous, &w.text);
                    }
                }
                restore(&[w], score, spacing)
            })
            .collect();
        if let Some(o) = opts {
            rows.extend(sentence::solve(edges, scorer, spacing, o));
        }
        // A declared typo may itself be valid input. Offer the correction
        // behind a legal path covering the same raw span.
        // Do not treat a speculative series of abbreviations as an exact
        // spelling. Those interpretations compete by their declared cost.
        let certain = |row: &Candidate| {
            row.parts
                .iter()
                .all(|p| matches!(p.phonetic, None | Some(Kind::Exact | Kind::Alias)))
        };
        let protect = rows.iter().any(|r| r.end == raw.len() && certain(r));
        let corrected = |row: &Candidate| {
            protect
                && row.end == raw.len()
                && row
                    .parts
                    .iter()
                    .any(|p| p.phonetic == Some(Kind::Correction))
        };
        rows.sort_by(|a, b| {
            b.end
                .cmp(&a.end)
                .then_with(|| corrected(a).cmp(&corrected(b)))
                .then_with(|| b.score.total_cmp(&a.score))
        });
        rows
    }
    pub(crate) fn latin(dict: &Dictionary, raw: &str, edges: &mut [Vec<Lexeme>], source: Source) {
        let (name, min) = if source == Source::English {
            ("english", 3)
        } else {
            ("terms", 2)
        };
        let lower = raw.to_ascii_lowercase();
        for (i, _) in raw.char_indices() {
            let tail = &raw[i..];
            let count = tail
                .bytes()
                .take_while(u8::is_ascii_alphabetic)
                .take(24)
                .count();
            let start = edges[i].len();
            // A missing prefix also rules out every longer mixed-input key.
            for n in min..=count {
                let key = &lower[i..i + n];
                let Some((matched, word)) = dict.first_with_prefix(name, key) else {
                    break;
                };
                if matched != key {
                    continue;
                }
                let s = &tail[..n];
                if source == Source::English {
                    edges[i].push(Lexeme {
                        phonetic: None,
                        convert: false,
                        learnable: false,
                        span: i..i + n,
                        text: if s != key { s.into() } else { word.into() },
                        reading: s.into(),
                        weight: if s != key { -13.0 } else { -32.0 },
                        source: "english".into(),
                        boundaries: vec![i + n],
                    });
                } else {
                    let term = word;
                    if term != s && s.len() <= 3 && (i == 0 || i + n != raw.len()) {
                        continue;
                    }
                    edges[i].push(Lexeme {
                        phonetic: None,
                        convert: false,
                        learnable: false,
                        span: i..i + n,
                        text: term.into(),
                        reading: s.into(),
                        weight: if term == s { -9.0 } else { -20.0 },
                        source: "term".into(),
                        boundaries: vec![i + n],
                    });
                }
            }
            // Preserve longest-first ordering for ties in later scoring.
            edges[i][start..].reverse();
        }
    }
    /// A token that resolves to one exact/equivalent reading with no ambiguity.
    fn simple(t: &Token) -> bool {
        t.alternatives.is_none() && matches!(t.kind, Kind::Exact | Kind::Alias)
    }
    pub(crate) fn words(
        &mut self,
        d: &Dictionary,
        raw: &str,
        tokens: &[Vec<Token>],
        edges: &mut [Vec<Lexeme>],
        repairs: &[Box<dyn Parser>],
    ) {
        let has_extended = tokens.iter().flatten().any(|t| !Self::simple(t));

        // Give competing syllable splits a lookup at the same depth before
        // spending the remaining per-start budget on longer dictionary keys.
        let mut fuel = 16384;
        for (i, _) in raw.char_indices() {
            let mut queue = VecDeque::from([(i, String::new(), 0., Vec::new())]);
            let mut quota = 128.min(fuel / (raw.len() - i));
            while let Some((start, prefix, cost, points)) = queue.pop_front() {
                for t in &tokens[start] {
                    if !Self::simple(t) {
                        continue;
                    }

                    if quota == 0 {
                        self.truncated = true;
                        break;
                    }
                    fuel -= 1;
                    quota -= 1;
                    let key = if prefix.is_empty() {
                        t.reading.clone()
                    } else {
                        format!("{prefix} {}", t.reading)
                    };
                    let loss = cost + t.cost;
                    let mut boundaries = points.clone();
                    boundaries.push(t.end);
                    let limit = if i == 0 { usize::MAX } else { self.recall };
                    let (more, items) = self.entries(d, &key);
                    let cut = items.len() > limit;
                    for (word, reading, base) in items.iter().take(limit) {
                        edges[i].push(Lexeme {
                            phonetic: Some(Kind::Exact),
                            convert: true,
                            learnable: true,
                            span: i..t.end,
                            text: word.clone(),
                            reading: reading.clone(),
                            source: "pinyin".into(),
                            boundaries: boundaries.clone(),
                            weight: base - loss,
                        });
                    }
                    let more = *more;
                    self.truncated |= cut;
                    if more && t.end < raw.len() {
                        queue.push_back((t.end, key, loss, boundaries))
                    }
                }
            }
        }
        // Only a failing literal spelling can trigger an atomic dictionary
        // repair. Never mix a repaired prefix with an unrelated continuation.
        if !repairs.is_empty() && (4..=24).contains(&raw.len()) {
            let mut literal = [false; 25];
            literal[0] = true;
            for (i, list) in tokens.iter().enumerate().take(raw.len()) {
                if literal[i] {
                    for t in list {
                        if matches!(t.kind, Kind::Exact | Kind::Alias | Kind::Fuzzy) {
                            literal[t.end] = true;
                        }
                    }
                }
            }
            if !literal[raw.len()] {
                let mut seen = std::collections::HashSet::new();
                for parser in repairs {
                    parser.word_repairs(raw, &mut |key, boundaries, cost| {
                        if seen.len() >= 32 || !seen.insert(key.to_owned()) {
                            return;
                        }
                        for (word, reading, base) in self.entries(d, key).1.iter().take(8) {
                            edges[0].push(Lexeme {
                                phonetic: Some(Kind::Correction),
                                convert: true,
                                learnable: true,
                                span: 0..raw.len(),
                                text: word.clone(),
                                reading: reading.clone(),
                                source: "pinyin".into(),
                                weight: base - cost,
                                boundaries: boundaries.to_vec(),
                            });
                        }
                    });
                }
            }
        }
        if has_extended {
            self.mixed(d, raw, tokens, edges);
        }
    }
    /// A path with one initial per position can use the sorted postings even
    /// if some positions are complete spellings. Verify every unit, including
    /// exact one-letter readings. Never materialize the product of allowed sets.
    fn constrained<'a>(&'a mut self, d: &Dictionary, path: &[&Token]) -> &'a Matches {
        if path.iter().all(|u| u.alternatives.is_none()) {
            let key = path
                .iter()
                .map(|u| u.reading.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            return &self.entries(d, &key).1;
        }
        if self.constrained.len() >= 1024 {
            self.constrained.clear();
        }
        let key = path
            .iter()
            .map(|t| match &t.alternatives {
                Some(a) => Unit::Set(a.clone()),
                None => Unit::Exact(t.reading.clone()),
            })
            .collect::<Vec<_>>();
        let recall = self.recall;
        self.constrained.entry(key).or_insert_with(|| {
            let initials = path
                .iter()
                .map(|t| {
                    let Some(set) = &t.alternatives else {
                        return t.reading.chars().next();
                    };
                    let first = set.first()?.chars().next()?;
                    set.iter().all(|s| s.starts_with(first)).then_some(first)
                })
                .collect::<Option<String>>();
            let mut rows = vec![];
            if let Some(bucket) = initials {
                let check = |k: &str| {
                    let mut units = k.split(' ');
                    path.iter().all(|t| {
                        units.next().is_some_and(|u| match &t.alternatives {
                            None => u == t.reading,
                            Some(a) => a.binary_search_by(|x| x.as_str().cmp(u)).is_ok(),
                        })
                    }) && units.next().is_none()
                };
                let mut skip = 0;
                while skip < 2048 && (skip == 0 || rows.len() < recall) {
                    let (scanned, done) =
                        d.initials_scan(&bucket, skip, 64, check, |k, w, base| {
                            if rows.len() < 64 {
                                rows.push((w.to_owned(), k.to_owned(), base))
                            }
                        });
                    if done || scanned == 0 {
                        break;
                    }
                    skip += scanned;
                }
            } else {
                // A grouped layout (or any user-defined set spanning initials)
                // advances only along real children of the spelling prefix.
                let mut prefixes = vec![String::new()];
                let mut budget = 256;
                for (j, t) in path.iter().enumerate() {
                    let mut next = Vec::new();
                    let final_unit = j + 1 == path.len();
                    let alts: Vec<_> = t
                        .alternatives
                        .iter()
                        .flat_map(|v| v.iter().map(String::as_str))
                        .collect();
                    let unit = if alts.is_empty() {
                        Constraint::Exact(&t.reading)
                    } else {
                        Constraint::Set(&alts)
                    };
                    for prefix in prefixes {
                        let mut cursor = 0;
                        while budget > 0 {
                            let step =
                                d.step(&prefix, unit, 32, if final_unit { 64 } else { 0 }, cursor);
                            budget -= 1;
                            for hit in step.hits {
                                if final_unit {
                                    for (word, base) in hit.entries {
                                        rows.push((word, hit.reading.clone(), base));
                                    }
                                } else if hit.more && next.len() < 256 {
                                    next.push(hit.reading)
                                }
                            }
                            if step.exhausted || step.cursor <= cursor {
                                break;
                            }
                            cursor = step.cursor;
                        }
                    }
                    prefixes = next;
                    if prefixes.is_empty() {
                        break;
                    }
                }
                rows.sort_by(|a, b| b.2.total_cmp(&a.2));
                rows.truncate(64);
            }
            rows
        })
    }

    fn mixed(
        &mut self,
        d: &Dictionary,
        raw: &str,
        tokens: &[Vec<Token>],
        edges: &mut [Vec<Lexeme>],
    ) {
        // Reserve the exact traversal above. Find low-cost ways to cover the
        // remaining input before spending a bounded budget on weaker spans.
        let n = raw.len();
        let penalty = |t: &Token| match t.kind {
            Kind::Exact | Kind::Alias | Kind::Fuzzy => 0usize,
            Kind::Abbreviation | Kind::Completion => 1,
            Kind::Correction => 2,
        };
        let mut tail = vec![0; n + 1];
        for (i, c) in raw.char_indices().rev() {
            tail[i] = tokens[i]
                .iter()
                .map(|t| penalty(t) + tail[t.end])
                .min()
                .unwrap_or(8 + tail[i + c.len_utf8()]);
        }
        let mut reachable = vec![false; n + 1];
        reachable[0] = true;
        let mut live = vec![Vec::new(); n + 1];
        let mut weak = false;
        for (i, c) in raw.char_indices() {
            if !reachable[i] {
                continue;
            }
            for t in &tokens[i] {
                let extra = penalty(t) + tail[t.end] - tail[i];
                let short = t.kind == Kind::Abbreviation
                    && tokens[i].iter().any(|u| {
                        u.kind == Kind::Abbreviation
                            && u.end > t.end
                            && penalty(u) + tail[u.end] == tail[i]
                    });
                if extra > 0
                    && !(short && extra == 1)
                    && t.kind != Kind::Fuzzy
                    && !(t.kind == Kind::Correction && t.end == n)
                {
                    continue;
                }
                if t.kind == Kind::Completion
                    && live[i].iter().any(|u: &&Token| {
                        u.kind == Kind::Abbreviation
                            && u.end == t.end
                            && t.alternatives.as_ref().is_some_and(|a| {
                                a.iter().all(|r| {
                                    u.alternatives
                                        .as_ref()
                                        .map_or(u.reading == *r, |b| b.binary_search(r).is_ok())
                                })
                            })
                    })
                {
                    continue;
                }
                reachable[t.end] = true;
                live[i].push(t);
                weak |= !Self::simple(t);
            }
            if live[i].is_empty() {
                reachable[i + c.len_utf8()] = true;
            }
        }
        if !weak {
            return;
        }
        for (i, _) in raw.char_indices() {
            if live[i].is_empty() {
                continue;
            }
            let mut queue = VecDeque::from([(i, Vec::<&Token>::new(), 0., false, true)]);
            let mut quota = if i == 0 { 96 } else { 32 };
            while let Some((start, path, cost, extended, pure)) = queue.pop_front() {
                if quota == 0 {
                    self.truncated = true;
                    break;
                }
                for &t in &live[start] {
                    if quota == 0 {
                        self.truncated = true;
                        break;
                    }
                    quota -= 1;
                    let mut units = path.clone();
                    units.push(t);
                    let loss = cost + t.cost;
                    let pure = pure && t.kind == Kind::Abbreviation;
                    let extended = extended || !Self::simple(t);
                    if !extended {
                        if t.end == n {
                            continue;
                        }
                        let key = units
                            .iter()
                            .map(|u| u.reading.as_str())
                            .collect::<Vec<_>>()
                            .join(" ");
                        if !self.entries(d, &key).0 {
                            continue;
                        }
                    } else {
                        let points = units.iter().map(|u| u.end).collect::<Vec<_>>();
                        let source = if pure { "abbreviation" } else { "pinyin" };
                        let kind = units.iter().map(|u| u.kind).max().unwrap();
                        let limit = if i == 0 { 64 } else { self.recall };
                        let matches = self.constrained(d, &units);
                        let cut = matches.len() >= limit;
                        for (word, reading, base) in matches.iter().take(limit) {
                            edges[i].push(Lexeme {
                                phonetic: Some(kind),
                                convert: true,
                                learnable: true,
                                span: i..t.end,
                                text: word.clone(),
                                reading: reading.clone(),
                                source: source.into(),
                                weight: base - loss,
                                boundaries: points.clone(),
                            });
                        }
                        self.truncated |= cut;
                    }
                    if t.end < n && units.len() < 128 {
                        queue.push_back((t.end, units, loss, extended, pure));
                    }
                }
            }
        }
    }
}
