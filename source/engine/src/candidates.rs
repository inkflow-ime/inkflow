//! Project once from an immutable engine page. Script IDs are local to that
//! request. They are never engine references or a writable target.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Response {
    pub(super) edges: Vec<crate::Lexeme>,
    rows: Vec<Row>,
    patches: Vec<(usize, String, String)>,
    status: Option<String>,
    order: Vec<usize>,
}
struct Row {
    word: String,
    note: String,
    provider: String,
    reference: crate::Selection,
    flags: u32,
    pinned: bool,
    base: Option<usize>,
    commit: Option<String>,
}
impl Row {
    fn literal(word: String, provider: &str) -> Self {
        Self {
            word,
            provider: provider.into(),
            note: String::new(),
            reference: Default::default(),
            flags: 0,
            pinned: false,
            base: None,
            commit: None,
        }
    }
    fn fields<'a>(&'a self, raw: &'a str) -> Fields<'a> {
        Fields {
            raw,
            text: &self.word,
            note: &self.note,
            provider: &self.provider,
            composing: true,
        }
    }
    fn replace(&mut self, text: String, owner: &str) {
        self.word = text;
        self.commit = None;
        self.reference.reading = None;
        self.reference.parts.clear();
        self.reference.tag = None;
        self.flags = 0;
        self.provider = owner.into();
        self.note.clear();
    }
}
fn short(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .map(str::to_owned)
}
fn allowed(value: &Value, keys: &[&str]) -> Option<()> {
    value
        .as_object()?
        .keys()
        .all(|k| keys.contains(&k.as_str()))
        .then_some(())
}
impl Response {
    pub(super) fn read(r: &Rule, body: String, count: usize, frame: &Frame) -> Option<Self> {
        let mut out = Self::default();
        if r.action == "suggest" {
            out.rows
                .push(Row::literal(short(&Value::String(body))?, &r.owner));
            return Some(out);
        }
        if body.len() > 32768 {
            return None;
        }
        let value: Value = serde_json::from_str(&body).ok()?;
        if r.action == "rank" {
            allowed(&value, &["order", "status"])?;
            let ids = value["order"].as_array()?;
            if ids.len() > count {
                return None;
            }
            let mut used = vec![false; count];
            for value in ids {
                let id = usize::try_from(value.as_u64()?).ok()?;
                if std::mem::replace(used.get_mut(id)?, true) {
                    return None;
                }
                out.order.push(id);
            }
        } else {
            allowed(&value, &["items", "changes", "status"])?;
        }
        if let Some(status) = value.get("status") {
            out.status = Some(short(status)?)
        }
        if let Some(items) = value.get("items") {
            let items = items.as_array()?;
            if items.len() > MAX_CANDIDATES {
                return None;
            }
            for item in items {
                if item.get("span").is_some() {
                    if r.action != "predict" {
                        return None;
                    }
                    allowed(item, &["text", "span", "weight"])?;
                    let pair = item["span"].as_array()?;
                    if pair.len() != 2 {
                        return None;
                    }
                    let lo = usize::try_from(pair[0].as_u64()?).ok()?;
                    let hi = usize::try_from(pair[1].as_u64()?).ok()?;
                    let weight = item["weight"].as_f64()?;
                    if lo >= hi
                        || lo < frame.selection[0]
                        || hi > frame.selection[1]
                        || !(-100.0..=100.0).contains(&weight)
                    {
                        return None;
                    }
                    let reading = frame.raw.get(lo..hi)?;
                    let start = lo - frame.selection[0];
                    let end = hi - frame.selection[0];
                    out.edges.push(crate::Lexeme {
                        phonetic: None,
                        convert: false,
                        learnable: false,
                        span: start..end,
                        text: short(&item["text"])?,
                        weight,
                        reading: reading.into(),
                        source: format!("plugin.{}", r.owner),
                        boundaries: vec![end],
                    });
                    continue;
                }
                allowed(item, &["text", "note", "commit"])?;
                let mut row = Row::literal(short(&item["text"])?, &r.owner);
                if let Some(note) = item.get("note") {
                    row.note = short(note)?
                }
                if let Some(commit) = item.get("commit") {
                    row.commit = Some(short(commit)?)
                }
                out.rows.push(row);
            }
        }
        if let Some(changes) = value.get("changes") {
            let changes = changes.as_array()?;
            if changes.len() > 64 || !matches!(r.action.as_str(), "predict" | "prefer") {
                return None;
            }
            for change in changes {
                allowed(change, &["id", "op", "to"])?;
                let id = change["id"].as_u64()?;
                if id >= count as u64 {
                    return None;
                }
                let op = change["op"].as_str()?;
                let to = match op {
                    "pin" | "hide" if change.get("to").is_none() => String::new(),
                    "replace" | "annotate" | "accept" => short(&change["to"])?,
                    _ => return None,
                };
                out.patches.push((id as usize, op.into(), to));
            }
        }
        if !out.edges.is_empty() && !out.patches.is_empty() {
            return None;
        }
        Some(out)
    }
    pub(super) fn remap(&mut self, old: &Frame, new: &Frame) {
        self.patches.retain_mut(|(id, _, _)| {
            let Some(target) = new.words.iter().enumerate().position(|(i, w)| {
                w == &old.words[*id] && new.references[i] == old.references[*id]
            }) else {
                return false;
            };
            *id = target;
            true
        })
    }
}
pub(super) fn limit(r: &Rule, f: &Frame) -> usize {
    if r.pool > 0 { r.pool } else { f.size as usize }
}
pub(super) fn request(
    f: &Frame,
    r: &Rule,
    event: &str,
    preferred: Option<&Identity>,
    revision: u64,
    before_cursor: &str,
) -> Option<String> {
    let body = match r.action.as_str() {
        "offer" => json!({"event":event}).to_string(),
        "suggest" => f.raw.clone(),
        "predict" | "prefer" | "rank" => {
            // A text ranker does not need to serialize every word segment of
            // every sentence into the 64 KiB request. Selection stays native.
            let items = f.words.iter().take(limit(r, f)).enumerate().map(|(id, (text, note, provider))| {
                let reference = &f.references[id];
                let mut item = json!({"id":id,"text":text,"end":reference.end});
                if !r.compact {
                    item["note"] = json!(note);
                    item["provider"] = json!(provider);
                    item["boundaries"] = json!(reference.boundaries);
                    item["parts"] = Value::Array(reference.parts.iter().map(|p| {
                        json!({"span":[p.span.start,p.span.end],"source":p.source,"reading":p.reading})
                    }).collect());
                }
                if r.evidence {
                    use crate::spelling::Kind;
                    item["provider"] = json!(provider);
                    item["score"] = json!(f.scores.get(id).copied().flatten());
                    item["segments"] = json!(reference.parts.len());
                    let parts = &reference.parts;
                    let kind = if parts.iter().any(|p| p.phonetic == Some(Kind::Correction)) {
                        "correction"
                    } else if parts.iter().any(|p| p.phonetic == Some(Kind::Completion)) {
                        "completion"
                    } else if parts.iter().any(|p| p.phonetic == Some(Kind::Abbreviation)) {
                        "abbreviation"
                    } else if parts.iter().any(|p| p.phonetic == Some(Kind::Fuzzy)) {
                        "fuzzy"
                    } else if !parts.is_empty() && parts.iter().all(|p| p.phonetic.is_some()) {
                        "exact"
                    } else {
                        "other"
                    };
                    item["match"] = json!(kind);
                }
                item
            }).collect::<Vec<_>>();
            let mut input = json!({"range":f.selection,"raw":f.raw,"caret":f.caret,"items":items,"offset":f.offset,"compositionVersion":revision,"continuation":f.continuation,"canRecode":f.recode});
            if r.before_cursor != 0 {
                let start = before_cursor
                    .char_indices()
                    .rev()
                    .nth(r.before_cursor - 1)
                    .map_or(0, |(index, _)| index);
                input["beforeCursor"] = before_cursor[start..].into();
            }
            if r.action == "prefer" {
                // Learning feedback only identifies a unique match on this page.
                let (word, owner, None, effect) = preferred? else {
                    return None;
                };
                let mut matches = f
                    .words
                    .iter()
                    .enumerate()
                    .filter(|(i, (text, _, provider))| {
                        text == word && provider == owner && &f.references[*i] == effect
                    });
                let (id, _) = matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                if id >= limit(r, f) {
                    return None;
                }
                input["selected"] = id.into();
            }
            input.to_string()
        }
        _ => return None,
    };
    (body.len() <= 65536).then(|| format!("{}\n{}", r.to, body))
}

