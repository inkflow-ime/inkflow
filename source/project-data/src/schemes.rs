//! Pure scheme descriptors. No evaluation during validation or listing.
use serde_json::{Value as V, json};
use std::{collections::BTreeMap, sync::LazyLock};

pub struct Catalog {
    pub profiles: BTreeMap<String, V>,
    pub default: String,
}
pub static DISTRIBUTION: LazyLock<V> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../engine/schemes.json")).unwrap());
pub static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    let mut profiles = BTreeMap::new();
    for item in DISTRIBUTION["schemes"].as_array().unwrap() {
        validate(item).expect("invalid distribution scheme");
        let id = item["id"].as_str().unwrap().to_owned();
        assert!(profiles.insert(id, item.clone()).is_none());
    }
    let default = DISTRIBUTION["default"].as_str().unwrap().to_owned();
    assert!(default.is_empty() || profiles.contains_key(&default));
    Catalog { default, profiles }
});
fn phonetic(base: &str) -> bool {
    base == "inline" || needs_lexicon(base)
}
fn initials(base: &str) -> bool {
    DISTRIBUTION["layouts"][base]["initials"] == true
}
/// Abbreviation rules make the initials parse policy available on any phonetic
/// layout, not only the official ones flagged in the distribution.
fn abbreviations(item: &V) -> bool {
    item["spelling"]["rules"]
        .as_array()
        .is_some_and(|a| a.iter().any(|r| r["kind"] == "abbreviation"))
}
fn initials_allowed(base: &str, item: &V) -> bool {
    phonetic(base) && (initials(base) && item.get("groups").is_none() || abbreviations(item))
}
pub const MAX_SPELLING_RULES: usize = 4096;
pub const MAX_RULE_READINGS: usize = 1024;
pub const MAX_TOTAL_READINGS: usize = 65536;
pub const MAX_SPELLING_BYTES: usize = 262144;
pub const MAX_NEIGHBOR_PAIRS: usize = 512;
/// Bounded routing summary of a spelling body; the full rules live in the
/// verified scheme object, never in the configuration snapshot.
pub fn spelling_summary(item: &V) -> V {
    let spelling = &item["spelling"];
    json!({
        "options": spelling["rules"].as_array().into_iter().flatten().filter_map(|r|r["option"].as_str()).collect::<std::collections::BTreeSet<_>>(),
        "rules": spelling["rules"].as_array().map_or(0, Vec::len),
        "completion": spelling["completion"] == true,
        "correction": spelling["correction"] == true,
    })
}
fn spell_option(item: &V, id: &str) -> bool {
    item["options"][id]["type"] == "boolean"
}
fn validate_spelling(
    source: &V,
    syllables: Option<&std::collections::HashSet<&str>>,
) -> Result<(), &'static str> {
    let m = source.as_object().unwrap();
    let base = source["base"].as_str().unwrap();
    let Some(sp) = m.get("spelling") else {
        return Ok(());
    };
    if !phonetic(base) {
        return Err("incompatible_spelling");
    }
    let obj = sp.as_object().ok_or("invalid_spelling")?;
    if !obj.keys().all(|k| {
        matches!(
            k.as_str(),
            "rules" | "completion" | "correction" | "neighbors"
        )
    }) || serde_json::to_vec(sp).is_ok_and(|b| b.len() > MAX_SPELLING_BYTES)
    {
        return Err("invalid_spelling");
    }
    for key in ["completion", "correction"] {
        if obj.get(key).is_some_and(|v| !v.is_boolean()) {
            return Err("invalid_spelling");
        }
    }
    let groups = source["groups"].as_object();
    let code_char = |c: char| {
        groups.map_or_else(
            || c.is_ascii_lowercase(),
            |g| {
                let mut buf = [0u8; 4];
                g.contains_key(c.encode_utf8(&mut buf))
            },
        )
    };
    let mut seen = std::collections::HashSet::new();
    let mut per_code = BTreeMap::<&str, usize>::new();
    let mut total = 0usize;
    let mut exact_conflict = obj.get("completion") == Some(&V::Bool(true))
        || obj.get("correction") == Some(&V::Bool(true));
    if let Some(rules) = obj.get("rules") {
        let rules = rules
            .as_array()
            .filter(|a| a.len() <= MAX_SPELLING_RULES)
            .ok_or("spelling_limit")?;
        for rule in rules {
            let r = rule.as_object().ok_or("invalid_spelling")?;
            if !r
                .keys()
                .all(|k| matches!(k.as_str(), "code" | "kind" | "readings" | "cost" | "option"))
            {
                return Err("invalid_spelling");
            }
            let code = rule["code"]
                .as_str()
                .filter(|s| {
                    (1..=64).contains(&s.len())
                        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
                        && !s.contains(source["separator"].as_str().unwrap_or("'"))
                        && (base == "inline" || s.chars().all(code_char))
                })
                .ok_or("invalid_spelling")?;
            let kind = rule["kind"].as_str().ok_or("invalid_spelling")?;
            if !matches!(kind, "alias" | "abbreviation" | "fuzzy" | "correction")
                || !seen.insert((code, kind))
            {
                return Err("spelling_conflict");
            }
            let cost = rule["cost"].as_f64().ok_or("invalid_spelling")?;
            if !cost.is_finite() || !(0.0..=100.0).contains(&cost) {
                return Err("invalid_spelling");
            }
            if kind != "alias" || cost > 0.0 {
                exact_conflict = true;
            }
            if let Some(option) = r.get("option") {
                if !option.as_str().is_some_and(|id| spell_option(source, id)) {
                    return Err("invalid_spelling");
                }
            }
            let readings = rule["readings"]
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= MAX_RULE_READINGS)
                .ok_or("spelling_limit")?;
            let mut unique = std::collections::HashSet::new();
            for target in readings {
                let t = target
                    .as_str()
                    .filter(|s| {
                        (1..=64).contains(&s.len())
                            && !s.chars().any(|c| c.is_control() || c.is_whitespace())
                            && (base == "inline" || s.bytes().all(|b| b.is_ascii_lowercase()))
                    })
                    .ok_or("invalid_spelling")?;
                if !unique.insert(t) {
                    return Err("spelling_conflict");
                }
                if syllables.is_some_and(|set| !set.contains(t)) {
                    return Err("unknown_syllable");
                }
            }
            total += readings.len();
            let n = per_code.entry(code).or_insert(0);
            *n += readings.len();
            if total > MAX_TOTAL_READINGS || *n > MAX_RULE_READINGS {
                return Err("spelling_limit");
            }
        }
    }
    if let Some(pairs) = obj.get("neighbors") {
        let pairs = pairs
            .as_array()
            .filter(|a| a.len() <= MAX_NEIGHBOR_PAIRS)
            .ok_or("spelling_limit")?;
        let mut unique = std::collections::HashSet::new();
        for pair in pairs {
            let arr = pair
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or("invalid_spelling")?;
            let (Some(a), Some(b)) = (arr[0].as_str(), arr[1].as_str()) else {
                return Err("invalid_spelling");
            };
            let valid_key = |s: &str| {
                s.chars().count() == 1
                    && !s.chars().any(|c| c.is_control() || c.is_whitespace())
                    && !s.contains(source["separator"].as_str().unwrap_or("'"))
                    && (base == "inline" || s.chars().all(code_char))
            };
            if !valid_key(a)
                || !valid_key(b)
                || a == b
                || !unique.insert(if a < b { (a, b) } else { (b, a) })
            {
                return Err("invalid_spelling");
            }
        }
    }
    if source["parser"] == "exact" && exact_conflict {
        return Err("spelling_conflict");
    }
    Ok(())
}
pub fn capabilities(base: &str, item: &V) -> V {
    let phonetic = phonetic(base);
    let mixed =
        (needs_lexicon(base) || item.get("terms").is_some() || item.get("english").is_some())
            && item["sources"]
                .as_array()
                .is_none_or(|a| a.iter().any(|v| v == "terms" || v == "english"));
    json!({"mixed":mixed,"learning":item["personal"].as_bool().unwrap_or(phonetic),"output_script":needs_lexicon(base)||item.get("traditional").is_some(),"entries":!base.is_empty() && item["use_entries"]!=false})
}
/// Native sources for the composable path. A raw module needs no native source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Pinyin,
    Initials,
    Terms,
    English,
    Table,
    Emoji,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parser {
    Tolerant,
    Exact,
    Raw,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Search {
    Direct,
    Sentence,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Score {
    Frequency,
    Length,
}
#[derive(Clone, Debug)]
pub struct Plan {
    pub parser: Parser,
    pub search: Search,
    pub score: Score,
    pub personal: bool,
    pub sources: Vec<Source>,
}
impl Plan {
    pub fn defaults(base: &str) -> Self {
        use Source::*;
        let mut sources = if base == "raw" {
            vec![]
        } else if base == "table" {
            vec![Table]
        } else if base == "inline" {
            vec![Pinyin]
        } else {
            vec![Pinyin, Terms, Emoji]
        };
        if initials(base) {
            sources.push(Initials)
        }
        Self {
            parser: if matches!(base, "raw" | "table") {
                Parser::Raw
            } else {
                Parser::Tolerant
            },
            search: Search::Sentence,
            score: Score::Frequency,
            personal: phonetic(base),
            sources,
        }
    }
    pub fn resolve(item: &V) -> Result<Self, &'static str> {
        use Source::*;
        let base = item["base"].as_str().ok_or("missing_layout")?;
        let table = item.get("table").is_some() || item.get("index").is_some();
        let phonetic = phonetic(base);
        let mut plan = Self::defaults(base);
        plan.search = match item["search"].as_str() {
            Some("sentence") => Search::Sentence,
            Some("direct") => Search::Direct,
            _ => return Err("unknown_search"),
        };
        plan.score = match item["scoring"].as_str() {
            Some("frequency") => Score::Frequency,
            Some("length") => Score::Length,
            _ => return Err("unknown_score"),
        };
        if let Some(p) = item.get("parser") {
            plan.parser = match p.as_str() {
                Some("exact") if phonetic => Parser::Exact,
                Some("tolerant") if phonetic => Parser::Tolerant,
                Some("raw") if !phonetic => Parser::Raw,
                _ => return Err("incompatible_parser"),
            };
        }
        if let Some(p) = item.get("personal") {
            plan.personal = p.as_bool().ok_or("incompatible_preferences")?;
        }
        if item.get("groups").is_some() {
            plan.sources.retain(|s| *s == Pinyin || *s == Table);
        }
        if item.get("sources").is_none() && abbreviations(item) && !plan.sources.contains(&Initials)
        {
            plan.sources.push(Initials);
        }
        if let Some(list) = item.get("sources") {
            plan.sources.clear();
            for id in list.as_array().ok_or("invalid_sources")? {
                let kind = match id.as_str() {
                    Some("pinyin") if phonetic => Pinyin,
                    Some("initials") if initials_allowed(base, item) => Initials,
                    Some("terms")
                        if needs_lexicon(base) || phonetic && item.get("terms").is_some() =>
                    {
                        Terms
                    }
                    Some("english")
                        if needs_lexicon(base) || phonetic && item.get("english").is_some() =>
                    {
                        English
                    }
                    Some("emoji")
                        if needs_lexicon(base) || phonetic && item.get("emoji").is_some() =>
                    {
                        Emoji
                    }
                    Some("table") if table => Table,
                    _ => return Err("incompatible_source"),
                };
                if plan.sources.contains(&kind) {
                    return Err("duplicate_source");
                }
                plan.sources.push(kind);
            }
        } else if table && (phonetic || base == "raw") {
            plan.sources.push(Table)
        }
        if plan.parser == Parser::Exact {
            if item.get("sources").is_some() && plan.sources.contains(&Initials) {
                return Err("spelling_conflict");
            }
            plan.sources.retain(|s| *s != Initials);
        }
        for (name, kind) in [("terms", Terms), ("english", English), ("emoji", Emoji)] {
            if item.get(name).is_some() && !plan.sources.contains(&kind) {
                if item.get("sources").is_some() {
                    return Err("inactive_resource");
                }
                plan.sources.push(kind);
            }
        }
        if plan.sources.contains(&Table) != table || phonetic && !plan.sources.contains(&Pinyin) {
            return Err("missing_source");
        }
        Ok(plan)
    }
}
pub const LEXICAL: [&str; 6] = [
    "phonetic",
    "traditional",
    "radical",
    "english",
    "emoji",
    "terms",
];
pub const TABLES: [&str; 10] = [
    "index",
    "reverse",
    "phonetic",
    "traditional",
    "radical",
    "english",
    "emoji",
    "terms",
    "bigram",
    "trigram",
];
pub fn resource_kind(role: &str) -> &'static str {
    match role {
        "index" | "reverse" => "direct",
        "phonetic" => "phonetic",
        "bigram" => "bigram",
        "trigram" => "trigram",
        _ => "mapping",
    }
}
pub fn needs_lexicon(base: &str) -> bool {
    DISTRIBUTION["layouts"].get(base).is_some()
}
/// Effective native sentence-search budget for the engine: (beam, nbest,
/// scale). Absent fields use the public defaults; scale only applies when a
/// bigram resource is bound.
pub fn sentence_options(item: &V) -> (usize, usize, f64) {
    let sentence = &item["sentence"];
    let beam = sentence["beam"].as_u64().unwrap_or(24) as usize;
    let nbest = sentence["nbest"]
        .as_u64()
        .unwrap_or(beam.min(8) as u64) as usize;
    let scale = sentence["scale"].as_f64().unwrap_or(1.0);
    (beam, nbest, scale)
}
/// Keep routing and permission checks independent of executable code and tables.
/// The reader re-derives this descriptor from the verified object before use.
pub fn descriptor(item: &V, object: V) -> V {
    let mut out = V::Object(
        item.as_object()
            .expect("validated program")
            .iter()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "layout" | "table" | "module" | "readings" | "spelling"
                )
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    if item.get("spelling").is_some() {
        out["spelling_summary"] = spelling_summary(item);
    }
    out["executable"] = V::Bool(item.get("module").is_some());
    out["object"] = object;
    out
}

