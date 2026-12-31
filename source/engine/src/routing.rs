//! Session-local routing. Shared memory contains only versioned boolean values.
use crate::config::Options;
use inkflow_project_data::{extension as ext, pipeline::Rules};
use serde_json::Value as V;
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub struct Memory {
    serial: u64,
    #[cfg(windows)]
    pub notification: Option<&'static std::sync::atomic::AtomicU32>,
    values: BTreeMap<String, (bool, u64)>,
}
pub type Shared = Arc<Mutex<Memory>>;
#[derive(Clone, Default)]
pub(crate) struct Live(Rc<RefCell<Snapshot>>);
#[derive(Default)]
struct Snapshot {
    shared: Shared,
    focus: BTreeMap<String, bool>,
    revision: Arc<String>,
    serial: u64,
    app: String,
    route: V,
    values: V,
    original: Rules,
    rules: Rules,
    bindings: BTreeMap<String, Vec<usize>>,
    active_ids: std::collections::BTreeSet<usize>,
    suspend_edit: bool,
    wire: String,
    stamp: u64,
    initial: String,
    wide: bool,
}
impl Snapshot {
    fn key(&self, id: &str, m: &V) -> (bool, String) {
        let focus =
            m["lifetime"] == "focus" || m["lifetime"] == "application" && self.app.is_empty();
        let app = if m["lifetime"] == "application" {
            &self.app
        } else {
            ""
        };
        (
            focus,
            format!("{id}/{app}/{}", m["version"].as_str().unwrap_or_default()),
        )
    }
    fn update(&mut self, changes: Vec<(String, bool)>) -> Result<(), i32> {
        if changes.is_empty() {
            return Ok(());
        }
        let shared = self.shared.clone();
        let mut store = shared.lock().map_err(|_| 11)?;
        let caught_up = store.serial == self.serial;
        for (id, _) in &changes {
            let (focus, key) = self.key(id, &self.route["modes"][id]);
            if !focus
                && store.serial != self.serial
                && store.values.get(&key).is_some_and(|v| v.1 > self.serial)
            {
                return Err(11);
            }
        }
        for (id, value) in changes {
            let (focus, key) = self.key(&id, &self.route["modes"][&id]);
            if focus {
                if self.focus.len() >= 2048 && !self.focus.contains_key(&key) {
                    self.focus.pop_first();
                }
                self.focus.insert(key, value);
            } else {
                store.serial = store.serial.wrapping_add(1);
                let generation = store.serial;
                #[cfg(windows)]
                if let Some(word) = store.notification {
                    word.store(generation as u32, std::sync::atomic::Ordering::Release)
                }
                if store.values.len() >= 2048
                    && !store.values.contains_key(&key)
                    && let Some(old) = store
                        .values
                        .iter()
                        .min_by_key(|(_, v)| v.1)
                        .map(|(k, _)| k.clone())
                {
                    store.values.remove(&old);
                }
                store.values.insert(key, (value, generation));
            }
            self.values[id] = V::Bool(value);
        }
        if caught_up {
            self.serial = store.serial;
        }
        drop(store);
        self.rebuild();
        Ok(())
    }
    fn rebuild(&mut self) {
        let values = &self.values;
        let active =
            |a: &V| ext::matches_modes(&a["scope"], a["owner"].as_str().unwrap_or(""), &values);
        self.rules = ext::filter(&self.original, &values);
        let mut candidates = BTreeMap::<String, Vec<usize>>::new();
        let actions = &self.route["actions"];
        for (i, a) in actions
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, a)| active(a) && (!self.suspend_edit || a["edit"] != true))
        {
            for (code, _) in a["keys"].as_object().into_iter().flatten() {
                candidates.entry(code.clone()).or_default().push(i);
            }
        }
        for ids in candidates.values_mut() {
            ids.sort_by_key(|i| actions[*i]["rank"].as_u64());
        }
        self.active_ids = candidates.values().flatten().copied().collect();
        self.bindings = candidates;
        let mut chars = String::from(self.route["base"].as_str().unwrap_or_default());
        for a in self.route["initial"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| active(a))
        {
            chars.push_str(a["chars"].as_str().unwrap_or_default());
        }
        let (mut before, mut feedback) = (0, 0);
        for r in self.rules.iter() {
            if r.action == "lexeme" {
                chars.push(r.from.chars().next().unwrap())
            }
            if r.key_rule()
                && r.action != "pass"
                && r.matches(inkflow_project_data::pipeline::Fields {
                    text: &r.from,
                    ..Default::default()
                })
            {
                chars.push_str(&r.from)
            }
            before = before.max(r.before_cursor);
            if r.action == "offer" {
                feedback |= 1
            }
            if r.action == "prefer" {
                feedback |= 2
            }
        }
        let mut chars: String = chars
            .chars()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        self.initial = chars.clone();
        // Advertise printable direct input without turning it into scheme code.
        if self.wide {
            chars.extend(' '..='~');
        }
        let codes = chars
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| format!("{},", c as u32))
            .collect::<String>();
        let mut codes = codes;
        for n in self.route["positions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(V::as_u64)
        {
            codes.push_str(&format!("{},", 0x110000 + n));
        }
        let mut wire = format!("initial=,{codes}\nbefore={before}\nfeedback={feedback}\n");
        for (code, ids) in &self.bindings {
            let name = ids
                .iter()
                .map(|i| binding_name(&actions[*i], *i))
                .collect::<Vec<_>>()
                .join("|");
            #[cfg(windows)]
            wire.push_str(&format!("key.{code}={name}\n"));
            #[cfg(not(windows))]
            wire.push_str(&format!(
                "key.{name}={}\n",
                actions[ids[0]]["keys"][code].as_str().unwrap()
            ));
        }
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.stamp = NEXT.fetch_add(1, Ordering::Relaxed).max(1);
        self.wire = format!("{}\n{}\n{wire}", self.revision, self.stamp);
    }
}
impl Live {
    pub fn sync(&self, shared: &Shared, opt: &Options, app: &str) {
        let mut s = self.0.borrow_mut();
        let Ok(store) = shared.lock() else { return };
        let changed = s.revision != opt.revision || s.app != app || s.stamp == 0;
        if !changed && s.serial == store.serial {
            return;
        }
        if changed {
            s.shared = shared.clone();
            s.app = app.into();
            s.revision = opt.revision.clone();
            let next = opt.extensions.get(app).unwrap_or(&opt.extensions[""]);
            s.route = next.clone();
            let selected = opt.routes["bindings"][app]["scheme"]
                .as_str()
                .unwrap_or_else(|| {
                    if opt.project.is_empty() {
                        &opt.scheme
                    } else {
                        &opt.project
                    }
                });
            if opt.routes["items"][selected]["use_entries"] != false {
                let mut chars = next["base"].as_str().unwrap_or_default().to_owned();
                chars.push_str(&opt.packs.initial(app, selected));
                chars.extend(opt.phrases.keys().filter_map(|s| s.chars().next()));
                s.route["base"] = V::String(chars);
            }
            let item = &opt.routes["items"][selected];
            if let Ok(values) = inkflow_project_data::schemes::effective_values(
                item,
                &opt.routes["bindings"][app]["values"],
            ) {
                let mut positions = vec![];
                let mut chars = String::new();
                for (k, _) in inkflow_project_data::schemes::bindings(item, &values) {
                    if let Some(n) = inkflow_project_data::schemes::position(k) {
                        positions.push(n);
                    } else {
                        chars.push_str(k);
                    }
                }
                if !positions.is_empty() || !chars.is_empty() {
                    s.route["base"] = V::String(chars);
                    s.route["positions"] = serde_json::json!(positions);
                }
            }
            s.original = opt
                .scopes
                .get(app)
                .or_else(|| opt.scopes.get(""))
                .cloned()
                .unwrap_or_default();
        }
        let mut values = serde_json::json!({});
        for (id, m) in s.route["modes"].as_object().into_iter().flatten() {
            let (focus, key) = s.key(id, m);
            let saved = if focus {
                s.focus.get(&key).copied()
            } else {
                store.values.get(&key).map(|v| v.0)
            };
            values[id] = V::Bool(saved.unwrap_or(m["default"] == true));
        }
        s.serial = store.serial;
        drop(store);
        if changed || s.values != values {
            s.values = values;
            s.rebuild();
        }
    }
    #[cfg(windows)]
    pub fn serial(&self) -> u32 {
        self.0.borrow().serial as u32
    }
    pub fn scheme_modes(&self, id: &str) -> V {
        let prefix = format!("scheme.{id}.");
        self.0
            .borrow()
            .values
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, v)| Some((name.strip_prefix(&prefix)?.to_owned(), v.clone())))
            .collect()
    }
    pub fn rules(&self) -> Rules {
        self.0.borrow().rules.clone()
    }
    pub fn toggle_width(&self) {
        let mut s = self.0.borrow_mut();
        s.wide = !s.wide;
        s.rebuild();
    }
    pub fn wide_literal(&self, key: u32) -> Option<char> {
        let s = self.0.borrow();
        if !s.wide || !(32..=126).contains(&key) {
            return None;
        }
        let ch = char::from_u32(key)?;
        // Letters, explicit scheme starts and plugin shortcuts take precedence.
        if ch.is_ascii_lowercase() || s.initial.contains(ch) {
            return None;
        }
        char::from_u32(if key == 32 { 0x3000 } else { key + 0xfee0 })
    }
    pub fn stamp(&self) -> u64 {
        self.0.borrow().stamp
    }
    pub fn wire(&self) -> String {
        self.0.borrow().wire.clone()
    }
    pub fn suspend_edit(&self, value: bool) {
        let mut s = self.0.borrow_mut();
        if s.suspend_edit != value
            && (!value
                || s.route["actions"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|a| a["edit"] == true)))
        {
            s.suspend_edit = value;
            s.rebuild();
        }
    }
    pub fn action(&self, i: usize) -> Option<V> {
        let s = self.0.borrow();
        if !s.active_ids.contains(&i) {
            return None;
        }
        s.route["actions"]
            .get(i)
            .filter(|a| a["route"].is_null())
            .cloned()
    }
    pub fn bindings(&self) -> Vec<String> {
        let s = self.0.borrow();
        s.bindings
            .values()
            .flatten()
            .filter(|i| s.route["actions"][**i]["owner"] != "engine")
            .filter_map(|i| s.route["actions"][*i]["route"].as_str().map(str::to_owned))
            .collect()
    }
    pub fn allows(&self, name: &str) -> bool {
        let s = self.0.borrow();
        s.bindings.values().flatten().any(|i| {
            s.route["actions"][*i]["owner"] != "engine" && s.route["actions"][*i]["route"] == name
        })
    }
    pub fn toggle(&self, id: &str) -> Result<bool, i32> {
        let mut s = self.0.borrow_mut();
        s.route["modes"].get(id).ok_or(5)?;
        let value = !s.values[id].as_bool().ok_or(5)?;
        s.update(vec![(id.into(), value)])?;
        Ok(true)
    }
}