fn alternative(row: &mut Row, value: String, owner: &str) {
    row.commit = Some(value);
    row.provider = owner.into();
    row.reference.reading = None;
    row.reference.parts.clear();
    row.reference.tag = None;
    row.flags = 0;
}
fn promote(rows: &mut Vec<Row>, index: usize) {
    let mut row = rows.remove(index);
    row.pinned = true;
    rows.insert(0, row);
}

pub(super) type Identity = (String, String, Option<String>, crate::Selection);
pub(super) fn project(
    f: &mut Frame,
    rules: &[Rule],
    resolved: &BTreeMap<usize, Response>,
    preferred: Option<&Identity>,
    idle: bool,
) -> Vec<Option<String>> {
    if rules.is_empty() || !f.composing {
        return vec![];
    }
    let mut rows = Vec::new();
    let base = std::mem::take(&mut f.words)
        .into_iter()
        .zip(std::mem::take(&mut f.references))
        .zip(std::mem::take(&mut f.permissions))
        .enumerate()
        .map(|(i, (((word, note, provider), reference), flags))| Row {
            word,
            note,
            provider,
            reference,
            flags,
            pinned: false,
            base: Some(i),
            commit: None,
        });
    let fields = Fields {
        raw: &f.raw,
        composing: true,
        ..Default::default()
    };
    {
        for (index, r) in rules.iter().enumerate() {
            if !idle
                && f.offset == 0
                && r.action == "provide"
                && r.matches(fields)
                && let Some(value) = r.output(fields, 256)
            {
                rows.push(Row::literal(
                    if r.to.contains("{{") {
                        crate::composition::expand(&value)
                    } else {
                        value
                    },
                    &r.owner,
                ))
            }
            if let Some(result) = resolved.get(&index) {
                for item in &result.rows {
                    let mut row = Row::literal(item.word.clone(), &r.owner);
                    row.commit.clone_from(&item.commit);
                    row.note.clone_from(&item.note);
                    rows.push(row);
                }
            }
        }
    }
    let mut changed = !rows.is_empty();
    rows.extend(base);
    for (index, r) in rules.iter().enumerate() {
        if r.action == "rank" || (!r.code.is_empty() && r.code != f.raw) {
            continue;
        }
        if let Some(result) = resolved.get(&index) {
            if let Some(status) = &result.status {
                f.status.clone_from(status)
            }
            for (id, op, to) in &result.patches {
                let Some(i) = rows.iter().position(|x| x.base == Some(*id)) else {
                    continue;
                };
                match op.as_str() {
                    "annotate" => {
                        rows[i].note.clone_from(to);
                        continue;
                    }
                    "hide" => {
                        rows.remove(i);
                    }
                    "pin" => promote(&mut rows, i),
                    "replace" => rows[i].replace(to.clone(), &r.owner),
                    "accept" => alternative(&mut rows[i], to.clone(), &r.owner),
                    _ => continue,
                }
                changed = true;
            }
        }
        let matches = |x: &Row| r.matches(x.fields(&f.raw));
        match r.action.as_str() {
            "view" => {
                let state = Fields {
                    text: &f.status,
                    ..fields
                };
                if r.matches(state)
                    && let Some(value) = r.output(state, 256)
                {
                    f.status = value
                }
            }
            "annotate" => {
                for x in rows.iter_mut().filter(|x| matches(x)) {
                    if let Some(note) = r.output(x.fields(&f.raw), 256) {
                        x.note = note
                    }
                }
            }

            "swap" => {
                if let (Some(i), Some(j)) = (
                    rows.iter().position(matches),
                    rows.iter().position(|x| x.word == r.to),
                ) {
                    rows.swap(i, j);
                    changed = true;
                }
            }
            "hide" => {
                let n = rows.len();
                rows.retain(|x| !matches(x));
                changed |= rows.len() != n;
            }
            "pin" | "prefer" if !r.scripted() => {
                if let Some(i) = rows.iter().position(|x| {
                    if r.action == "prefer" {
                        preferred.is_some_and(|(word, owner, output, effect)| {
                            word == &x.word
                                && owner == &x.provider
                                && output == &x.commit
                                && effect == &x.reference
                        })
                    } else {
                        matches(x)
                    }
                }) {
                    promote(&mut rows, i);
                    changed = true;
                }
            }
            "replace" | "accept" => {
                for x in rows.iter_mut().filter(|x| matches(x)) {
                    if let Some(value) = r.output(x.fields(&f.raw), 256) {
                        if r.action == "accept" {
                            alternative(x, value, &r.owner)
                        } else {
                            x.replace(value, &r.owner)
                        }
                        changed = true;
                    }
                }
            }
            _ => {}
        }
    }
    let mut seen = std::collections::HashSet::new();
    let count = rows.len();
    rows.retain(|r| {
        seen.insert((
            r.reference.clone(),
            r.provider.clone(),
            r.word.clone(),
            r.note.clone(),
            r.commit.clone(),
            r.flags,
        ))
    });
    changed |= count != rows.len();
    // All rankers address one frozen pool. Earlier rules have priority, and
    // fixed slots never participate in a permutation.
    let mut order = Vec::new();
    let mut used = vec![false; rows.len()];
    for (index, result) in resolved {
        if rules[*index].action != "rank" {
            continue;
        }
        if let Some(status) = &result.status {
            f.status.clone_from(status)
        }
        for &id in &result.order {
            if id < rows.len() && !rows[id].pinned && !std::mem::replace(&mut used[id], true) {
                order.push(id)
            }
        }
    }
    if !order.is_empty() {
        let mut pool: Vec<_> = rows.into_iter().map(Some).collect();
        let slots: Vec<_> = pool
            .iter()
            .enumerate()
            .filter_map(|(i, r)| (!r.as_ref()?.pinned).then_some(i))
            .collect();
        order.extend(slots.iter().copied().filter(|&i| !used[i]));
        let sorted: Vec<_> = order.into_iter().map(|i| pool[i].take()).collect();
        for (slot, row) in slots.into_iter().zip(sorted) {
            pool[slot] = row
        }
        rows = pool.into_iter().flatten().collect();
        changed = true;
    }
    if changed {
        f.highlighted = 0;
        f.select_labels = f
            .select_keys
            .chars()
            .take(rows.len())
            .map(|c| c.to_string())
            .collect();
        f.preview = rows
            .first()
            .map(|x| x.commit.as_ref().unwrap_or(&x.word).clone())
            .unwrap_or_default();
    }
    let mut commits = Vec::with_capacity(rows.len());
    let scores = std::mem::take(&mut f.scores);
    for row in rows {
        if !scores.is_empty() {
            let base = row.base.filter(|_| !row.reference.parts.is_empty());
            f.scores.push(base.and_then(|i| scores[i]));
        }
        f.words.push((row.word, row.note, row.provider));
        f.references.push(row.reference);
        f.permissions.push(row.flags);
        commits.push(row.commit)
    }
    commits
}
