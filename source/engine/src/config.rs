use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};
fn vocabulary(raw: &str) -> Option<BTreeMap<String, String>> {
    serde_json::from_str::<BTreeMap<String, String>>(raw)
        .ok()
        .filter(|m| {
            m.len() <= crate::pack::MAX_PHRASES
                && m.iter().all(|(k, v)| crate::pack::valid_phrase(k, v))
        })
}
type Result<T> = std::result::Result<T, i32>;
pub const PREPARING: i32 = 12;

pub type Table = BTreeMap<String, Vec<(String, f64)>>;
pub type Entries = BTreeMap<String, Vec<(String, String)>>;
#[derive(Debug, PartialEq, Clone)]
pub struct Options {
    pub phrases: Arc<Entries>,
    pub extensions: Arc<serde_json::Value>,
    pub revision: Arc<String>,
    pub original: inkflow_project_data::pipeline::Rules,
    pub rules: inkflow_project_data::pipeline::Rules,
    pub scopes: Arc<BTreeMap<String, inkflow_project_data::pipeline::Rules>>,
    pub packs: Arc<PackIndex>,
    pub scheme: String,
    pub project: String,
    pub program: String,
    pub values: serde_json::Value,
    pub routes: Arc<serde_json::Value>,
    pub theme: String,
    pub learning_id: String,
    pub sources: u32,
    pub supports_mixed: bool,
    pub supports_learning: bool,
    pub use_entries: bool,
    pub traditional: bool,
    pub count: u32,
    pub chinese: bool,
    pub inline: bool,
    pub vocabulary: Arc<BTreeMap<String, String>>,
    pub mixed: bool,
    pub learning: bool,
    pub plugin_learning: bool,
    pub split: bool,
    pub lookup_object: Option<(String, serde_json::Value)>,
    pub request: Option<(serde_json::Value, String)>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            extensions: Default::default(),

            phrases: Default::default(),
            revision: Default::default(),
            original: Default::default(),
            scheme: String::new(),
            project: String::new(),
            program: String::new(),
            values: Default::default(),
            routes: Default::default(),
            theme: String::new(),
            learning_id: String::new(),
            sources: 0,
            supports_mixed: true,
            supports_learning: true,
            use_entries: true,
            traditional: false,
            rules: Default::default(),
            scopes: Default::default(),
            packs: Arc::default(),
            count: 5,
            chinese: true,
            inline: true,
            vocabulary: Default::default(),
            mixed: true,
            learning: false,
            plugin_learning: false,
            split: true,
            lookup_object: None,
            request: None,
        }
    }
}

