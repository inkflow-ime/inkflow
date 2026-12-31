//! Declarative spelling rules compiled once into bounded syllable edges.
//!
//! Normal complete spellings always come first. Abbreviation, fuzzy and
//! declared-typo edges follow the scheme manifest; completion only extends the
//! final unfinished unit, and generated single-edit corrections only fire at
//! weak positions (no exact/alias interpretation) under a fixed probe budget.
//! Results are cached by input window so appending or editing reuses every
//! unaffected span and stays identical to a full recomputation.
use crate::dictionary::Layout;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

/// One charge unit keeps the historical layout cost scale.
const COST_UNIT: f64 = 13.0;
const COMPLETION_COST: f64 = COST_UNIT;
const SWAP_COST: f64 = 2.0 * COST_UNIT;
const NEIGHBOR_COST: f64 = 2.0 * COST_UNIT;
const INSERT_COST: f64 = 3.0 * COST_UNIT;
const DELETE_COST: f64 = 3.0 * COST_UNIT;
/// Layout charge marking an equivalent spelling (zero cost).
const ALIAS_CHARGE: u8 = 255;
const MAX_CODE_BYTES: usize = 64;
use inkflow_project_data::schemes::{
    MAX_NEIGHBOR_PAIRS, MAX_RULE_READINGS, MAX_SPELLING_BYTES as MAX_RULE_BYTES,
    MAX_SPELLING_RULES as MAX_RULES, MAX_TOTAL_READINGS,
};
const MAX_PREFIXES: usize = 65_536;
const EDIT_PROBE_BUDGET: usize = 384;
const MAX_CORRECTIONS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Exact,
    Alias,
    Abbreviation,
    Completion,
    Fuzzy,
    Correction,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub end: usize,
    pub reading: String,
    pub cost: f64,
    pub kind: Kind,
    /// Some: an ordered, deduplicated set of legal complete readings; the
    /// `reading` field then holds the user's spelling. None: `reading` is the
    /// exact matched reading.
    pub alternatives: Option<Arc<[String]>>,
}

pub trait Parser {
    fn clear(&self);
    /// Atomic repairs must not leak a partially corrected spelling to other paths.
    fn word_repairs(&self, _raw: &str, _emit: &mut dyn FnMut(&str, &[usize], f64)) {}
    fn correct(&self, raw: &str, tokens: &mut [Vec<Token>]);
    fn tokens(&self, input: &str, start: usize, out: &mut Vec<Token>);
}

/// Priority order for expanding edges from one input start.
fn bucket(kind: Kind) -> usize {
    match kind {
        Kind::Exact => 0,
        Kind::Alias => 1,
        Kind::Abbreviation => 2,
        Kind::Fuzzy => 3,
        Kind::Completion => 4,
        Kind::Correction => 5,
    }
}

#[derive(Clone)]
struct Template {
    kind: Kind,
    readings: Arc<[String]>,
    cost: f64,
}

// One window per byte offset, bounded by the editor's 512-byte limit.
// An edit invalidates it whenever a byte or the completion boundary changes.
#[derive(Default)]
struct Window {
    input: String,
    capped: usize,
    edges: Vec<Token>,
}

pub(crate) struct Rules {
    separator: Option<u8>,
    /// Longest span considered: layout width or the longest rule code.
    window: usize,
    completion: bool,
    correction: bool,
    /// Layout codes preclassified into edge templates.
    compiled: HashMap<String, Vec<Template>>,
    rules: HashMap<String, Vec<Template>>,
    /// Proper prefix -> legal readings of strictly longer spellings.
    prefixes: HashMap<String, Arc<[String]>>,
    neighbors: HashMap<char, Vec<char>>,
    alphabet: Vec<char>,
    abbrev_chars: HashSet<char>,
}
pub struct Phonetic {
    rules: Arc<Rules>,
    cache: Mutex<Vec<Window>>,
}

