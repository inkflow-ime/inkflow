//! Pure local rules. No calls into user programs from the key path.
#[path = "conditions.rs"]
mod conditions;
pub use conditions::{Condition, Fields};
use serde_json::Value;
use std::{path::Path, sync::Arc};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub scope: Value,
    pub before_cursor: usize,
    pub epoch: u64,
    pub dictionary: Option<Arc<Value>>,
    pub ends: String,
    pub suffix: String,
    pub pool: usize,
    pub compact: bool,
    pub evidence: bool,
    pub debounce_ms: u64,
    pub weight: i32,
    pub condition: Condition,
    pub owner: String,
    pub action: String,
    pub from: String,
    pub to: String,
    pub code: String,
    pub order: i64,
    pub source: Value,
}
pub type Rules = Arc<Vec<Rule>>;
pub fn rules(owner: &str, list: &Value) -> Result<Vec<Rule>, &'static str> {
    if !crate::valid_id(owner) {
        return Err("invalid_rule_owner");
    }
    let rows = list
        .as_array()
        .filter(|r| r.len() <= 64)
        .ok_or("invalid_rules")?;
    let mut rules = Vec::new();
    for row in rows {
        let obj = row.as_object().ok_or("invalid_rule")?;
        if obj.keys().any(|s| {
            !matches!(
                s.as_str(),
                "op" | "from"
                    | "to"
                    | "code"
                    | "order"
                    | "when"
                    | "format"
                    | "lookup"
                    | "ends"
                    | "suffix"
                    | "weight"
                    | "pool"
                    | "compact"
                    | "evidence"
                    | "debounceMs"
                    | "beforeCursor"
                    | "scope"
            )
        }) {
            return Err("unknown_rule_field");
        }
        let field = |name: &str| match row.get(name) {
            None => Ok(String::new()),
            Some(value) => value
                .as_str()
                .filter(|v| v.len() <= 256 && !v.chars().any(char::is_control))
                .map(str::to_owned)
                .ok_or("invalid_rule_text"),
        };
        let action = field("op")?;
        if action != "temporary"
            && ["lookup", "ends", "suffix"]
                .iter()
                .any(|k| obj.contains_key(*k))
        {
            return Err("invalid_temporary_fields");
        }
        if obj.get("lookup").is_some_and(|v| !valid_dictionary(v)) {
            return Err("invalid_dictionary");
        }
        let pool = match row.get("pool") {
            None => 0,
            Some(n) if matches!(action.as_str(), "rank" | "predict") => {
                n.as_u64()
                    .filter(|x| (1..=128).contains(x))
                    .ok_or("invalid_pool")? as usize
            }
            _ => return Err("invalid_pool"),
        };
        let weight = match row.get("weight") {
            None => -10,
            Some(n) if action == "lexeme" => n
                .as_i64()
                .filter(|x| (-100..=100).contains(x))
                .ok_or("invalid_weight")? as i32,
            _ => return Err("invalid_weight"),
        };
        let stage = match action.as_str() {
            "recode" | "emit" | "map" | "pass" | "consume" | "temporary" => "key",
            "button" | "provide" | "suggest" | "predict" | "rank" => "provide",
            "view" => "view",
            "rewrite" | "commit" | "block" | "confirm" => "edit",
            "document" | "reject_document" | "writer" | "writer_job" => "document",
            "offer" => "focus",
            "no_learning" | "prefer" => "learning",
            _ => "row",
        };
        let condition = Condition::parse(row, stage)?;
        let formatted = row.get("format").is_some();
        if formatted
            && !matches!(
                action.as_str(),
                "emit" | "provide" | "annotate" | "replace" | "commit" | "accept" | "view"
            )
        {
            return Err("invalid_format_stage");
        }
        if matches!(stage, "edit" | "document" | "focus" | "learning") && row.get("code").is_some()
        {
            return Err("invalid_code_stage");
        }
        if let Some(s) = row.get("scope") {
            crate::extension::check_scope(s, matches!(action.as_str(), "lexeme" | "no_learning"))?;
        }
        let r = Rule {
            evidence: match row.get("evidence") {
                None => false,
                Some(Value::Bool(v)) if action == "rank" => *v,
                _ => return Err("invalid_evidence"),
            },
            debounce_ms: match row.get("debounceMs") {
                None => 0,
                Some(v) if action == "rank" => v.as_u64()
                    .filter(|&ms| ms <= 100).ok_or("invalid_debounce")?,
                _ => return Err("invalid_debounce"),
            },
            compact: match row.get("compact") {
                None => false,
                Some(Value::Bool(v)) if action == "rank" => *v,
                _ => return Err("invalid_compact"),
            },
            scope: row["scope"].clone(),
            before_cursor: match row.get("beforeCursor") {
                None => 0,
                Some(n) if matches!(action.as_str(), "predict" | "rank" | "prefer") => {
                    n.as_u64()
                        .filter(|n| (1..=256).contains(n))
                        .ok_or("invalid_before_cursor")? as usize
                }
                _ => return Err("invalid_before_cursor"),
            },
            epoch: 0,
            dictionary: row.get("lookup").cloned().map(Arc::new),
            ends: field("ends")?,
            suffix: field("suffix")?,
            pool,
            weight,
            condition,
            source: Value::Null,
            owner: owner.into(),
            action,
            from: field("from")?,
            to: field("to")?,
            code: field("code")?,
            order: match row.get("order") {
                Some(i) => i
                    .as_i64()
                    .filter(|n| (-1000..=1000).contains(n))
                    .ok_or("invalid_rule_order")?,
                None => 0,
            },
        };
        let single = |v: &str| v.chars().count() == 1 && !v.chars().any(char::is_whitespace);
        let ok = match r.action.as_str() {
            "lexeme" => {
                crate::pack::valid_entry(&r.from, &r.to)
                    && row.get("when").is_none()
                    && r.code.is_empty()
            }
            "recode" => single(&r.from) && !r.code.is_empty() && !r.to.is_empty(),
            "map" => single(&r.from) && single(&r.to),
            "emit" => single(&r.from) && (formatted || !r.to.is_empty()),
            "temporary" => {
                !r.from.is_empty()
                    && !r.from.chars().any(char::is_whitespace)
                    && r.to.is_empty()
                    && r.code.is_empty()
                    && row.get("when").is_none()
            }
            "pass" | "consume" => single(&r.from) && r.to.is_empty(),
            "swap" => !r.from.is_empty() && !r.to.is_empty() && r.from != r.to,
            "button" => {
                !r.from.trim().is_empty() && r.from.chars().count() <= 20 && crate::valid_id(&r.to)
            }
            "suggest" => !r.code.is_empty() && r.from.is_empty() && crate::valid_id(&r.to),
            "rewrite" => r.from.is_empty() && crate::valid_id(&r.to) && row.get("when").is_some(),
            "predict" | "rank" | "writer" | "writer_job" | "offer" => {
                r.from.is_empty() && crate::valid_id(&r.to)
            }
            "no_learning" => r.from.is_empty() && r.to.is_empty(),
            "prefer" => r.from.is_empty() && (r.to.is_empty() || crate::valid_id(&r.to)),
            "provide" | "view" => r.from.is_empty() && (formatted || !r.to.is_empty()),
            "hide" | "pin" | "block" | "confirm" | "cancel" | "expand" | "review" => {
                (!r.from.is_empty() || row.get("when").is_some()) && r.to.is_empty()
            }
            "reject_document" => !r.from.is_empty() && r.to.is_empty(),
            "document" => !r.from.is_empty() && !r.to.is_empty(),
            "replace" | "annotate" | "commit" | "accept" => {
                (!r.from.is_empty() || row.get("when").is_some() || formatted)
                    && (formatted || !r.to.is_empty())
            }
            _ => false,
        };
        if !ok || (r.before_cursor != 0 && !r.scripted()) {
            return Err("invalid_input_rule");
        }
        rules.push(r);
    }
    Ok(rules)
}
pub fn compile(map: &Value) -> Result<Rules, &'static str> {
    let mut all = Vec::new();
    for (id, list) in map.as_object().ok_or("invalid_rule_set")? {
        for mut rule in rules(id, &list["rules"])? {
            rule.epoch = list["epoch"].as_u64().unwrap_or_default();
            if rule.scripted() {
                rule.source = list["source"].clone();
                if !rule.source["sha256"].as_str().is_some_and(crate::digest_id) {
                    return Err("invalid_source");
                }
            }
            let priority = match list.get("priority") {
                Some(p) => p
                    .as_i64()
                    .filter(|v| (-1000..=1000).contains(v))
                    .ok_or("invalid_priority")?,
                None => 0,
            };
            rule.order += priority * 2001;
            all.push(rule)
        }
        if all.len() > 128 {
            return Err("rule_limit");
        }
    }
    if all.iter().filter(|r| r.scripted()).count() > 8 {
        return Err("suggest_limit");
    }
    all.sort_by_key(|r| r.order);
    Ok(Arc::new(all))
}
impl Rule {
    pub fn scripted(&self) -> bool {
        (self.action == "prefer" && !self.to.is_empty())
            || matches!(
                self.action.as_str(),
                "button"
                    | "suggest"
                    | "predict"
                    | "rank"
                    | "writer"
                    | "writer_job"
                    | "offer"
                    | "rewrite"
            )
    }
    pub fn key_rule(&self) -> bool {
        matches!(
            self.action.as_str(),
            "recode" | "emit" | "pass" | "consume" | "map" | "temporary"
        )
    }
    pub fn permitted_by(&self, active: &[Rule]) -> bool {
        active.iter().any(|r| {
            if r == self {
                return true;
            }
            if r.owner != self.owner || r.action != self.action || r.order == self.order {
                return false;
            }
            let mut previous = self.clone();
            previous.order = r.order;
            &previous == r
        })
    }
    pub fn overlaps_key(&self, other: &Self) -> bool {
        self.from.is_empty()
            || other.from.is_empty()
            || self.from == other.from
            || (self.action == "temporary" || self.from.chars().count() == 1)
                && (other.action == "temporary" || other.from.chars().count() == 1)
                && self.from.chars().any(|c| other.from.contains(c))
    }
    pub fn matches(&self, f: Fields) -> bool {
        (self.code.is_empty() || self.code == f.raw)
            && (self.from.is_empty()
                || self.from == f.text
                || self.action == "temporary"
                    && f.text.chars().count() == 1
                    && self.from.contains(f.text))
            && self.condition.matches(f)
    }
    pub fn output(&self, f: Fields, limit: usize) -> Option<String> {
        self.condition.output(f, &self.to, limit)
    }
}
pub struct EditPlan {
    pub text: String,
    pub confirm: bool,
    pub job: Option<usize>,
}
pub fn plan(rules: &[Rule], text: String) -> Option<EditPlan> {
    advance(rules, text, 0, false)
}
pub fn advance(rules: &[Rule], mut text: String, start: usize, scripts: bool) -> Option<EditPlan> {
    let mut confirm = false;
    for (index, r) in rules.iter().enumerate().skip(start) {
        if r.action == "rewrite" {
            if scripts
                && text.len() <= 65536
                && r.matches(Fields {
                    text: &text,
                    ..Default::default()
                })
            {
                return Some(EditPlan {
                    text,
                    confirm: true,
                    job: Some(index),
                });
            }
            continue;
        }
        if !matches!(r.action.as_str(), "commit" | "block" | "confirm") {
            continue;
        }
        let f = Fields {
            text: &text,
            ..Default::default()
        };
        if r.matches(f) {
            if r.action == "block" {
                return None;
            }
            if r.action == "confirm" {
                confirm = true;
                continue;
            }
            if let Some(value) = r.output(f, 56000) {
                text = value
            }
        }
    }
    Some(EditPlan {
        text,
        confirm,
        job: None,
    })
}
pub fn edit(rules: &[Rule], text: String) -> Option<String> {
    plan(rules, text).map(|output| output.text)
}
pub fn read_input(home: &Path, body: &str) -> Result<String, &'static str> {
    let entry = body
        .lines()
        .find_map(|s| s.strip_prefix("input="))
        .ok_or("input_missing")?;
    let meta: Value = serde_json::from_str(entry).map_err(|_| "invalid_input")?;
    let data = crate::resources::read(home, &meta, 16 * 1024 * 1024)?;
    let text = String::from_utf8(data).map_err(|_| "invalid_input")?;
    if text.lines().any(|line| line.starts_with("profiles=")) {
        return Err("invalid_input");
    }
    Ok(text)
}

/// An input project can own a small exact or spelling dictionary.
pub fn valid_dictionary(v: &Value) -> bool {
    if let Some(id) = v["scheme"].as_str() {
        return crate::valid_id(id) && v.as_object().is_some_and(|m| m.len() == 1);
    }
    if let Some(id) = v["resource"].as_str() {
        return v.as_object().is_some_and(|m| m.len() == 2)
            && crate::valid_id(id)
            && matches!(v["lookup"].as_str(), Some("spell" | "exact"));
    }
    v.as_object().is_some_and(|o| o.len() == 2)
        && matches!(v["lookup"].as_str(), Some("exact" | "spell"))
        && v["entries"].as_object().is_some_and(|m| {
            (1..=4096).contains(&m.len())
                && m.iter().all(|(k, items)| {
                    items.as_array().is_some_and(|a| {
                        (1..=32).contains(&a.len())
                            && a.iter().all(|item| {
                                item.as_str()
                                    .is_some_and(|w| crate::pack::valid_entry(k, w))
                            })
                    })
                })
        })
}