impl Options {
    pub fn parse(input: &str, preview: bool) -> Option<Self> {
        let mut fields = HashMap::new();
        for line in input.lines() {
            let (key, value) = line.split_once('=')?;
            if fields.insert(key, value).is_some() {
                return None;
            }
        }
        let flag = |s: &str| match s {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        };
        let mut o = Self::default();
        let scheme = fields.remove("scheme")?;
        o.scheme = scheme.to_owned();
        let count = fields.remove("count")?;
        o.count = count.parse().ok()?;
        if !(1..=crate::session::MAX_CANDIDATES as u32).contains(&o.count)
            || o.count.to_string() != count
        {
            return None;
        }
        o.traditional = match fields.remove("output_script")? {
            "simplified" => false,
            "traditional" => true,
            _ => return None,
        };
        o.chinese = flag(fields.remove("chinese")?)?;
        o.inline = flag(fields.remove("inline")?)?;
        o.split = flag(fields.remove("split")?)?;
        o.mixed = flag(fields.remove("mixed")?)?;
        o.learning = flag(fields.remove("learning")?)? && !preview;
        if preview && (fields.contains_key("extensions") || fields.contains_key("pipeline")) {
            return None;
        }
        if let Some(raw) = fields.remove("extensions") {
            o.extensions = Arc::new(serde_json::from_str(raw).ok()?);
        }
        if let Some(raw) = fields.remove("pipeline") {
            let scopes = serde_json::from_str::<serde_json::Value>(raw).ok()?;
            for (app, rules) in scopes.as_object()? {
                Arc::make_mut(&mut o.scopes).insert(
                    app.clone(),
                    inkflow_project_data::pipeline::compile(rules).ok()?,
                );
            }
        }
        if let Some(routes) = fields.remove("scheme_objects") {
            if preview || fields.contains_key("profiles") {
                return None;
            }
            o.routes = Arc::new(serde_json::from_str(routes).ok()?);
            let items = o.routes["items"].as_object()?;
            if items.len() > 64 {
                return None;
            }
            for (id, item) in items {
                let object = &item["object"];
                if !inkflow_project_data::valid_id(id)
                    || item["id"] != *id
                    || !inkflow_project_data::digest_id(item["version"].as_str()?)
                    || !inkflow_project_data::digest_id(object["sha256"].as_str()?)
                    || !(1..=1_000_000).contains(&object["size"].as_u64()?)
                    || !item["executable"].is_boolean()
                    || item["base"].as_str()?.is_empty()
                    || ["module", "table", "layout", "readings", "spelling"]
                        .iter()
                        .any(|key| item.get(*key).is_some())
                    || inkflow_project_data::schemes::CATALOG
                        .profiles
                        .contains_key(id)
                {
                    return None;
                }
                inkflow_project_data::schemes::option_values(item).ok()?;
            }
        } else if let Some(routes) = fields.remove("profiles") {
            o.routes = Arc::new(serde_json::from_str(routes).ok()?);
            if o.routes.get("active").is_some() {
                return None;
            }
            for (id, item) in o.routes["items"].as_object()? {
                let mut definition = item.clone();
                definition.as_object_mut()?.remove("version")?;
                inkflow_project_data::schemes::validate(&definition).ok()?;
                if definition["id"] != *id
                    || inkflow_project_data::schemes::CATALOG
                        .profiles
                        .contains_key(id)
                    || item["version"] != inkflow_project_data::digest_json(&definition)
                {
                    return None;
                }
                if preview && definition.get("module").is_some() {
                    return None;
                }
            }
        }
        if !o.scheme.is_empty()
            && !inkflow_project_data::schemes::CATALOG
                .profiles
                .contains_key(&o.scheme)
            && !o.routes["items"][&o.scheme].is_object()
        {
            return None;
        }
        o.vocabulary = Arc::new(vocabulary(fields.remove("vocabulary")?)?);
        o.phrases = Arc::new(
            o.vocabulary
                .iter()
                .map(|(k, v)| (k.clone(), vec![(v.clone(), "phrase".into())]))
                .collect(),
        );
        o.packs = Arc::new(PackIndex::parse(
            fields.remove("packs")?,
            fields.remove("pack_scopes")?,
        )?);
        fields.is_empty().then_some(o)
    }
    pub fn route(&mut self, app: &str) -> Result<()> {
        self.rules = self
            .scopes
            .get(app)
            .or_else(|| self.scopes.get(""))
            .cloned()
            .unwrap_or_default();
        let route = &self.routes["bindings"][app];
        self.theme = route["theme"].as_str().unwrap_or_default().to_owned();
        if let Some(id) = route["scheme"].as_str() {
            self.scheme = id.into();
        }
        let id = self.scheme.as_str();
        if id.is_empty() {
            return Ok(());
        }
        let item = descriptor(&self.routes, id);
        if item["id"] != id {
            return Err(2);
        }
        self.values = inkflow_project_data::schemes::effective_values(item, &route["values"])
            .map_err(|_| 2)?;
        for (name, spec) in item["options"].as_object().into_iter().flatten() {
            match spec["target"].as_str() {
                Some("mixed") => self.mixed = self.values[name] == true,
                Some("split") => self.split = self.values[name] == true,
                Some("punctuation") => self.chinese = self.values[name] == true,
                _ => {}
            }
        }
        self.project = id.into();
        self.scheme = item["base"].as_str().ok_or(2)?.into();
        self.program = version(item);
        let install = self.routes["sharing"][&self.project]["group"]
            .as_str()
            .or_else(|| self.routes["installs"][&self.project].as_str())
            .unwrap_or(&self.project);
        self.learning_id = if item["preference"]["scope"] == "application" {
            format!(
                "{}/{}",
                install,
                inkflow_project_data::resources::digest(app.as_bytes())
            )
        } else {
            install.into()
        };
        self.supports_mixed =
            inkflow_project_data::schemes::capabilities(&self.scheme, item)["mixed"] == true;
        self.supports_learning =
            inkflow_project_data::schemes::capabilities(&self.scheme, item)["learning"] == true;
        self.use_entries = item["use_entries"].as_bool().unwrap_or(true);
        Ok(())
    }
    pub fn effective(self, personal_allowed: bool, app: &str, live: bool) -> Result<Self> {
        let mut opt = self;
        opt.route(app)?;
        let allow_preferences = personal_allowed
            && live
            && opt.learning
            && opt.rules.iter().any(|r| r.action == "prefer");
        let mut opt = opt.for_input(personal_allowed);
        opt.plugin_learning = allow_preferences;
        if !live {
            opt.learning = false;
        }

        if opt.rules.iter().any(|r| r.action == "no_learning") {
            opt.learning = false;
            opt.plugin_learning = false;
        }
        if opt.use_entries {
            opt.sources = opt.packs.mask(
                app,
                if opt.project.is_empty() {
                    &opt.scheme
                } else {
                    &opt.project
                },
            );
        }
        opt.original = opt.rules.clone();
        Ok(opt)
    }
    pub fn for_input(mut self, personal_allowed: bool) -> Self {
        if personal_allowed {
            self.mixed &= self.supports_mixed;
            self.learning &= self.supports_learning;
        } else {
            let item = self.definition();
            if item["executable"] == true || item.get("module").is_some() {
                self.scheme.clear();
                self.project.clear();
                self.program.clear();
            }
            self.rules = Default::default();
            self.scopes = Default::default();
            self.extensions = Default::default();
            self.theme.clear();
            self.phrases = Default::default();
            self.mixed &= self.supports_mixed;
            self.learning_id.clear();
            self.use_entries = false;
            self.learning = false;
            self.packs = Default::default();
            self.vocabulary = Default::default();
        }
        self
    }
}