impl Phonetic {
    pub(crate) fn bind(rules: Arc<Rules>) -> Self {
        Self {
            rules,
            cache: Mutex::default(),
        }
    }
}
impl Rules {
    pub(crate) fn compile(
        layout: Arc<Layout>,
        max_len: usize,
        separator: Option<u8>,
        spelling: &serde_json::Value,
        options: &serde_json::Value,
        initials: bool,
        exact: bool,
    ) -> Result<Self, i32> {
        if !(spelling.is_null() || spelling.is_object())
            || !(options.is_null() || options.is_object())
        {
            return Err(2);
        }
        let completion = flag(spelling, "completion", false)? && !exact;
        let correction = flag(spelling, "correction", false)? && !exact;

        // Preclassify layout charges: 0 exact, 255 equivalent, 1..254 typo.
        let mut compiled: HashMap<String, Vec<Template>> = HashMap::new();
        let mut legal_readings: HashSet<String> = HashSet::new();
        let mut width = max_len;
        for (code, entries) in layout.iter() {
            width = width.max(code.len());
            let mut groups: Vec<(Kind, u8, Vec<String>)> = Vec::new();
            for (reading, charge) in entries {
                legal_readings.insert(reading.clone());
                let (kind, charge) = match charge {
                    0 => (Kind::Exact, 0),
                    &ALIAS_CHARGE => (Kind::Alias, ALIAS_CHARGE),
                    c => (Kind::Correction, *c),
                };
                match groups
                    .iter_mut()
                    .find(|(k, c, _)| *k == kind && *c == charge)
                {
                    Some((_, _, readings)) => readings.push(reading.clone()),
                    None => groups.push((kind, charge, vec![reading.clone()])),
                }
            }
            let mut templates = Vec::new();
            for (kind, charge, mut readings) in groups {
                readings.sort();
                readings.dedup();
                let cost = if kind == Kind::Correction {
                    charge as f64 * COST_UNIT
                } else {
                    0.0
                };
                let template = Template {
                    kind,
                    readings: Arc::from(readings),
                    cost,
                };
                let keep = match kind {
                    Kind::Exact | Kind::Alias => true,
                    Kind::Correction => !exact,
                    _ => false,
                };
                if keep {
                    templates.push(template);
                }
            }
            if !templates.is_empty() {
                compiled.insert(code.clone(), templates);
            }
        }

        // Declarative rules: validated, option-resolved, never recursive.
        let mut rules: HashMap<String, Vec<Template>> = HashMap::new();
        let mut seen: HashSet<(String, Kind)> = HashSet::new();
        let mut total_readings = 0usize;
        let mut total_bytes = 0usize;

        let value = &spelling["rules"];
        if !value.is_null() {
            let list = value.as_array().ok_or(2)?;
            if list.len() > MAX_RULES {
                return Err(2);
            }
            for item in list {
                let code = item["code"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= MAX_CODE_BYTES)
                    .ok_or(2)?;
                let kind = match item["kind"].as_str() {
                    Some("alias") => Kind::Alias,
                    Some("abbreviation") => Kind::Abbreviation,
                    Some("fuzzy") => Kind::Fuzzy,
                    Some("correction") => Kind::Correction,
                    _ => return Err(2),
                };
                if !seen.insert((code.to_string(), kind)) {
                    return Err(2);
                }
                let list = item["readings"].as_array().ok_or(2)?;
                if list.is_empty() || list.len() > MAX_RULE_READINGS {
                    return Err(2);
                }
                let mut readings = Vec::with_capacity(list.len());
                for target in list {
                    let target = target
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= MAX_CODE_BYTES)
                        .ok_or(2)?;
                    if !legal_readings.contains(target) {
                        return Err(2);
                    }
                    total_bytes += target.len();
                    readings.push(target.to_string());
                }
                total_bytes += code.len();
                total_readings += readings.len();
                if total_readings > MAX_TOTAL_READINGS || total_bytes > MAX_RULE_BYTES {
                    return Err(2);
                }
                let cost = item["cost"]
                    .as_f64()
                    .filter(|c| c.is_finite() && *c >= 0.0)
                    .ok_or(2)?;
                if let Some(option) = item.get("option").filter(|v| !v.is_null()) {
                    let name = option.as_str().ok_or(2)?;
                    if options[name].as_bool() != Some(true) {
                        continue;
                    }
                }
                let enabled = match kind {
                    Kind::Alias => !exact || cost == 0.0,
                    Kind::Abbreviation => initials && !exact,
                    Kind::Fuzzy => !exact,
                    Kind::Correction => !exact,
                    _ => false,
                };
                if !enabled {
                    continue;
                }
                readings.sort();
                readings.dedup();
                width = width.max(code.len());
                rules.entry(code.to_string()).or_default().push(Template {
                    kind,
                    readings: Arc::from(readings),
                    cost,
                });
            }
        }

