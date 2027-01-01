//! Bind scheme layouts to immutable, independently versioned lexical objects.
use inkflow_lexicon::{Constraint, Index};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    path::Path,
    sync::Arc,
};

pub type Layout = HashMap<String, Vec<(String, u8)>>;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutBundle {
    version: u32,
    layouts: HashMap<String, Layout>,
    abbreviations: HashMap<String, Vec<serde_json::Value>>,
}

type Rows = BTreeMap<String, Vec<(String, f64)>>;
#[derive(Default)]
pub struct Verified {
    prepared: Option<Arc<crate::spelling::Rules>>,
    widths: HashMap<String, usize>,
    context: Option<fs::File>,
    files: HashMap<String, fs::File>,
    digest: String,
    layouts: HashMap<String, Arc<Layout>>,
    continuations: HashMap<String, String>,
    syllables: HashSet<String>,
    inline: Rows,
    postings: HashMap<String, Vec<(String, usize)>>,
    abbreviations: HashMap<String, Vec<serde_json::Value>>,
}
#[derive(Clone)]
pub struct Dictionary {
    index: Arc<Verified>,
    pub(crate) context: Option<Arc<crate::context::Pairs>>,
    views: HashMap<String, Arc<Index>>,
    digest: String,
}
pub struct Entry<'a> {
    pub reading: &'a str,
    pub word: &'a str,
    pub frequency: f64,
}
/// One matched reading with a bounded page of homonyms and a continuation flag.
pub(crate) struct Hit {
    pub reading: String,
    pub entries: Vec<(String, f64)>,
    pub more: bool,
}
/// Result of a constrained step; `cursor`/`exhausted` resume set enumeration.
pub(crate) struct Step {
    pub hits: Vec<Hit>,
    pub cursor: usize,
    pub exhausted: bool,
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid InkFlow dictionary")
}
fn uses_initials(item: &serde_json::Value) -> bool {
    use inkflow_project_data::schemes::{Plan, Source};
    Plan::resolve(item).is_ok_and(|p| p.sources.contains(&Source::Initials))
}
fn default_layout() -> Option<&'static serde_json::Value> {
    let catalog = &*inkflow_project_data::schemes::CATALOG;
    catalog.profiles.get(&catalog.default).filter(|v| {
        v["parser"] == "tolerant"
            && v.get("groups").is_none()
            && v.get("layout").is_none()
            && v.get("options").is_none()
    })
}
impl Verified {
    /// Explicit per-code rules replace inherited layout abbreviations.
    pub(crate) fn spelling(
        &self,
        id: &str,
        settings: &serde_json::Value,
        initials: bool,
    ) -> serde_json::Value {
        let mut out = settings.clone();
        if initials && let Some(defaults) = self.abbreviations.get(id) {
            let mut rules = out["rules"].as_array().cloned().unwrap_or_default();
            let overridden = rules
                .iter()
                .filter(|r| r["kind"] == "abbreviation")
                .filter_map(|r| r["code"].as_str().map(str::to_owned))
                .collect::<HashSet<_>>();
            rules.extend(
                defaults
                    .iter()
                    .filter(|r| !overridden.contains(r["code"].as_str().unwrap()))
                    .cloned(),
            );
            out["rules"] = serde_json::Value::Array(rules);
        }
        out
    }