/// Source numbers are local to this immutable configuration. A session keeps
/// only a mask, so switching fields never copies the dictionary or its index.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PackIndex {
    global: u32,
    specific: u32,
    schemes: HashMap<String, u32>,
    by_app: HashMap<String, u32>,
    rows: BTreeMap<u32, Arc<Entries>>,
    initials: BTreeMap<u32, std::collections::BTreeSet<char>>,
}

impl PackIndex {
    pub fn initial(&self, app: &str, scheme: &str) -> String {
        let mask = self.mask(app, scheme);
        self.initials
            .iter()
            .filter(|(id, _)| **id & mask != 0)
            .flat_map(|(_, s)| s.iter().copied())
            .collect()
    }
    pub fn mask(&self, app: &str, scheme: &str) -> u32 {
        (self.global | self.by_app.get(app).copied().unwrap_or_default())
            & (!self.specific | self.schemes.get(scheme).copied().unwrap_or_default())
    }

    fn parse(raw: &str, scopes: &str) -> Option<Self> {
        use crate::pack::{MAX_ENTRIES, applications, valid_entry};
        let packs = serde_json::from_str::<BTreeMap<String, serde_json::Value>>(raw).ok()?;
        let scopes = serde_json::from_str::<BTreeMap<String, serde_json::Value>>(scopes).ok()?;
        if packs.len() > 32 || scopes.keys().any(|name| !packs.contains_key(name)) {
            return None;
        }
        let mut index = Self::default();
        let mut remaining = MAX_ENTRIES;
        for (n, (name, pack)) in packs.into_iter().enumerate() {
            if !crate::pack::valid_name(&name)
                || pack.as_object()?.len() != 2 + usize::from(pack.get("scheme").is_some())
            {
                return None;
            }
            let enabled = pack["enabled"].as_bool()?;
            let source = 1u32 << n;
            if let Some(target) = pack.get("scheme") {
                let id = target
                    .as_str()
                    .filter(|s| inkflow_project_data::valid_id(s))?;
                *index.schemes.entry(id.into()).or_default() |= source;
                index.specific |= source;
            }
            if let Some(scope) = scopes.get(&name) {
                let apps = applications(scope)?;
                if scope["applications"] != serde_json::json!(apps) {
                    return None;
                }
                for app in apps {
                    *index.by_app.entry(app.to_owned()).or_default() |= source;
                }
            } else {
                index.global |= source;
            }
            let entries = pack["entries"].as_array()?;
            if entries.is_empty() {
                return None;
            }
            remaining = remaining.checked_sub(entries.len())?;
            let mut unique = HashSet::new();
            for pair in entries {
                let (key, word) = (pair[0].as_str()?, pair[1].as_str()?);
                if pair.as_array()?.len() != 2
                    || !valid_entry(key, word)
                    || !unique.insert((key, word))
                {
                    return None;
                }
                if enabled {
                    index
                        .initials
                        .entry(source)
                        .or_default()
                        .insert(key.chars().next()?);
                    Arc::make_mut(index.rows.entry(source).or_default())
                        .entry(key.into())
                        .or_default()
                        .push((
                            word.into(),
                            if index.specific & source != 0 {
                                "raw_pack"
                            } else {
                                "pack"
                            }
                            .into(),
                        ));
                }
            }
        }
        Some(index)
    }
}