pub fn initial(item: &V) -> String {
    let mut chars = std::collections::BTreeSet::new();
    chars.extend(
        item["table"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r[0].as_str()?.chars().next()),
    );
    chars.extend(
        item["index"]["initial"]
            .as_str()
            .unwrap_or_default()
            .chars(),
    );
    chars.extend(item["reverse_key"].as_str().unwrap_or_default().chars());
    chars.extend(item["initial"].as_str().unwrap_or_default().chars());
    chars.extend(
        item["layout"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .filter_map(|s| s.chars().next()),
    );
    chars.extend(
        item["groups"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, _)| k.chars().next()),
    );
    chars.extend(
        item["spelling"]["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["code"].as_str()?.chars().next()),
    );
    chars.into_iter().collect()
}
// Portable PC positions common to set-1 and evdev. The dispatcher keeps
// the original platform code for plugin conditions.
pub fn positions() -> impl Iterator<Item = (u16, char)> {
    [
        (2, "1234567890-="),
        (16, "qwertyuiop[]"),
        (30, "asdfghjkl;'"),
        (44, "zxcvbnm,./"),
        (71, "789"),
        (75, "456"),
        (79, "1230"),
    ]
    .into_iter()
    .flat_map(|(start, keys)| {
        keys.chars()
            .enumerate()
            .map(move |(i, c)| (start + i as u16, c))
    })
}
pub fn position(key: &str) -> Option<u16> {
    let n = key.strip_prefix("pos:")?.parse::<u16>().ok()?;
    (positions().any(|(id, _)| id == n) && format!("pos:{n}") == key).then_some(n)
}
pub fn bindings<'a>(item: &'a V, values: &'a V) -> impl Iterator<Item = (&'a str, char)> {
    item["options"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(move |(id, spec)| {
            if spec["type"] != "key" {
                return None;
            }
            Some((values[id].as_str()?, spec["slot"].as_str()?.chars().next()?))
        })
}
pub fn option_values(item: &V) -> Result<V, &'static str> {
    effective_values(item, &V::Null)
}
pub fn effective_values(item: &V, overrides: &V) -> Result<V, &'static str> {
    if !overrides.is_null()
        && overrides
            .as_object()
            .is_none_or(|map| map.keys().any(|k| item["options"].get(k).is_none()))
    {
        return Err("unknown_override");
    }
    let mut out = json!({});
    if let Some(spec) = item.get("options") {
        let map = spec
            .as_object()
            .filter(|m| m.len() <= 32)
            .ok_or("invalid_options")?;
        for (id, o) in map {
            let valid = |v: &V| match o["type"].as_str() {
                Some("key") => v.as_str().is_some_and(|s| {
                    position(s).is_some()
                        || s.chars().count() == 1
                            && !s.chars().any(|c| c.is_whitespace() || c.is_control())
                }),
                Some("boolean") => v.is_boolean(),
                Some("integer") => {
                    matches!((o["minimum"].as_i64(),v.as_i64(),o["maximum"].as_i64()),(Some(a),Some(b),Some(c)) if a<=b && b<=c && c.saturating_sub(a)<=512)
                }
                Some("enum") => o["values"].as_array().is_some_and(|a| {
                    a.len() <= 64
                        && a.iter()
                            .all(|x| x.as_str().is_some_and(|s| !s.is_empty() && s.len() <= 96))
                        && a.contains(v)
                }),
                _ => false,
            };
            let val = overrides
                .get(id)
                .or_else(|| item["values"].get(id))
                .unwrap_or(&o["default"]);
            if o["type"] == "key" {
                if o.get("target").is_some()
                    || !o["slot"].as_str().is_some_and(|s| {
                        s.chars().count() == 1
                            && !s.chars().any(|c| c.is_control() || c.is_whitespace())
                            && (item.get("groups").is_none()
                                || item["groups"].get(s).is_some()
                                || item["separator"] == s)
                    })
                {
                    return Err("invalid_key_slot");
                }
            } else if let Some(target) = o.get("target") {
                let allowed = match target.as_str() {
                    Some("preferences") => item["personal"] == true && o["type"] == "boolean",
                    Some("creation") => item["create_words"] == true && o["type"] == "boolean",
                    Some("split" | "mixed" | "punctuation") => {
                        item["base"].as_str().is_some_and(needs_lexicon) && o["type"] == "boolean"
                    }
                    Some("confirm") => {
                        o["type"] == "enum"
                            && o["values"].as_array().is_some_and(|vs| {
                                vs.iter()
                                    .all(|v| matches!(v.as_str(), Some("space" | "enter" | "both")))
                            })
                    }
                    Some("invalid") => {
                        item["base"] == "table"
                            && o["type"] == "enum"
                            && o["values"].as_array().is_some_and(|vs| {
                                vs.iter()
                                    .all(|v| matches!(v.as_str(), Some("literal" | "retain")))
                            })
                    }
                    Some("prefix_search") => item["base"] == "table" && o["type"] == "boolean",
                    Some("auto_commit") => {
                        item["base"] == "table"
                            && item["search"] == "direct"
                            && o["type"] == "boolean"
                    }
                    Some("max_code") => {
                        item["base"] == "table"
                            && o["type"] == "integer"
                            && o["minimum"].as_u64().is_some_and(|n| n >= 1)
                            && o["maximum"].as_u64().is_some_and(|n| n <= 64)
                    }
                    _ => false,
                };
                if !allowed
                    || map
                        .values()
                        .filter(|o| o.get("target") == Some(target))
                        .count()
                        > 1
                {
                    return Err("invalid_option_target");
                }
            } else if item.get("module").is_none()
                && item["executable"] != true
                && !item["spelling_summary"]["options"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|k| k == id))
                && !item["spelling"]["rules"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| r["option"] == *id)
            {
                return Err("unused_option");
            }
            if !crate::valid_id(id)
                || !valid(&o["default"])
                || !valid(val)
                || !o["title"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 128)
            {
                return Err("invalid_option");
            }
            out[id] = val.clone();
        }
    }
    if item.get("values").is_some_and(|m| {
        m.as_object()
            .is_none_or(|v| v.keys().any(|k| out.get(k).is_none()))
    }) {
        return Err("unknown_option");
    }
    let mut keys = std::collections::HashSet::new();
    let mut slots = std::collections::HashSet::new();
    for (key, slot) in bindings(item, &out) {
        if !keys.insert(key) || !slots.insert(slot) {
            return Err("duplicate_binding");
        }
    }
    for key in &keys {
        if let Some(n) = position(key)
            && let Some((_, label)) = positions().find(|(p, _)| *p == n)
            && keys.contains(label.to_string().as_str())
        {
            return Err("ambiguous_binding");
        }
    }
    if let Some(groups) = item["groups"].as_object()
        && !slots.is_empty()
        && slots.len() != groups.len() + usize::from(item.get("separator").is_some())
    {
        return Err("missing_key_slot");
    }
    Ok(out)
}
pub fn validate(source: &V) -> Result<(), &'static str> {
    let m = source.as_object().ok_or("invalid_scheme")?;
    let base = source["base"].as_str().ok_or("missing_layout")?;
    if !m.keys().all(|s| {
        matches!(
            s.as_str(),
            "id" | "name"
                | "base"
                | "search"
                | "parser"
                | "personal"
                | "scoring"
                | "sentence"
                | "table"
                | "use_entries"
                | "extension"
                | "sources"
                | "auto_commit"
                | "kind"
                | "api"
                | "license"
                | "author"
                | "language"
                | "direction"
                | "spacing"
                | "sample"
                | "phonetic"
                | "traditional"
                | "radical"
                | "english"
                | "emoji"
                | "terms"
                | "bigram"
                | "trigram"
                | "readings"
                | "lexicon"
                | "requires"
                | "reverse"
                | "reverse_key"
                | "prefix_search"
                | "ends"
                | "suffix"
                | "options"
                | "values"
                | "allow_temporary"
                | "groups"
                | "separator"
                | "decisions"
                | "preference"
                | "learning_version"
                | "word_code"
                | "layout"
                | "module"
                | "spelling"
                | "initial"
                | "index"
                | "max_code"
                | "overflow"
                | "create_words"
        )
    }) || !source["id"].as_str().is_some_and(crate::valid_id)
        || ["license", "author", "language"].iter().any(|k| {
            m.get(*k).is_some_and(|v| {
                v.as_str().is_none_or(|s| {
                    s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control)
                })
            })
        })
        || m.get("allow_temporary").is_some_and(|v| !v.is_boolean())
        || m.get("use_entries").is_some_and(|v| !v.is_boolean())
        || !(phonetic(base) || matches!(base, "table" | "raw"))
        || source["kind"] != "scheme"
        || source["api"] != 2
        || !source["name"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 96 && !s.chars().any(char::is_control))
        || ["ends", "suffix"].iter().any(|k| {
            m.get(*k).is_some_and(|v| {
                v.as_str()
                    .is_none_or(|s| s.len() > 64 || s.chars().any(char::is_control))
            })
        })
        || m.get("spacing")
            .is_some_and(|v| !matches!(v.as_str(), Some("auto" | "never" | "always")))
        || m.get("direction")
            .is_some_and(|d| d != "ltr" && d != "rtl" && d != "auto")
        || m.get("initial").is_some_and(|v| {
            v.as_str()
                .is_none_or(|s| s.is_empty() || s.len() > 1024 || s.chars().any(char::is_control))
        })
        || m.get("module")
            .is_some_and(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 32768))
        || base == "raw" && (!m.contains_key("module") || !m.contains_key("initial"))
        || m.get("max_code")
            .is_some_and(|n| base != "table" || !matches!(n.as_u64(), Some(1..=64)))
        || m.get("overflow").is_some_and(|v| {
            !m.contains_key("max_code") || !matches!(v.as_str(), Some("commit" | "reject"))
        })
        || m.get("prefix_search")
            .is_some_and(|v| !v.is_boolean() || base != "table")
        || m.get("create_words")
            .is_some_and(|x| !x.is_boolean() || source["personal"] != true || base != "table")
        || m.get("layout").is_some_and(|map| {
            !phonetic(base)
                || map.as_object().is_none_or(|v| {
                    v.len() > 4096
                        || v.iter().any(|(code, val)| {
                            !crate::pack::valid_entry(code, val.as_str().unwrap_or(""))
                                || !val.as_str().is_some_and(|r| {
                                    if base == "inline" {
                                        !r.chars().any(char::is_whitespace)
                                    } else {
                                        r.bytes().all(|b| b.is_ascii_lowercase())
                                    }
                                })
                        })
                })
        })
        || m.get("requires").is_some_and(|v| !v.is_array())
        || m.get("lexicon").is_some_and(|v| {
            !phonetic(base)
                || base == "inline" && !m.contains_key("phonetic")
                || !crate::digest_id(v.as_str().unwrap_or(""))
        })
        || m.contains_key("reverse") != m.contains_key("reverse_key")
        || m.get("reverse_key").is_some_and(|v| {
            base != "table"
                || v.as_str().is_none_or(|s| {
                    s.chars().count() != 1 || s.chars().any(|c| c.is_control() || c.is_whitespace())
                })
        })
        || !phonetic(base) && LEXICAL.iter().any(|k| m.contains_key(*k))
        || m.contains_key("phonetic")
            && (m.contains_key("readings")
                || m.get("lexicon")
                    .is_some_and(|pin| pin != &source["phonetic"]["sha256"]))
        || TABLES.iter().any(|key| {
            m.get(*key).is_some_and(|v| {
                let ngram = matches!(*key, "bigram" | "trigram");
                !matches!(v["entries"].as_u64(), Some(1..=8_000_000))
                    || v.as_object().is_none_or(|obj| {
                        obj.keys().any(|k| {
                            if ngram {
                                !matches!(
                                    k.as_str(),
                                    "kind"
                                        | "entries"
                                        | "license"
                                        | "redistribute"
                                        | "format"
                                        | "sha256"
                                        | "size"
                                        | "source"
                                )
                            } else {
                                !matches!(
                                    k.as_str(),
                                    "kind"
                                        | "entries"
                                        | "license"
                                        | "redistribute"
                                        | "format"
                                        | "initial"
                                        | "sha256"
                                        | "size"
                                )
                            }
                        })
                    })
                    || TABLES.iter().filter_map(|k| m.get(*k)).any(|other| {
                        other["sha256"] == v["sha256"]
                            && ["kind", "size", "entries", "initial"]
                                .iter()
                                .any(|k| other[*k] != v[*k])
                    })
                    || v["kind"] != resource_kind(key)
                    || v["format"] != (if ngram { 1 } else { 3 })
                    || !crate::digest_id(v["sha256"].as_str().unwrap_or(""))
                    || !matches!(v["size"].as_u64(), Some(1..=1073741824))
                    || !v["redistribute"].is_boolean()
                    || !v["license"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256)
                    || (if ngram {
                        !v["source"]
                            .as_str()
                            .is_some_and(|s| !s.trim().is_empty() && s.len() <= 256)
                            || !matches!(v["entries"].as_u64(), Some(n) if v["size"].as_u64() == Some(16 + 12 * n))
                    } else {
                        !v["initial"].as_str().is_some_and(|s| {
                            (*key != "index" || !s.is_empty())
                                && s.len() <= 4096
                                && !s.chars().any(char::is_control)
                        })
                    })
            })
        })
    {
        return Err("invalid_scheme_algorithm");
    }
    if m.get("learning_version")
        .is_some_and(|v| !v.as_str().is_some_and(crate::valid_id))
        || m.get("word_code").is_some_and(|v| {
            source["create_words"] != true
                || !v.as_array().is_some_and(|a| {
                    (2..=16).contains(&a.len())
                        && a.iter().all(|x| matches!(x.as_u64(), Some(1..=16)))
                })
        })
        || m.get("decisions").is_some_and(|v| {
            !m.contains_key("module")
                || !v.as_array().is_some_and(|a| {
                    a.len() <= 4
                        && a.iter().all(|x| {
                            matches!(x.as_str(), Some("select" | "enter" | "key" | "action"))
                        })
                })
        })
        || m.contains_key("separator") && !m.contains_key("groups")
    {
        return Err("invalid_scheme_policy");
    }
    if let Some(policy) = m.get("preference") {
        if !policy.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "scope" | "threshold" | "boost" | "cap" | "feedback" | "span_weighted"))
        }) || policy
            .get("scope")
            .is_some_and(|v| !matches!(v.as_str(), Some("scheme" | "application")))
            || policy
                .get("feedback")
                .is_some_and(|v| !v.is_boolean() || v == true && !m.contains_key("module"))
            || policy.get("span_weighted").is_some_and(|v| !phonetic(base) || !v.is_boolean())
            || policy.get("cap").is_some_and(|v| !matches!(v.as_u64(), Some(1..=255)))
            || policy
                .get("threshold")
                .is_some_and(|v| !matches!(v.as_u64(), Some(1..=255)))
            || policy
                .get("boost")
                .is_some_and(|v| !v.as_f64().is_some_and(|n| (0.0..=20.).contains(&n)))
        {
            return Err("invalid_preference");
        }
    }
    if base == "inline" {
        let map = source["layout"]
            .as_object()
            .filter(|m| !m.is_empty())
            .ok_or("missing_layout")?;
        let syllables = map
            .values()
            .filter_map(V::as_str)
            .collect::<std::collections::HashSet<_>>();
        if !m.contains_key("phonetic") {
            let rows = source["readings"]
                .as_array()
                .filter(|r| !r.is_empty() && r.len() <= 16384)
                .ok_or("missing_readings")?;
            if rows.iter().any(|r| {
                !r.as_array().is_some_and(|a| a.len() == 3)
                    || !r[0].as_str().is_some_and(|s| {
                        s.len() <= 128 && s.split(' ').all(|t| syllables.contains(t))
                    })
                    || !r[1].as_str().is_some_and(|s| {
                        !s.is_empty() && s.len() <= 160 && !s.chars().any(char::is_control)
                    })
                    || !r[2].as_f64().is_some_and(|n| n.abs() <= 100.)
            }) {
                return Err("invalid_readings");
            }
        }
        validate_spelling(source, Some(&syllables))?;
    } else if m.contains_key("readings") {
        return Err("unexpected_readings");
    }
    if base != "inline" {
        validate_spelling(source, None)?;
    }
    if m.contains_key("index") && m.contains_key("table") {
        return Err("duplicate_table");
    }
    if let Some(g) = m.get("groups") {
        let groups = g.as_object().ok_or("invalid_groups")?;
        let label = |s: &str| s.len() == 1 && s.as_bytes()[0].is_ascii_graphic();
        let mut seen = std::collections::HashSet::new();
        if !needs_lexicon(base)
            || m.contains_key("layout")
            || !(1..=32).contains(&groups.len())
            || groups.iter().any(|(k, v)| {
                !label(k)
                    || !v.as_str().is_some_and(|s| {
                        !s.is_empty() && s.chars().all(|c| c.is_ascii_lowercase() && seen.insert(c))
                    })
            })
            || m.get("separator").is_some_and(|v| {
                !v.as_str()
                    .is_some_and(|s| label(s) && !groups.contains_key(s))
            })
        {
            return Err("invalid_groups");
        }
    }
    if let Some(v) = m.get("table") {
        let rows = v
            .as_array()
            .filter(|rows| (1..=10000).contains(&rows.len()))
            .ok_or("invalid_table")?;
        let mut counts = BTreeMap::new();
        for r in rows {
            let n = counts.entry(r[0].as_str().unwrap_or("")).or_insert(0);
            *n += 1;
            if *n > 4096 {
                return Err("too_many_homonyms");
            }
            if !r.as_array().is_some_and(|a| a.len() == 3)
                || !crate::pack::valid_entry(
                    r[0].as_str().unwrap_or(""),
                    r[1].as_str().unwrap_or(""),
                )
                || !r[2].as_f64().is_some_and(|v| (-100.0..=100.0).contains(&v))
            {
                return Err("invalid_table_entry");
            }
        }
    } else if base == "table" && !m.contains_key("index") {
        return Err("missing_table");
    }
    if let Some(needed) = source["requires"].as_array() {
        for capability in needed {
            if capability == "module-v1" && !m.contains_key("module")
                || capability == "lexicon-v3"
                    && !TABLES.iter().any(|k| !matches!(*k, "bigram" | "trigram") && m.contains_key(*k))
                || capability == "sentence-v1"
                    && !m.contains_key("sentence")
                    && !m.contains_key("bigram") && !m.contains_key("trigram")
                    && !m.contains_key("module")
                || capability == "spelling-v1"
                    && !m.contains_key("spelling")
                    && (!phonetic(base) || !m.contains_key("module"))
            {
                return Err("missing_required_component");
            }
            if !matches!(
                capability.as_str(),
                Some(
                    "text"
                        | "preedit"
                        | "selection"
                        | "module-v1"
                        | "lexicon-v3"
                        | "sentence-v1"
                        | "spelling-v1"
                        | "position"
                        | "repeat"
                        | "reselect"
                )
            ) {
                return Err("unsupported_requirement");
            }
        }
    }
    if m.contains_key("spelling")
        && !source["requires"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c == "spelling-v1"))
    {
        return Err("missing_required_component");
    }
    if m.contains_key("sentence") || m.contains_key("bigram") || m.contains_key("trigram") || source["requires"].as_array().is_some_and(|v|v.iter().any(|s|s=="sentence-v1")) {
        if !source["requires"]
            .as_array()
            .is_some_and(|a| a.iter().any(|c| c == "sentence-v1"))
        {
            return Err("missing_required_component");
        }
        if source["search"] != "sentence" || base == "raw" {
            return Err("invalid_sentence");
        }
    }
    if let Some(sentence) = m.get("sentence") {
        let beam = sentence["beam"].as_u64().unwrap_or(24);
        if !sentence
            .as_object()
            .is_some_and(|o| o.keys().all(|k| matches!(k.as_str(), "beam" | "nbest" | "recall" | "prune_gap" | "scale" | "gain" | "char_weight" | "exact_bias" | "word_bias" | "trigram_scale" | "reserve")))
            || sentence
                .get("beam")
                .is_some_and(|v| !matches!(v.as_u64(), Some(1..=64)))
            || sentence
                .get("nbest")
                .is_some_and(|v| !matches!(v.as_u64(), Some(n) if (1..=beam).contains(&n)))
            || sentence.get("recall").is_some_and(|v| !matches!(v.as_u64(), Some(1..=64)))
            || sentence.get("prune_gap").is_some_and(|v| !v.as_f64().is_some_and(|n| (0.0..=100.0).contains(&n)))
            || sentence.get("reserve").is_some_and(|v| !v.as_u64().is_some_and(|n| n <= beam))
            || sentence.get("trigram_scale").is_some_and(|v| !m.contains_key("trigram")
                || !v.as_f64().is_some_and(|n| (0.0..=4.0).contains(&n)))
            || sentence.get("char_weight").is_some_and(|v| !phonetic(base)
                || !v.as_f64().is_some_and(|n| (0.0..=4.0).contains(&n)))
            || sentence.get("exact_bias").is_some_and(|v| !phonetic(base)
                || !v.as_f64().is_some_and(|n| (-16.0..=16.0).contains(&n)))
            || sentence.get("word_bias").is_some_and(|v| !v.as_f64().is_some_and(|n| (-16.0..=16.0).contains(&n)))
            || sentence.get("gain").is_some_and(|v| !m.contains_key("bigram")
                || !matches!(v.as_str(),Some("signed" | "pairs")))
            || sentence.get("scale").is_some_and(|v| {
                !m.contains_key("bigram")
                    || !v.as_f64().is_some_and(|n| (0.0..=4.0).contains(&n))
            })
        {
            return Err("invalid_sentence");
        }
    }
    option_values(source)?;
    Plan::resolve(source)?;
    if m.get("auto_commit")
        .is_some_and(|a| !a.is_boolean() || base != "table" || source["search"] != "direct")
    {
        return Err("invalid_auto_commit");
    }
    crate::extension::validate(source, false)
}