    pub fn open(folder: &Path) -> io::Result<Self> {
        Self::read(folder, false)
    }
    pub fn inspect(folder: &Path) -> io::Result<Self> {
        Self::read(folder, true)
    }
    fn read(folder: &Path, full: bool) -> io::Result<Self> {
        let manifest: serde_json::Value =
            serde_json::from_slice(&fs::read(folder.join("manifest.json"))?)?;
        let data = fs::read(folder.join("layouts.json"))?;
        if data.len() > 12_000_000 || manifest["layouts"] != format!("{:x}", Sha256::digest(&data))
        {
            return Err(bad());
        }
        let LayoutBundle {
            version,
            layouts,
            abbreviations,
        } = serde_json::from_slice(&data)?;
        if version != 1 || abbreviations.keys().any(|k| !layouts.contains_key(k)) {
            return Err(bad());
        }
        let mut index = Self::default();
        index.context = crate::context::verify(folder, &manifest);
        if full && manifest.get("context").is_some() && index.context.is_none() {
            return Err(bad());
        }
        index.abbreviations = abbreviations;
        for (id, map) in layouts {
            if map.is_empty() || map.keys().any(|s| s.is_empty() || s.len() > 64) {
                return Err(bad());
            }
            if let Some(rules) = index.abbreviations.get(&id) {
                let units = map
                    .values()
                    .flatten()
                    .map(|(s, _)| s.as_str())
                    .collect::<HashSet<_>>();
                if rules.len() > 4096
                    || rules.iter().any(|rule| {
                        rule["kind"] != "abbreviation"
                            || rule["code"]
                                .as_str()
                                .is_none_or(|c| c.is_empty() || c.len() > 64)
                            || rule["cost"]
                                .as_f64()
                                .is_none_or(|n| !(0.0..=100.0).contains(&n))
                            || rule["readings"].as_array().is_none_or(|a| {
                                a.is_empty()
                                    || a.len() > 1024
                                    || a.iter()
                                        .any(|r| r.as_str().is_none_or(|s| !units.contains(s)))
                            })
                    })
                {
                    return Err(bad());
                }
            }
            let chars = map
                .keys()
                .flat_map(|k| k.chars())
                .filter(char::is_ascii_punctuation)
                .collect::<std::collections::BTreeSet<_>>();
            index
                .continuations
                .insert(id.clone(), chars.into_iter().collect());
            index
                .syllables
                .extend(map.values().flatten().map(|(s, _)| s.clone()));
            index
                .widths
                .insert(id.clone(), map.keys().map(String::len).max().unwrap_or(0));
            index.layouts.insert(id, Arc::new(map));
        }
        for name in inkflow_project_data::schemes::LEXICAL {
            let meta = &manifest["resources"][name];
            let file = fs::File::open(folder.join(format!("{name}.lex")))?;
            let view = if full {
                Index::open(file.try_clone()?, meta)
            } else {
                Index::verified(&file, meta)
            }
            .map_err(|_| bad())?;
            if view.kind() != inkflow_project_data::schemes::resource_kind(name) {
                return Err(bad());
            }
            index.files.insert(name.into(), file);
        }
        index.digest = manifest["resources"]["phonetic"]["sha256"]
            .as_str()
            .ok_or_else(bad)?
            .into();
        // Prepare only the default immutable rules in the existing loader.
        // No editor, raw input, mapped word table or private data is retained.
        if let Some(item) = default_layout()
            && let Some(id) = item["base"].as_str()
            && let Some(layout) = index.layouts.get(id)
        {
            let initials = uses_initials(item);
            let settings = index.spelling(id, &item["spelling"], initials);
            index.prepared = Some(Arc::new(
                crate::spelling::Rules::compile(
                    layout.clone(),
                    index.widths[id],
                    Some(39),
                    &settings,
                    &serde_json::Value::Null,
                    initials,
                    false,
                )
                .map_err(|_| bad())?,
            ));
        }
        Ok(index)
    }
    pub fn map(self: &Arc<Self>) -> io::Result<Dictionary> {
        let mut views = HashMap::new();
        for (name, file) in &self.files {
            views.insert(name.clone(), Index::map(file).map_err(|_| bad())?);
        }
        Ok(Dictionary {
            index: self.clone(),
            context: self.context.as_ref().and_then(crate::context::Pairs::map).map(Arc::new),
            views,
            digest: self.digest.clone(),
        })
    }
}
impl Dictionary {
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn syllable(&self, reading: &str) -> bool {
        self.index.syllables.contains(reading)
    }
    pub fn check(&self, item: &serde_json::Value) -> io::Result<()> {
        use inkflow_project_data::schemes::{Plan, Source};
        let base = item["base"].as_str().ok_or_else(bad)?;
        let plan = Plan::resolve(item).map_err(|_| bad())?;
        if self.layout(base).is_none()
            || plan.sources.iter().any(|s| match s {
                Source::Terms => !self.has_resource("terms"),
                Source::English => !self.has_resource("english"),
                Source::Emoji => !self.has_resource("emoji"),
                _ => false,
            })
        {
            return Err(bad());
        }
        Ok(())
    }
    pub(crate) fn inline(item: &serde_json::Value) -> io::Result<Arc<Self>> {
        let mut index = Verified::default();
        let layout: Layout = item["layout"]
            .as_object()
            .ok_or_else(bad)?
            .iter()
            .map(|(k, v)| (k.clone(), vec![(v.as_str().unwrap().into(), 0)]))
            .collect();
        index.syllables = layout.values().flatten().map(|(s, _)| s.clone()).collect();
        index.layouts.insert("inline".into(), Arc::new(layout));
        if let Some(rows) = item["readings"].as_array() {
            for row in rows {
                index
                    .inline
                    .entry(row[0].as_str().ok_or_else(bad)?.into())
                    .or_default()
                    .push((
                        row[1].as_str().ok_or_else(bad)?.into(),
                        row[2].as_f64().ok_or_else(bad)?,
                    ));
            }
        }
        for (key, rows) in &index.inline {
            let initials = key
                .split(' ')
                .filter_map(|s| s.chars().next())
                .collect::<String>();
            let bucket = index.postings.entry(initials).or_default();
            bucket.extend((0..rows.len()).map(|n| (key.clone(), n)));
        }
        for bucket in index.postings.values_mut() {
            bucket
                .sort_by(|(a, i), (b, j)| index.inline[b][*j].1.total_cmp(&index.inline[a][*i].1));
        }
        index.digest = inkflow_project_data::digest_json(item);
        Ok(Arc::new(Arc::new(index).map()?))
    }
    pub(crate) fn bind(
        &mut self,
        name: &str,
        view: Arc<Index>,
        meta: &serde_json::Value,
    ) -> Result<(), i32> {
        if view.kind() != inkflow_project_data::schemes::resource_kind(name) {
            return Err(2);
        }
        if name == "phonetic" {
            self.digest = meta["sha256"].as_str().ok_or(2)?.into()
        }
        self.views.insert(name.into(), view);
        Ok(())
    }
    pub(crate) fn parser(
        &self,
        id: &str,
        layout: Arc<Layout>,
        item: &serde_json::Value,
        options: &serde_json::Value,
        initials: bool,
        exact: bool,
        separator: Option<u8>,
    ) -> Result<crate::Phonetic, i32> {
        if let Some(ready) = &self.index.prepared
            && let Some(default) = default_layout()
            && default["base"] == id
            && default["spelling"] == item["spelling"]
            && !exact
            && initials == uses_initials(default)
            && item.get("groups").is_none()
            && self
                .layout(id)
                .is_some_and(|base| Arc::ptr_eq(base, &layout))
        {
            return Ok(crate::Phonetic::bind(ready.clone()));
        }
        let settings = self.index.spelling(
            id,
            &item["spelling"],
            initials && item.get("groups").is_none(),
        );
        let rules = crate::spelling::Rules::compile(
            layout,
            self.width(id),
            separator,
            &settings,
            options,
            initials,
            exact,
        )?;
        Ok(crate::Phonetic::bind(Arc::new(rules)))
    }
    pub(crate) fn width(&self, id: &str) -> usize {
        self.index.widths.get(id).copied().unwrap_or(0)
    }
    pub(crate) fn layout(&self, name: &str) -> Option<&Arc<Layout>> {
        self.index.layouts.get(name)
    }
    pub(crate) fn continuation(&self, name: &str) -> Option<&String> {
        self.index.continuations.get(name)
    }
    pub(crate) fn first_with_prefix(&self, name: &str, prefix: &str) -> Option<(&str, &str)> {
        self.views.get(name)?.first(prefix)
    }
    pub(crate) fn resource(&self, name: &str, key: &str) -> Option<&str> {
        let (k, v) = self.first_with_prefix(name, key)?;
        (k == key).then_some(v)
    }
    pub(crate) fn has_resource(&self, name: &str) -> bool {
        self.views.contains_key(name)
    }
    pub fn convert(&self, mut text: &str) -> String {
        let mut out = String::new();
        while let Some(c) = text.chars().next() {
            if c.is_ascii() {
                out.push(c);
                text = &text[1..];
                continue;
            }
            let mut n = text.floor_char_boundary(255.min(text.len()));
            while n > 0 {
                if let Some(v) = self.resource("traditional", &text[..n]) {
                    out.push_str(v.split('\0').next().unwrap());
                    text = &text[n..];
                    break;
                }
                n = text.floor_char_boundary(n - 1)
            }
            if n == 0 {
                out.push(c);
                text = &text[c.len_utf8()..]
            }
        }
        out
    }
    /// One constrained step over the reading graph, uniform for the big table
    /// and inline views. `prefix` is the canonical reading so far (no trailing
    /// space). Each hit carries its terminating reading, a bounded page of
    /// homonyms, and an independent continuation signal.
    pub(crate) fn step(
        &self,
        prefix: &str,
        unit: Constraint<'_>,
        budget: usize,
        page: usize,
        cursor: usize,
    ) -> Step {
        let stem = if prefix.is_empty() {
            String::new()
        } else {
            format!("{prefix} ")
        };
        if let Some(main) = self.views.get("phonetic") {
            let at = main.range(&stem);
            let adv = main.advance(&stem, at, unit, budget, cursor);
            let mut hits = Vec::new();
            for m in adv.matches {
                let reading = format!("{stem}{}", m.unit);
                let mut entries = Vec::new();
                main.rows_in(m.ends, page, |_k, v, w| entries.push((v.to_owned(), w)));
                hits.push(Hit {
                    reading,
                    entries,
                    more: !m.next.is_empty(),
                });
            }
            Step {
                hits,
                cursor: adv.cursor,
                exhausted: adv.exhausted,
            }
        } else {
            self.inline_step(&stem, unit, budget, page, cursor)
        }
    }
    fn inline_step(
        &self,
        stem: &str,
        unit: Constraint<'_>,
        budget: usize,
        page: usize,
        cursor: usize,
    ) -> Step {
        let rows = &self.index.inline;
        let mut hits = Vec::new();
        let mut add = |full: String, terminal: bool| {
            let deep = format!("{full} ");
            let more = !terminal
                && rows
                    .range(deep.clone()..)
                    .next()
                    .is_some_and(|(k, _)| k.starts_with(&deep));
            if more || rows.contains_key(&full) {
                let entries = rows
                    .get(&full)
                    .into_iter()
                    .flatten()
                    .take(page)
                    .cloned()
                    .collect();
                hits.push(Hit {
                    reading: full,
                    entries,
                    more,
                });
            }
        };
        let (cursor, exhausted) = match unit {
            Constraint::Exact(u) => {
                add(format!("{stem}{u}"), false);
                (1, true)
            }
            Constraint::Set(units) => {
                let end = cursor.saturating_add(budget).min(units.len());
                for u in units.get(cursor..end).unwrap_or_default() {
                    add(format!("{stem}{u}"), false);
                }
                (end, end == units.len())
            }
            Constraint::Prefix(prefix) => {
                let start = format!("{stem}{prefix}");
                let mut keys = rows
                    .range(start.clone()..)
                    .take_while(|(k, _)| k.starts_with(&start))
                    .skip(cursor);
                let mut end = cursor;
                for (k, _) in keys.by_ref().take(budget) {
                    end += 1;
                    if !k[stem.len()..].contains(' ') {
                        add(k.clone(), true)
                    }
                }
                (end, keys.next().is_none())
            }
        };
        Step {
            hits,
            cursor,
            exhausted,
        }
    }
    /// Score-ordered initials bucket scan with resume, shared by both views.
    pub(crate) fn initials_scan<'a>(
        &'a self,
        key: &str,
        skip: usize,
        budget: usize,
        check: impl FnMut(&str) -> bool,
        mut emit: impl FnMut(&'a str, &'a str, f64),
    ) -> (usize, bool) {
        if let Some(main) = self.views.get("phonetic") {
            return main.initials_scan(key, skip, budget, check, emit);
        }
        let Some(rows) = self.index.postings.get(key) else {
            return (0, true);
        };
        let mut check = check;
        let mut scanned = 0;
        for (k, i) in rows.iter().skip(skip).take(budget) {
            scanned += 1;
            if check(k) {
                let (word, score) = &self.index.inline[k][*i];
                emit(k, word, *score);
            }
        }
        (scanned, skip.saturating_add(scanned) >= rows.len())
    }
    pub fn lookup<'a>(&'a self, key: &str, mut found: impl FnMut(Entry<'a>)) -> bool {
        let Some(main) = self.views.get("phonetic") else {
            if let Some((k, rows)) = self.index.inline.get_key_value(key) {
                for (v, w) in rows {
                    found(Entry {
                        reading: k,
                        word: v,
                        frequency: *w,
                    })
                }
            }
            let prefix = format!("{key} ");
            return self
                .index
                .inline
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(k, _)| k.starts_with(&prefix));
        };
        let mut i = main.lower(key);
        while let Some((next, k, v, w)) = main.row(i) {
            if k != key {
                break;
            }
            found(Entry {
                reading: k,
                word: v,
                frequency: w,
            });
            i = next
        }
        main.row(i).is_some_and(|(_, k, _, _)| {
            k.strip_prefix(key)
                .is_some_and(|tail| tail.starts_with(' '))
        })
    }
}
