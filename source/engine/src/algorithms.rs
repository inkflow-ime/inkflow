use crate::*;
use inkflow_project_data::schemes::{Parser as Parse, Score, Search as Path, Source};
use std::{collections::BTreeMap, sync::Arc};
struct LookupTable {
    pub name: String,
    pub prefix: String,
    spell: bool,
    entries: BTreeMap<String, Vec<String>>,
}
impl LookupTable {
    pub fn open(
        value: &serde_json::Value,
        prefix: String,
        dict: Option<&Dictionary>,
    ) -> Result<Self, i32> {
        let name = value["resource"].as_str().unwrap_or("local").to_owned();
        let spell = value["lookup"] == "spell";
        let entries = if value.get("resource").is_some() {
            if dict.is_none_or(|d| !d.has_resource(&name)) {
                return Err(2);
            }
            Default::default()
        } else {
            serde_json::from_value(value["entries"].clone()).map_err(|_| 2)?
        };
        Ok(Self {
            name,
            prefix,
            spell,
            entries,
        })
    }
    pub fn lookup(&self, dict: Option<&Dictionary>, raw: &str) -> Vec<String> {
        if !self.spell {
            return match dict {
                Some(d) => d
                    .resource(&self.name, raw)
                    .into_iter()
                    .flat_map(|v| v.split('\0'))
                    .map(str::to_owned)
                    .collect(),
                None => self.entries.get(raw).cloned().unwrap_or_default(),
            };
        }
        let read = |key: &str| match dict {
            Some(d) => d.resource(&self.name, key)?.split('\0').next(),
            None => self.entries.get(key)?.first().map(String::as_str),
        };
        let key = raw.to_ascii_lowercase();
        let mut hits = vec![];
        if key.is_ascii() && key.len() <= 32 && key.len() >= 3 && read(&key).is_none() {
            let mut probe = |s: &str| {
                if hits.len() < 8
                    && let Some(entry) = read(s)
                {
                    let mut w = entry.to_owned();
                    if raw.bytes().all(|b| b.is_ascii_uppercase()) {
                        w.make_ascii_uppercase()
                    } else if raw.as_bytes()[0].is_ascii_uppercase() {
                        if let Some(first) = w.get_mut(..1) {
                            first.make_ascii_uppercase()
                        }
                    }
                    if !hits.contains(&w) {
                        hits.push(w)
                    }
                }
            };
            for i in 1..key.len() {
                let mut bytes = key.as_bytes().to_vec();
                bytes.swap(i - 1, i);
                probe(std::str::from_utf8(&bytes).unwrap());
            }
            for i in 0..=key.len() {
                let mut tail = key.clone();
                if i < key.len() {
                    tail.remove(i);
                    probe(&tail)
                }
                for c in 'a'..='z' {
                    let mut s = tail.clone();
                    s.insert(i, c);
                    probe(&s);
                    let mut s = key.clone();
                    s.insert(i, c);
                    probe(&s)
                }
            }
        }
        if dict.is_none()
            && let Some(words) = self.entries.get(&key)
        {
            hits.extend(words.iter().cloned())
        }
        if !hits.iter().any(|w| w == raw) {
            hits.push(raw.into());
        }
        hits
    }
}
struct Personal<'a> {
    counts: &'a BTreeMap<(String, String), i32>,
    traditional: Option<&'a Dictionary>,
    base: &'a dyn Scorer,
    cap: i32,
    threshold: i32,
    boost: f64,
    input_bytes: usize,
}
impl Scorer for Personal<'_> {
    fn sort(&self, words: &mut [Lexeme]) {
        // Only one conversion and preference lookup per edge during recall.
        words.sort_by_cached_key(|w| {
            // Monotone float key, including signed zero (same order as total_cmp).
            let bits = self.score(w).to_bits();
            if bits >> 63 != 0 { bits } else { !bits ^ (1 << 63) }
        });
    }

    fn score(&self, w: &Lexeme) -> f64 {
        let base = self.base.score(w);
        // The decoder grants learnable identities. Display labels confer no permissions.
        if !w.learnable {
            return base;
        }
        let text = self
            .traditional
            .map_or_else(|| w.text.clone(), |d| d.convert(&w.text));
        match self.counts.get(&(w.reading.clone(), text)) {
            Some(n) if *n < 0 => base - 100.,
            Some(n) if *n >= self.threshold => {
                // A composition split into many common fragments must not
                // earn a full personal bonus for every fragment.
                let share = if w.phonetic.is_some() && self.input_bytes > 0 {
                    let fraction = w.span.len() as f64 / self.input_bytes as f64;
                    if w.boundaries.len() > 1 { fraction.max(0.6) } else { fraction }
                } else {
                    1.
                };
                base + (*n).min(self.cap) as f64 * self.boost * share
            }
            _ => base,
        }
    }
}