        // Declared neighbor key pairs; no physical-position guessing.
        let mut neighbors: HashMap<char, Vec<char>> = HashMap::new();
        let value = &spelling["neighbors"];
        if !value.is_null() {
            let list = value.as_array().ok_or(2)?;
            if list.len() > MAX_NEIGHBOR_PAIRS {
                return Err(2);
            }
            for pair in list {
                let pair = pair.as_array().filter(|p| p.len() == 2).ok_or(2)?;
                let mut keys = pair.iter().map(|v| {
                    let s = v.as_str().ok_or(2)?;
                    let mut chars = s.chars();
                    let c = chars.next().ok_or(2)?;
                    if chars.next().is_some() {
                        return Err(2);
                    }
                    Ok(c)
                });
                let a = keys.next().unwrap()?;
                let b = keys.next().unwrap()?;
                for (x, y) in [(a, b), (b, a)] {
                    let entry = neighbors.entry(x).or_default();
                    if !entry.contains(&y) {
                        entry.push(y);
                    }
                }
            }
            for entry in neighbors.values_mut() {
                entry.sort();
            }
        }

        // Completion targets: every proper prefix of a legal spelling maps to
        // the readings of strictly longer spellings, computed once.
        let mut prefixes: HashMap<String, Arc<[String]>> = HashMap::new();
        if completion {
            let mut acc: HashMap<String, Vec<String>> = HashMap::new();
            for (code, templates) in &compiled {
                let mut readings: Vec<String> = Vec::new();
                for t in templates {
                    if matches!(t.kind, Kind::Exact | Kind::Alias) {
                        readings.extend(t.readings.iter().cloned());
                    }
                }
                if readings.is_empty() {
                    continue;
                }
                for (i, _) in code.char_indices().skip(1) {
                    acc.entry(code[..i].to_string())
                        .or_default()
                        .extend(readings.iter().cloned());
                }
            }
            if acc.len() > MAX_PREFIXES {
                return Err(2);
            }
            for (prefix, mut readings) in acc {
                readings.sort();
                readings.dedup();
                prefixes.insert(prefix, Arc::from(readings));
            }
        }

        let mut alphabet: Vec<char> = layout.keys().flat_map(|k| k.chars()).collect();
        alphabet.sort();
        alphabet.dedup();
        let abbrev_chars: HashSet<char> = rules
            .iter()
            .filter(|(code, rs)| {
                code.chars().count() == 1 && rs.iter().any(|r| r.kind == Kind::Abbreviation)
            })
            .filter_map(|(code, _)| code.chars().next())
            .collect();