fn descriptor<'a>(routes: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
    inkflow_project_data::schemes::CATALOG
        .profiles
        .get(id)
        .unwrap_or(&routes["items"][id])
}
fn version(item: &serde_json::Value) -> String {
    item["version"].as_str().unwrap_or_default().into()
}
impl Options {
    pub(crate) fn definition(&self) -> &serde_json::Value {
        descriptor(&self.routes, &self.project)
    }
    pub fn domain(&self) -> String {
        if self.project.is_empty() {
            format!("scheme/{}/{}", self.scheme, self.traditional)
        } else {
            format!(
                "scheme/{}/{}/{}/{}/{}",
                self.learning_id,
                self.scheme,
                self.traditional,
                self.definition()["learning_version"]
                    .as_str()
                    .unwrap_or("1"),
                self.definition()["word_code"]
            )
        }
    }
    pub fn initial_defaults() -> Self {
        Self {
            scheme: inkflow_project_data::schemes::CATALOG.default.clone(),
            ..Self::default()
        }
    }
    pub fn prefetch<H: crate::session::Host>(&self, app: &str, host: &H) {
        let id = self.routes["bindings"][app]["scheme"]
            .as_str()
            .unwrap_or(&self.scheme);
        let item = descriptor(&self.routes, id);
        let resources = host.resources();
        if inkflow_project_data::schemes::needs_lexicon(item["base"].as_str().unwrap_or(id)) {
            let _ = resources.prefetch();
        }
        // Warm only the selected data objects. No scripts, learning or model
        // inference on focus. Opening the editor still verifies the descriptor.
        if let Some(object) = item.get("object") {
            let _ = resources.program(true, || host.open_object(object), item);
        }
        for meta in active_models(item).into_iter().flatten() {
            let _ = resources.ngram(true, || host.open_object(meta), meta);
        }
    }
    pub(crate) fn request(
        &mut self,
        lookup: Option<&serde_json::Value>,
        prefix: String,
    ) -> Result<()> {
        self.learning = false;
        self.plugin_learning = false;
        self.use_entries = false;
        // A temporary lookup never inherits the active scheme's model.
        // Preserve only the requested mapping. A temporary lookup cannot run the current scheme's module.
        self.lookup_object = lookup
            .and_then(|v| v["resource"].as_str())
            .filter(|name| {
                inkflow_project_data::schemes::LEXICAL.contains(name) && *name != "phonetic"
            })
            .and_then(|name| {
                self.definition()
                    .get(name)
                    .map(|meta| (name.to_owned(), meta.clone()))
            });
        self.project.clear();
        self.program.clear();
        self.values = Default::default();
        self.scheme.clear();
        if let Some(id) = lookup.and_then(|v| v["scheme"].as_str()) {
            let item = descriptor(&self.routes, id);
            if item["allow_temporary"] != true {
                return Err(2);
            }
            self.scheme = item["base"].as_str().ok_or(2)?.into();
            self.project = id.into();
            self.program = version(item);
            self.values = inkflow_project_data::schemes::option_values(item).map_err(|_| 2)?;
        } else {
            self.request = Some((lookup.cloned().unwrap_or_default(), prefix));
        }
        Ok(())
    }
    pub fn open<H: crate::session::Host>(&self, host: &H) -> Result<crate::Composition> {
        let descriptor = if self.project.is_empty() && self.request.is_none() {
            inkflow_project_data::schemes::CATALOG
                .profiles
                .get(&self.scheme)
                .ok_or(2)?
        } else {
            self.definition()
        };
        if !host.permits_algorithm()
            && (descriptor["executable"] == true || descriptor.get("module").is_some())
        {
            return Err(2);
        }
        if let Some((name, meta)) = &self.lookup_object {
            let mut dictionary = Arc::new(crate::Verified::default()).map().map_err(|_| 2)?;
            let view = host
                .resources()
                .index(host.live(), || host.open_object(meta), meta)?;
            dictionary.bind(name, view, meta)?;
            return self.editor(Some(Arc::new(dictionary)), descriptor, None, [None, None]);
        }
        let dict = (inkflow_project_data::schemes::needs_lexicon(&self.scheme)
            || self
                .request
                .as_ref()
                .is_some_and(|(v, _)| v.get("resource").is_some()))
        .then(|| host.resources().lexicon(host.live()))
        .transpose()?;
        let program = descriptor
            .get("object")
            .map(|obj| {
                host.resources()
                    .program(host.live(), || host.open_object(obj), descriptor)
            })
            .transpose()?;
        let item = program.as_ref().map_or(descriptor, |p| &p.definition);
        let dict = if self.scheme == "inline" {
            Some(match program.as_ref().and_then(|p| p.inline.clone()) {
                Some(d) => d,
                None => crate::Dictionary::inline(item).map_err(|_| 2)?,
            })
        } else {
            dict
        };
        let mut dict = dict;
        for role in inkflow_project_data::schemes::LEXICAL {
            if let Some(meta) = item.get(role) {
                let view = host
                    .resources()
                    .index(host.live(), || host.open_object(meta), meta)?;
                Arc::make_mut(dict.as_mut().ok_or(2)?).bind(role, view, meta)?;
            }
        }
        let index = item
            .get("index")
            .map(|v| {
                host.resources()
                    .index(host.live(), || host.open_object(v), v)
            })
            .transpose()?;
        let reverse = item
            .get("reverse")
            .map(|v| {
                host.resources()
                    .index(host.live(), || host.open_object(v), v)
            })
            .transpose()?;
        // Only an explicit sentence search opens the model; direct, raw and
        // temporary lookups never load it. Verification is asynchronous.
        let models = if self.request.is_none() {
            let [pair, triple] = active_models(item).map(|entry| {
                entry.map(|meta| host.resources().ngram(host.live(), || host.open_object(meta), meta)).transpose()
            });
            [pair?, triple?]
        } else {
            [None, None]
        };
        let prefs = self
            .learning
            .then(|| host.preferences(&self.domain(), item["create_words"] == true))
            .transpose()?;
        let module = item["module"]
            .as_str()
            .map(|code| host.resources().modules.get(code, host.live()))
            .transpose()?;
        let mut editor = self.editor(dict, item, program.as_deref(), models)?;
        editor.direct |= module.is_some() && self.scheme == "raw";
        editor.module = module;
        editor.paged = index.is_some()
            && self.scheme == "table"
            && item["search"] == "direct"
            && item["scoring"] == "frequency"
            && !editor.learn_table
            && !editor.prefix_search
            && !editor.create_words
            && editor.module.is_none()
            && editor.project_table.is_empty()
            && editor.entries.iter().all(|e| e.is_empty())
            && self.rules.is_empty();
        editor.index = index;
        editor.reverse = reverse;
        if let Some(mut prefs) = prefs {
            if !editor.preferences_enabled {
                Arc::make_mut(&mut prefs).retain(|(k, _), _| k.starts_with('\0'));
            }
            editor.preferences = prefs;
        }
        Ok(editor)
    }
    fn editor(
        &self,
        dict: Option<Arc<crate::Dictionary>>,
        item: &serde_json::Value,
        program: Option<&crate::resources::Program>,
        models: [Option<Arc<crate::resources::Ngram>>; 2],
    ) -> Result<crate::Composition> {
        let opt = self;
        let assembly = crate::composition::algorithms::Assembly::bind(opt, dict.as_ref(), item, models)?;
        let mut editor = crate::Composition::new(opt.count, opt.chinese, dict.clone(), assembly);
        editor.token_modes = item["requires"]
            .as_array()
            .is_some_and(|v| v.iter().any(|s| s == "spelling-v1"));
        editor.direct = opt.request.as_ref().is_some_and(|(v, _)| v.is_null());
        editor.traditional = opt.traditional;
        editor.punctuation = dict.is_some() && opt.request.is_none();
        for rule in opt.rules.iter().filter(|r| r.action == "lexeme") {
            editor.table.entry(rule.from.clone()).or_default().push((
                rule.to.clone(),
                rule.weight as f64,
                format!("plugin.{}", rule.owner),
            ));
        }
        if !opt.project.is_empty() {
            if let Some(pin) = item["lexicon"].as_str()
                && dict.as_ref().is_none_or(|d| d.digest() != pin)
            {
                return Err(2);
            }
            editor.reverse_key = item["reverse_key"].as_str().unwrap_or_default().into();
            editor.ends = item["ends"].as_str().unwrap_or_default().into();
            editor.suffix = item["suffix"].as_str().unwrap_or_default().into();
            editor.initial = program.map_or_else(
                || inkflow_project_data::schemes::initial(item),
                |p| p.initial.clone(),
            );
            editor.auto_commit = item["auto_commit"] == true;
            editor.project_table = match program {
                Some(program) => program.table.clone(),
                None => load_table(item)?,
            };
            editor.max_code = item["max_code"].as_u64().map(|x| x as usize);
            editor.overflow = item["overflow"] == "commit";
            editor.prefix_search = item["prefix_search"] == true;
            editor.create_words = opt.learning && item["create_words"] == true;
            editor.learn_table = opt.learning && item["personal"] == true;
            editor.options = self.values.clone();
            editor.word_code = item["word_code"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_u64().map(|n| n as usize))
                .collect();
            editor.threshold = item["preference"]["threshold"].as_i64().unwrap_or(1) as i32;
            editor.preference_cap = item["preference"]["cap"].as_i64().unwrap_or(5) as i32;
            editor.boost = item["preference"]["boost"].as_f64().unwrap_or(3.);
            editor.decisions = item["decisions"].clone();
            for (key, slot) in inkflow_project_data::schemes::bindings(item, &self.values) {
                if let Some(pos) = inkflow_project_data::schemes::position(key) {
                    editor.positions.insert(pos, slot);
                } else if let Some(c) = key.chars().next() {
                    editor.keys.insert(c, slot);
                }
            }
            for (key, spec) in item["options"].as_object().into_iter().flatten() {
                let value = &self.values[key];
                match spec["target"].as_str() {
                    Some("preferences") => editor.preferences_enabled = value == true,
                    Some("creation") => editor.create_words &= value == true,
                    Some("confirm") => editor.confirm = value.as_str().ok_or(2)?.into(),
                    Some("invalid") => editor.retain_invalid = value == "retain",
                    Some("auto_commit") => editor.auto_commit = value == true,
                    Some("prefix_search") => editor.prefix_search = value == true,
                    Some("max_code") => editor.max_code = Some(value.as_u64().ok_or(2)? as usize),
                    _ => {}
                }
            }
        }
        if let Some(d) = dict.filter(|_| opt.request.is_none()) {
            editor.continuation = d.continuation(&opt.scheme).cloned().unwrap_or_default();
            for c in item["layout"]
                .as_object()
                .into_iter()
                .flat_map(|m| m.keys().map(String::as_str))
                .chain(
                    item["spelling"]["rules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r["code"].as_str()),
                )
                .flat_map(|s| s.chars())
                .filter(|c| !c.is_alphabetic())
            {
                if !editor.continuation.contains(c) {
                    editor.continuation.push(c)
                }
            }
        }
        if item["groups"].is_object() {
            editor.punctuation = false;
            editor.continuation = editor.initial.clone();
            if let Some(sep) = item["separator"].as_str() {
                editor.continuation.push_str(sep);
            }
        }
        if opt.use_entries {
            editor.entries.push(opt.phrases.clone());
            editor.entries.extend(
                opt.packs
                    .rows
                    .iter()
                    .filter(|(mask, _)| **mask & opt.sources != 0)
                    .map(|(_, rows)| rows.clone()),
            );
        }
        Ok(editor)
    }
}

pub(crate) fn load_table(item: &serde_json::Value) -> Result<Arc<Table>> {
    let mut table = Table::new();
    for row in item["table"].as_array().into_iter().flatten() {
        table
            .entry(row[0].as_str().ok_or(2)?.into())
            .or_default()
            .push((row[1].as_str().ok_or(2)?.into(), row[2].as_f64().ok_or(2)?));
    }
    for items in table.values_mut() {
        items.sort_by(|a, b| b.1.total_cmp(&a.1))
    }
    Ok(Arc::new(table))
}


fn active_models(item: &serde_json::Value) -> [Option<&serde_json::Value>; 2] {
    [("bigram", "scale"), ("trigram", "trigram_scale")].map(|(role, scale)| {
        if item["search"] == "sentence" && item["sentence"][scale].as_f64() != Some(0.0) {
            item.get(role)
        } else {
            None
        }
    })
}