pub(crate) type Lookup = Box<
    dyn Fn(&mut Decoder, &str, &[Vec<Token>], &mut [Vec<Lexeme>], &[Box<dyn Parser>]),
>;

/// Bind the algorithms once. The editor only advances an existing assembly.
pub(crate) struct Assembly {
    lookup: Option<LookupTable>,
    parsers: Vec<Box<dyn Parser>>,
    script_units: std::collections::HashSet<String>,
    separator: Option<u8>,
    lookups: Vec<Lookup>,
    options: (usize, usize, f64),
    bonus: bool,
    char_weight: f64,
    span_weighted: bool,
    exact_bias: Option<f64>,
    word_bias: f64,
    reserve: Option<usize>,
    recall: usize,
    prune_gap: Option<f64>,
    trigram_scale: f64,
    models: [Option<Arc<crate::resources::Ngram>>; 2],
    pub(super) graph_api: bool,
    spacing: crate::search::Spacing,
    score: &'static dyn Scorer,
    sentence: bool,
    segment: bool,
    personal: bool,
    emoji: bool,
}
impl Assembly {
    pub(super) fn clear(&self) {
        for parser in &self.parsers {
            parser.clear()
        }
    }
    pub(super) fn accepts(&self, span: &str, reading: &str) -> bool {
        self.script_units.contains(reading)
            && self.separator.is_none_or(|sep| {
                let body = span
                    .as_bytes()
                    .strip_suffix(&[sep])
                    .unwrap_or(span.as_bytes());
                !body.is_empty() && !body.contains(&sep)
            })
    }
    pub(super) fn segmented(&self) -> bool {
        self.segment
    }
    pub(crate) fn bind(
        opt: &config::Options,
        resource: Option<&Arc<Dictionary>>,
        item: &serde_json::Value,
        models: [Option<Arc<crate::resources::Ngram>>; 2],
    ) -> Result<Self, i32> {
        use inkflow_project_data::schemes::Plan;
        let dict = resource.map(Arc::as_ref);
        let plan = if opt.request.is_some() {
            Plan::defaults("raw")
        } else {
            Plan::resolve(item).map_err(|_| 2)?
        };
        let mut out = Self {
            lookup: opt
                .request
                .as_ref()
                .filter(|(v, _)| !v.is_null())
                .map(|(v, p)| LookupTable::open(v, p.clone(), dict))
                .transpose()?,
            parsers: vec![],
            script_units: Default::default(),
            separator: None,
            lookups: vec![],
            segment: opt.split && plan.parser != Parse::Raw,
            sentence: matches!(plan.search, Path::Sentence),
            personal: plan.personal,
            emoji: false,
            spacing: match item["spacing"].as_str() {
                Some("never") => crate::search::Spacing::Never,
                Some("always") => crate::search::Spacing::Always,
                _ => crate::search::Spacing::Auto,
            },
            span_weighted: item["preference"]["span_weighted"].as_bool().unwrap_or(true),
            char_weight: item["sentence"]["char_weight"].as_f64().unwrap_or_default(),
            exact_bias: item["sentence"]["exact_bias"].as_f64(),
            word_bias: item["sentence"]["word_bias"].as_f64().unwrap_or_default(),
            bonus: item["sentence"]["gain"] == "pairs",
            options: inkflow_project_data::schemes::sentence_options(item),
            recall: item["sentence"]["recall"].as_u64().unwrap_or(16) as usize,
            prune_gap: item["sentence"]["prune_gap"].as_f64(),
            reserve: item["sentence"]["reserve"].as_u64().map(|n| n as usize),
            trigram_scale: item["sentence"]["trigram_scale"].as_f64().unwrap_or(1.0),
            models,
            graph_api: item["requires"]
                .as_array()
                .is_some_and(|v| v.iter().any(|s| s == "sentence-v1")),
            score: match plan.score {
                Score::Length => &Length,
                Score::Frequency => &Frequency,
            },
        };
        if plan.parser != Parse::Raw {
            let mut layout = dict.and_then(|d| d.layout(&opt.scheme)).ok_or(2)?.clone();
            if opt.scheme != "inline"
                && let Some(mapping) = item["layout"].as_object()
            {
                for (code, reading) in mapping {
                    Arc::make_mut(&mut layout)
                        .insert(code.clone(), vec![(reading.as_str().ok_or(2)?.into(), 0)]);
                }
            }
            let mut separator = Some(b'\'');
            if let Some(groups) = item["groups"].as_object() {
                // Index valid spellings once. Never expand combinations of letters at key time.
                let labels = groups
                    .iter()
                    .flat_map(|(k, v)| {
                        v.as_str()
                            .unwrap()
                            .chars()
                            .map(move |c| (c, k.as_bytes()[0] as char))
                    })
                    .collect::<BTreeMap<_, _>>();
                let mut mapped = crate::dictionary::Layout::new();
                for (code, entries) in layout.iter() {
                    let Some(key) = code
                        .chars()
                        .map(|c| labels.get(&c).copied())
                        .collect::<Option<String>>()
                    else {
                        continue;
                    };
                    mapped
                        .entry(key)
                        .or_default()
                        .extend(entries.iter().filter(|(_, charge)| *charge == 0).cloned());
                }
                mapped.retain(|_, v| {
                    v.sort();
                    v.dedup();
                    !v.is_empty()
                });
                if mapped.is_empty() {
                    return Err(2);
                }
                layout = Arc::new(mapped);
                separator = item["separator"].as_str().map(|s| s.as_bytes()[0]);
            }
            if item.get("module").is_some() {
                out.script_units
                    .extend(layout.values().flatten().map(|(s, _)| s.clone()));
                out.separator = separator;
            }
            let exact = plan.parser == Parse::Exact;
            let initials = !exact && plan.sources.contains(&Source::Initials);
            let dictionary = dict.ok_or(2)?;
            out.parsers.push(Box::new(dictionary.parser(
                &opt.scheme,
                layout,
                item,
                &opt.values,
                initials,
                exact,
                separator,
            )?));
        }
        for kind in plan.sources {
            match kind {
                Source::Initials => continue,
                Source::Pinyin | Source::Terms | Source::English => {
                    if matches!(kind, Source::Terms | Source::English) && !opt.mixed {
                        continue;
                    }
                    let d = resource.ok_or(2)?.clone();
                    if kind == Source::English && !d.has_resource("english")
                        || kind == Source::Terms && !d.has_resource("terms")
                    {
                        return Err(2);
                    }
                    out.lookups
                        .push(Box::new(move |dec, raw, tokens, edges, repairs| match kind {
                            Source::Pinyin => dec.words(&d, raw, tokens, edges, repairs),
                            _ => Decoder::latin(&d, raw, edges, kind),
                        }));
                }
                Source::Emoji => {
                    if !dict.is_some_and(|d| d.has_resource("emoji")) {
                        return Err(2);
                    }
                    out.emoji = true
                }
                Source::Table => {}
            }
        }
        Ok(out)
    }
}