        Ok(Self {
            separator,
            window: width,
            completion,
            correction,
            compiled,
            rules,
            prefixes,
            neighbors,
            alphabet,
            abbrev_chars,
        })
    }

    /// Compute edges for one window; token ends are relative to the start.
    fn compute(&self, window: &str, capped: usize) -> Vec<Token> {
        let max_span = capped.min(self.window);
        let mut buckets: [Vec<Token>; 6] = Default::default();

        for len in (1..=max_span).rev() {
            if !window.is_char_boundary(len) {
                continue;
            }
            let span = &window[..len];
            if self
                .separator
                .is_some_and(|sep| span.as_bytes().contains(&sep))
            {
                continue;
            }
            let mut end = len;
            if self
                .separator
                .is_some_and(|c| window.as_bytes().get(len) == Some(&c))
            {
                end += 1;
            }
            if let Some(templates) = self.compiled.get(span) {
                for t in templates {
                    buckets[bucket(t.kind)].push(token(span, end, t.kind, t.cost, &t.readings));
                }
            }
            if let Some(list) = self.rules.get(span) {
                for r in list {
                    buckets[bucket(r.kind)].push(token(span, end, r.kind, r.cost, &r.readings));
                }
            }
            // Completion only for the final unfinished unit of the input.
            if self.completion && len == capped {
                if let Some(set) = self.prefixes.get(span) {
                    buckets[bucket(Kind::Completion)].push(Token {
                        end,
                        reading: span.to_string(),
                        cost: COMPLETION_COST,
                        kind: Kind::Completion,
                        alternatives: Some(set.clone()),
                    });
                }
            }
        }

        buckets.into_iter().flatten().collect()
    }

    /// Bounded single-edit search over the local legal spelling table. Only
    /// called at weak positions; never scans the whole layout.
    fn edit_tokens(&self, window: &str, max_span: usize, out: &mut Vec<Token>) {
        let mut budget = EDIT_PROBE_BUDGET;
        let mut found: Vec<Token> = Vec::new();
        let mut probe = |budget: &mut usize, candidate: &str, span: &str, end: usize, cost: f64| {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let Some(templates) = self.compiled.get(candidate) else {
                return;
            };
            let mut readings: Vec<String> = Vec::new();
            for t in templates {
                if matches!(t.kind, Kind::Exact | Kind::Alias) {
                    readings.extend(t.readings.iter().cloned());
                }
            }
            if readings.is_empty() {
                return;
            }
            readings.sort();
            readings.dedup();
            let token = token(span, end, Kind::Correction, cost, &readings.into());
            match found.iter_mut().find(|t| {
                t.end == token.end
                    && t.reading == token.reading
                    && t.alternatives == token.alternatives
            }) {
                Some(existing) => {
                    if token.cost < existing.cost {
                        *existing = token;
                    }
                }
                None => found.push(token),
            }
        };
        'outer: for len in 2..=max_span {
            if !window.is_char_boundary(len) {
                continue;
            }
            let span = &window[..len];
            if self.compiled.contains_key(span) || self.rules.contains_key(span) {
                continue;
            }
            if self.separator.is_some_and(|c| span.as_bytes().contains(&c)) {
                continue;
            }
            let chars: Vec<char> = span.chars().collect();
            // Pure abbreviation strings stay out of generic correction.
            if chars.iter().all(|c| {
                self.abbrev_chars.contains(c)
                    && !self.compiled.contains_key(c.encode_utf8(&mut [0; 4]))
            }) {
                continue;
            }
            let mut end = len;
            if self
                .separator
                .is_some_and(|c| window.as_bytes().get(len) == Some(&c))
            {
                end += 1;
            }
            // Transposition of adjacent characters.
            for i in 0..chars.len().saturating_sub(1) {
                if budget == 0 {
                    break 'outer;
                }
                if chars[i] == chars[i + 1] {
                    continue;
                }
                let mut swapped = chars.clone();
                swapped.swap(i, i + 1);
                let candidate: String = swapped.iter().collect();
                probe(&mut budget, &candidate, span, end, SWAP_COST);
            }
            // Deleting an extra character.
            for i in 0..chars.len() {
                if budget == 0 {
                    break 'outer;
                }
                let candidate: String = chars[..i].iter().chain(&chars[i + 1..]).collect();
                probe(&mut budget, &candidate, span, end, DELETE_COST);
            }
            // Substituting one declared neighbor key.
            for (i, c) in chars.iter().enumerate() {
                for n in self.neighbors.get(c).into_iter().flatten() {
                    if budget == 0 {
                        break 'outer;
                    }
                    let mut replaced = chars.clone();
                    replaced[i] = *n;
                    let candidate: String = replaced.iter().collect();
                    probe(&mut budget, &candidate, span, end, NEIGHBOR_COST);
                }
            }
            // Inserting a missing character from the layout alphabet.
            for i in 0..=chars.len() {
                for c in &self.alphabet {
                    if budget == 0 {
                        break 'outer;
                    }
                    let candidate: String = chars[..i]
                        .iter()
                        .chain(std::iter::once(c))
                        .chain(&chars[i..])
                        .collect();
                    probe(&mut budget, &candidate, span, end, INSERT_COST);
                }
            }
        }
        found.sort_by(|a, b| {
            a.cost
                .total_cmp(&b.cost)
                .then(a.end.cmp(&b.end))
                .then(a.reading.cmp(&b.reading))
        });
        found.truncate(MAX_CORRECTIONS);
        out.extend(found);
    }
}

fn flag(spelling: &serde_json::Value, key: &str, default: bool) -> Result<bool, i32> {
    let value = &spelling[key];
    if value.is_null() {
        return Ok(default);
    }
    value.as_bool().ok_or(2)
}