pub fn binding_name(a: &V, i: usize) -> String {
    if let Some(name) = a["route"].as_str() {
        return name.to_owned();
    }
    let prefix = if a["edit"] != true {
        "action"
    } else if a["scope"]["candidates"] == true {
        "candidate"
    } else {
        "edit"
    };
    format!("{prefix}.{i}")
}
impl Live {
    pub fn choices(&self, code: &str) -> Vec<(String, V)> {
        let s = self.0.borrow();
        s.bindings
            .get(code)
            .into_iter()
            .flatten()
            .map(|i| {
                let a = &s.route["actions"][*i];
                (binding_name(a, *i), a.clone())
            })
            .collect()
    }
}

unsafe extern "C" {
    fn inkflow_probe(
        name: *const std::ffi::c_char,
        state: u32,
        plain: u32,
        continuation: *const u64,
    ) -> u32;
}
pub fn explain(rows: &[(String, V)], state: u32, plain: u32, continuation: [u64; 2]) -> (u32, V) {
    use serde_json::json;
    let mut code = 0;
    let mut trace = json!({"action":null,"choices":[]});
    for (name, row) in rows {
        let Ok(binding) = std::ffi::CString::new(name.as_str()) else {
            continue;
        };
        // Both pointers are borrowed only for the synchronous call.
        let n = unsafe { inkflow_probe(binding.as_ptr(), state, plain, continuation.as_ptr()) };
        let reason = if plain >= 32 && plain <= 126 && n == plain {
            if code == 0 {
                code = n;
                trace["source"] = json!("continuation");
            }
            "continuation"
        } else if n == 0 {
            "inactive"
        } else if code != 0 {
            "overridden"
        } else {
            code = n;
            trace["action"] = row["id"].clone();
            trace["source"] = row["owner"].clone();
            "selected"
        };
        trace["choices"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":row["id"],"explicit":row["explicit"],"reason":reason}));
    }
    (code, trace)
}