pub(super) fn generate(editor: &mut Composition) -> Vec<Candidate> {
    let start = editor.start();
    let raw = &editor.raw[start..];
    let Composition {
        decoder,
        assembly,
        traditional,
        preferences: counts,
        table: plugins,
        project_table: table,
        index,
        learn_table,
        create_words,
        prefix_search,
        entries,
        suggestions,
        dict,
        ..
    } = editor;
    let dict = dict.as_deref();
    let traditional = *traditional;
    let plan = assembly;
    if let Some(table) = &plan.lookup {
        if let Some(code) = raw.strip_prefix(&table.prefix).filter(|s| !s.is_empty()) {
            return table
                .lookup(dict, code)
                .into_iter()
                .map(|text| Candidate {
                    parts: vec![],
                    text,
                    end: raw.len(),
                    source: table.name.clone(),
                    reading: raw.into(),
                    score: 0.,
                    boundaries: vec![raw.len()],
                })
                .collect();
        }
        return vec![];
    }
    let base = plan.score;
    let personal = Personal {
        counts,
        threshold: editor.threshold,
        cap: editor.preference_cap,
        boost: editor.boost,
        input_bytes: if plan.span_weighted { raw.len() } else { 0 },
        traditional: dict.filter(|_| traditional),
        base,
    };
    let scorer: &dyn Scorer = if (plan.personal || *learn_table) && !counts.is_empty() {
        &personal
    } else {
        base
    };
    let mut extra = suggestions.to_vec();
    if let Some(out) = editor.output.as_ref() {
        for e in &out.edges {
            if e.start < start || e.end > editor.raw.len() {
                continue;
            }
            extra.push(Lexeme {
                phonetic: None,
                convert: false,
                span: e.start - start..e.end - start,
                text: e.text.clone(),
                weight: e.score,
                source: "module".into(),
                learnable: false,
                reading: String::new(),
                boundaries: vec![e.end - start],
            });
        }
    }
    if *create_words && raw.len() < 64 {
        let code = format!("\0{raw}");
        for ((k, text), n) in counts
            .range((code.clone(), String::new())..)
            .take_while(|((k, _), _)| *k == code)
        {
            if *n > 0 {
                extra.push(Lexeme {
                    phonetic: None,
                    convert: false,
                    span: 0..raw.len(),
                    text: text.clone(),
                    weight: 100.,
                    reading: k.clone(),
                    source: "created".into(),
                    boundaries: vec![raw.len()],
                    learnable: true,
                });
            }
        }
    }
    if !plugins.is_empty() || !table.is_empty() || index.is_some() {
        for (i, _) in raw.char_indices() {
            if i > 0 && !plan.sentence {
                break;
            }
            for (end, _) in raw[i..]
                .char_indices()
                .skip(1)
                .chain([(raw.len() - i, ' ')])
                .take_while(|(end, _)| *end <= 64)
            {
                let key = &raw[i..i + end];
                if extra.len() >= 8192 {
                    break;
                }
                let mut add = |text: &str, weight: f64, source: &str, learnable: bool| {
                    extra.push(Lexeme {
                        phonetic: None,
                        convert: false,
                        learnable,
                        span: i..i + end,
                        text: text.into(),
                        weight,
                        reading: key.into(),
                        source: source.into(),
                        boundaries: vec![i + end],
                    })
                };
                if let Some(ix) = index {
                    ix.ranked(key, if i == 0 { 4096 } else { plan.recall }, |v, w| {
                        add(v, w, "table", *learn_table)
                    });
                }
                if let Some(items) = table.get(key) {
                    for (text, w) in
                        items
                            .iter()
                            .take(if i == 0 { usize::MAX } else { plan.recall })
                    {
                        add(text, *w, "table", *learn_table)
                    }
                }
                if let Some(items) = plugins.get(key) {
                    for (text, w, source) in items {
                        add(text, *w, source, false)
                    }
                }
            }
        }
    }
    // Only a complete direct lookup can prove uniqueness, before filters or paging.
    let exhaustive = !plan.sentence
        && plan.lookups.is_empty()
        && extra.len() < 8192
        && !*prefix_search
        && editor.module.is_none();
    let (beam, nbest, scale) = plan.options;
    let custom_paths = editor.output.as_ref().is_some_and(|o| o.paths.is_some());
    let settings = crate::search::Options {
        beam,
        nbest,
        scale,
        bonus: plan.bonus,
        context: dict.and_then(|d| d.context.as_deref()).filter(|_| plan.char_weight > 0.),
        char_weight: plan.char_weight,
        exact_bias: plan.exact_bias.unwrap_or(plan.word_bias),
        word_bias: plan.word_bias,
        model: plan.models[0].as_deref(),
        trigram: plan.models[1].as_deref(),
        trigram_scale: plan.trigram_scale,
        recall: plan.recall,
        prune_gap: plan.prune_gap,
        reserve: plan.reserve.unwrap_or(beam.div_ceil(4)),
        previous: editor.confirmed.last().map_or("", |c| c.2[1].as_str()),
        before: editor.confirmed.last().map_or("", |c| c.2[0].as_str()),
        transitions: editor
            .output
            .as_ref()
            .map_or(&[], |o| o.transitions.as_slice()),
    };
    let mut rows = decoder.decode(
        raw,
        &plan.parsers,
        editor.output.as_ref(),
        start,
        &plan.lookups,
        entries,
        &extra,
        plan.sentence.then_some(&settings),
        scorer,
        editor.module.is_some() && plan.graph_api,
        plan.spacing,
    );
    let direct = |text: String, source: &str| Candidate {
        parts: vec![],
        text,
        end: raw.len(),
        source: source.into(),
        reading: raw.into(),
        score: 0.,
        boundaries: vec![raw.len()],
    };
    if !custom_paths && *prefix_search {
        if let Some(ix) = index {
            ix.prefix(raw, 32, |v| rows.push(direct(v.to_owned(), "prefix")));
        }
        for (word, _) in table
            .range(raw.to_owned()..)
            .take_while(|(k, _)| k.starts_with(raw))
            .filter(|(k, _)| k.as_str() != raw)
            .flat_map(|(_, items)| items)
            .take(32)
        {
            rows.push(direct(word.clone(), "prefix"))
        }
    }
    let mut head = vec![];
    for items in entries.iter().filter_map(|t| t.get(raw)) {
        for (word, source) in items {
            head.push(direct(word.clone(), source))
        }
    }
    if !custom_paths {
        rows.splice(0..0, head);
    }
    if !custom_paths
        && plan.emoji
        && let Some(first) = rows.first().filter(|w| w.end == raw.len())
        && let Some(symbol) = dict
            .and_then(|d| d.resource("emoji", &first.text))
            .and_then(|v| v.split('\0').next())
    {
        rows.insert(rows.len().min(3), direct(symbol.into(), "emoji"));
    }
    for row in &mut rows {
        if row.source == "phrase" {
            row.text = composition::expand(&row.text)
        }
        if let Some(d) = dict.filter(|_| traditional) {
            if row.parts.len() > 1 {
                let mut converted = String::new();
                let mut rest = row.text.as_str();
                for part in &mut row.parts {
                    if let Some((space, tail)) = rest.split_once(&part.text) {
                        converted.push_str(space);
                        rest = tail;
                        if part.convert {
                            part.text = d.convert(&part.text)
                        }
                        converted.push_str(&part.text);
                    }
                }
                row.text = converted;
            } else if row.parts.first().is_some_and(|p| p.convert)
                || row.parts.is_empty() && matches!(row.source.as_str(), "pack" | "phrase")
            {
                row.text = d.convert(&row.text);
                if let Some(part) = row.parts.first_mut() {
                    part.text.clone_from(&row.text)
                }
            }
        }
    }
    if !custom_paths && !editor.retain_invalid && rows.first().is_none_or(|w| w.end < raw.len()) {
        rows.insert(0, direct(raw.into(), "literal"))
    }
    let mut sentences = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let keep: Vec<_> = rows
        .iter()
        .map(|c| {
            // Display a canonical conversion once, keeping the highest-ranked
            // selection with its original alignment and delivery permissions.
            let native =
                !c.parts.is_empty() && c.parts.iter().all(|p| p.phonetic.is_some() && p.learnable);
            if plan.sentence && !custom_paths && c.end == raw.len() {
                if c.parts.len() > 1
                    && !sentences.contains(c.text.as_str())
                    && sentences.len() >= settings.nbest
                {
                    return false;
                }
                if c.parts.len() > 1 {
                    sentences.insert(c.text.as_str());
                }
            }
            let identity = if native {
                None
            } else {
                Some((&c.source, &c.parts))
            };
            seen.insert((c.end, &c.text, &c.reading, identity, &c.boundaries))
        })
        .collect();
    drop(seen);
    let mut mask = keep.into_iter();
    rows.retain(|_| mask.next().unwrap());
    editor.unique =
        exhaustive && rows.len() == 1 && rows[0].parts.len() == 1 && rows[0].end == raw.len();
    rows
}