/// One reading matches exactly; a set keeps the user's spelling as `reading`.
fn token(span: &str, end: usize, kind: Kind, cost: f64, readings: &Arc<[String]>) -> Token {
    let (reading, alternatives) = if readings.len() == 1 {
        (readings[0].clone(), None)
    } else {
        (span.to_string(), Some(readings.clone()))
    };
    Token {
        end,
        reading,
        cost,
        kind,
        alternatives,
    }
}

impl Parser for Phonetic {
    fn word_repairs(&self, raw: &str, emit: &mut dyn FnMut(&str, &[usize], f64)) {
        let rules = &self.rules;
        if !rules.correction || !(4..=24).contains(&raw.len())
            || !raw.bytes().all(|c| c.is_ascii_alphabetic() && Some(c) != rules.separator)
        {
            return;
        }
        // An adjacent swap may straddle two syllables. Walk the exact
        // layout only, preserving byte offsets and the original preedit.
        let mut bytes = raw.as_bytes().to_vec();
        let mut fuel = 2048;
        for j in 1..bytes.len() {
            if bytes[j - 1] == bytes[j] {
                continue;
            }
            bytes.swap(j - 1, j);
            let code = std::str::from_utf8(&bytes).unwrap();
            let mut stack = vec![(0, String::new(), Vec::new())];
            while let Some((start, prefix, points)) = stack.pop() {
                for end in start + 1..=code.len().min(start + rules.window) {
                    if fuel == 0 {
                        return;
                    }
                    fuel -= 1;
                    let Some(entries) = rules.compiled.get(&code[start..end]) else { continue };
                    for entry in entries {
                        if !matches!(entry.kind, Kind::Exact | Kind::Alias) || entry.readings.len() != 1 {
                            continue;
                        }
                        let mut key = prefix.clone();
                        if start != 0 {
                            key.push(' ');
                        }
                        key.push_str(&entry.readings[0]);
                        let mut boundaries = points.clone();
                        boundaries.push(end);
                        if end < code.len() {
                            stack.push((end, key, boundaries));
                        } else if start != 0 {
                            emit(&key, &boundaries, COST_UNIT * 0.5);
                        }
                    }
                }
            }
            bytes.swap(j - 1, j);
        }
    }

    fn correct(&self, raw: &str, tokens: &mut [Vec<Token>]) {
        if !self.rules.correction || raw.len() < 2 {
            return;
        }
        // Only probe weak spans next to a valid prefix. Exact input and a
        // single unfinished final syllable need no edit enumeration.
        let mut reachable = vec![false; raw.len() + 1];
        reachable[0] = true;
        let mut weak = Vec::new();
        for (i, _) in raw.char_indices() {
            if !reachable[i] {
                continue;
            }
            for t in &tokens[i] {
                match t.kind {
                    Kind::Exact | Kind::Alias | Kind::Fuzzy => reachable[t.end] = true,
                    Kind::Completion | Kind::Abbreviation if t.end == raw.len() => return,
                    _ => {}
                }
            }
            if reachable[raw.len()] {
                return;
            }
            weak.push(i);
        }
        for i in weak.into_iter().rev().take(3) {
            let rest = &raw[i..];
            let mut found = Vec::new();
            self.rules
                .edit_tokens(rest, rest.len().min(self.rules.window + 1), &mut found);
            for mut t in found {
                t.end += i;
                tokens[i].push(t);
            }
        }
    }
    fn clear(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.clear();
    }
    fn tokens(&self, raw: &str, start: usize, out: &mut Vec<Token>) {
        if raw.len() > 512 || start >= raw.len() || !raw.is_char_boundary(start) {
            return;
        }
        let avail = raw.len() - start;
        let capped = avail.min(self.rules.window + 1);
        let mut take = capped;
        while take > 0 && !raw.is_char_boundary(start + take) {
            take -= 1;
        }
        let input = &raw[start..start + take];
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if start >= cache.len() {
            cache.resize_with(start + 1, Window::default);
        }
        let slot = &mut cache[start];
        if slot.capped != capped || slot.input != input {
            slot.capped = capped;
            slot.input.clear();
            slot.input.push_str(input);
            slot.edges = self.rules.compute(input, capped);
        }
        out.extend(slot.edges.iter().map(|t| Token {
            end: t.end + start,
            ..t.clone()
        }));
    }
}
