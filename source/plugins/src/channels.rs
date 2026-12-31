// The observer already owns the active catalog and application. Keep transient
// values here, never in plugin settings, publication history or diagnostics.
use super::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Mutex,
        mpsc::{self, SyncSender},
    },
    time::{Duration, Instant},
};
type Id = u64;
type Result<T> = std::result::Result<T, &'static str>;
pub type Bus = Arc<Mutex<Hub>>;
pub enum Owner {
    Observer(observe::Feedback),
    Editor,
    Task(Id),
}
struct Peer {
    input_bound: bool,
    ready: bool,
    feedback: Option<observe::Feedback>,
    plugin: String,
    scope: String,
    tx: SyncSender<V>,
    shared: HashMap<String, V>,
    deferred: HashMap<String, V>,
    // Conflate unsent snapshots, including tombstones, when a handler is slow.
    pending: HashMap<(String, String, String), V>,
    replies: VecDeque<V>,
    budget: u32,
    overloaded: bool,
}
impl Peer {
    fn snapshot(&mut self, msg: V) {
        let k = (
            msg["from"].as_str().unwrap().to_owned(),
            msg["scope"].as_str().unwrap().to_owned(),
            msg["name"].as_str().unwrap().to_owned(),
        );
        if let Err(mpsc::TrySendError::Full(v)) = self.tx.try_send(msg) {
            self.pending.insert(k, v);
        } else {
            self.pending.remove(&k);
        }
    }
    fn answer(&mut self, msg: V) {
        if let Err(mpsc::TrySendError::Full(v)) = self.tx.try_send(msg) {
            self.replies.push_back(v);
        }
    }
    fn flush(&mut self) {
        self.budget = if self.replies.len() >= 64 { 0 } else { 128 };
        self.overloaded = false;
        while let Some(v) = self.replies.pop_front() {
            if let Err(mpsc::TrySendError::Full(v)) = self.tx.try_send(v) {
                self.replies.push_front(v);
                return;
            }
        }
        self.pending
            .retain(|_, v| self.tx.try_send(v.clone()).is_err());
    }
}
struct Call {
    input_bound: bool,
    origin: Option<u64>,
    caller: Id,
    user: Option<SyncSender<V>>,
    target: String,
    action: String,
    id: String,
    deadline: Instant,
    handler: Handler,
}
enum Handler {
    Resident(Id),
    Task(edit::Control),
}
pub struct Hub {
    book: Arc<V>,
    paths: Arc<Paths>,
    app: String,
    source: u64,
    next: Id,
    peers: HashMap<Id, Peer>,
    calls: HashMap<Id, Call>,
}
pub struct Port {
    bus: Bus,
    key: Id,
}
impl Drop for Port {
    fn drop(&mut self) {
        self.bus.lock().unwrap().leave(self.key)
    }
}
impl Port {
    pub fn key(&self) -> u64 {
        self.key
    }
    pub fn mark_ready(&self) {
        if let Some(peer) = self.bus.lock().unwrap().peers.get_mut(&self.key) {
            peer.ready = true;
        }
    }
    pub fn application(&self) -> String {
        self.bus.lock().unwrap().app.clone()
    }

    pub fn reject_busy(&self, request: u64) {
        let mut hub = self.bus.lock().unwrap();
        if hub
            .calls
            .get(&request)
            .is_some_and(|c| matches!(c.handler, Handler::Resident(id) if id == self.key))
        {
            hub.complete(request, Err("action_busy"));
        }
    }
    pub fn active_request(&self, request: u64) -> bool {
        let hub = self.bus.lock().unwrap();
        hub.calls
            .get(&request)
            .is_some_and(|c| matches!(c.handler, Handler::Resident(id) if id == self.key))
    }

    pub fn send(&self, msg: &V, origin: Option<u64>, parent: Option<Id>) {
        let mut hub = self.bus.lock().unwrap();
        let Some(peer) = hub.peers.get(&self.key) else {
            return;
        };
        // Only work derived from an input source expires with that source.
        // Commands may issue nested calls while a focus change is being delivered.
        if origin.is_some_and(|source| source != hub.source) {
            return;
        }
        let mut input_bound = peer.input_bound || origin.is_some();
        if let Some(ticket) = parent {
            let Some(call) = hub.calls.get(&ticket) else {
                return;
            };
            input_bound |= call.input_bound;
        }
        // A peer which refuses even control messages is disconnected, never
        // allowed to fill an unbounded backlog of failed new calls.
        if hub
            .peers
            .get(&self.key)
            .is_some_and(|p| p.replies.len() >= 192)
        {
            hub.leave(self.key);
            return;
        }
        let source = hub.source;
        if let Some(p) = hub.peers.get_mut(&self.key) {
            // Bound accidental cycles between reactive scripts. Reset by the catalog timer.
            if p.budget == 0 {
                // A burst can skip transient events, never the final state.
                if !p.overloaded {
                    p.overloaded = true;
                    let mut error = match msg.get("invoke") {
                        Some(v) => failure(v, "backpressure"),
                        None => json!({"type":"channel.failed","reason":"backpressure"}),
                    };
                    if input_bound && p.feedback.is_some() {
                        error["$source"] = source.into();
                    }
                    p.answer(error);
                }
                if let Some(values) = msg["share"].as_object() {
                    let plugin = p.plugin.clone();
                    for (name, value) in values {
                        if declares(&hub.book["items"][&plugin], "states", name) {
                            hub.peers
                                .get_mut(&self.key)
                                .unwrap()
                                .deferred
                                .insert(name.clone(), value.clone());
                        }
                    }
                }
                // Always let existing calls finish or cancel under load.
                if ["reply", "finishCall", "cancelCall"]
                    .iter()
                    .any(|k| msg.get(k).is_some())
                {
                    let _ = hub.resolve(self.key, msg);
                }
                return;
            }
            p.budget -= 1;
            if let Err(reason) = hub.dispatch(&self.bus, self.key, msg, input_bound) {
                let _ = hub.send(self.key, json!({"type":"channel.failed","reason":reason}));
            }
        }
    }
}
pub fn output(r: &V) -> Option<V> {
    let mut result = json!({});
    for k in [
        "emit",
        "share",
        "invoke",
        "reply",
        "finishCall",
        "cancelCall",
    ] {
        if let Some(v) = r.get(k) {
            result[k] = v.clone()
        }
    }
    result
        .as_object()
        .is_some_and(|o| !o.is_empty())
        .then_some(result)
}
fn declares(p: &V, key: &str, name: &str) -> bool {
    p["channels"][key]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v == name))
}
fn listens(p: &V, from: &str, kind: &str, name: &str) -> bool {
    p["channels"]["listen"]
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v["plugin"] == from && v[kind] == name))
}
fn notice(peer: &Peer, kind: &str, name: &str, value: &V) -> V {
    json!({"type":format!("plugin.{kind}"),"from":peer.plugin,"scope":peer.scope,
        "name":name,"value":value})
}
fn failure(v: &V, reason: &str) -> V {
    json!({"type":"action.failed","reason":reason,"id":v["id"],"name":v["action"],"from":v["plugin"]})
}
fn key(v: &V) -> Result<&str> {
    v.as_str()
        .filter(|s| project::valid_id(s))
        .ok_or("invalid_channel_name")
}
// Only public, fixed error codes may cross into diagnostics and settings.
fn reply_result(reply: &V) -> Result<V> {
    match reply.get("error") {
        None => Ok(reply["value"].clone()),
        Some(code) if code == "input_required" => Err("input_required"),
        Some(_) => Err("command_rejected"),
    }
}
impl Hub {
    pub fn new(paths: Arc<Paths>, book: Arc<V>, app: String, source: u64) -> Bus {
        Arc::new(Mutex::new(Self {
            paths,
            book,
            app,
            source,
            next: 0,
            peers: HashMap::new(),
            calls: HashMap::new(),
        }))
    }
    fn serial(&mut self) -> Id {
        self.next += 1;
        self.next
    }
    pub fn join(
        bus: &Bus,
        plugin: &str,
        scope: &str,
        app: &str,
        source: &V,
        tx: SyncSender<V>,
        owner: Owner,
    ) -> Option<Port> {
        let mut h = bus.lock().unwrap();
        let (feedback, input_bound) = match owner {
            Owner::Observer(f) => (Some(f), false),
            Owner::Editor => (None, true),
            Owner::Task(ticket) => (None, h.calls.get(&ticket)?.input_bound),
        };
        if (input_bound && app != h.app)
            || !project::enabled(&h.book, plugin, &h.app)
            || h.book["items"][plugin]["$logic"] != source["$logic"]
            || h.peers
                .values()
                .any(|p| p.plugin == plugin && p.scope == scope)
        {
            return None;
        }
        let id = h.serial();
        let mut joining = Peer {
            input_bound,
            ready: false,
            feedback,
            plugin: plugin.into(),
            scope: scope.into(),
            tx,
            shared: HashMap::new(),
            deferred: HashMap::new(),
            pending: HashMap::new(),
            replies: VecDeque::new(),
            budget: 128,
            overloaded: false,
        };
        for peer in h.peers.values() {
            for (name, value) in &peer.shared {
                if listens(source, &peer.plugin, "state", name) {
                    joining.snapshot(notice(peer, "state", name, value));
                }
            }
        }
        h.peers.insert(id, joining);
        Some(Port {
            bus: bus.clone(),
            key: id,
        })
    }
    fn send(&self, id: Id, value: V) -> Result<()> {
        self.peers
            .get(&id)
            .ok_or("peer_unavailable")?
            .tx
            .try_send(value)
            .map_err(|e| match e {
                mpsc::TrySendError::Full(_) => "backpressure",
                _ => "peer_unavailable",
            })
    }
    fn notify(&mut self, id: Id, kind: &str, name: &str, value: &V) {
        let msg = notice(&self.peers[&id], kind, name, value);
        let plugin = msg["from"].as_str().unwrap();
        for other in self.peers.values_mut() {
            if listens(&self.book["items"][&other.plugin], plugin, kind, name) {
                if kind == "state" {
                    other.snapshot(msg.clone());
                } else if let Some(feedback) = &other.feedback {
                    feedback.send(&other.tx, msg.clone());
                } else {
                    let _ = other.tx.try_send(msg.clone());
                }
            }
        }
    }
    fn clear(&mut self, id: Id) {
        let p = self.peers.get_mut(&id).unwrap();
        p.deferred.clear();
        let names = std::mem::take(&mut p.shared);
        for k in names.keys() {
            self.notify(id, "state", k, &V::Null);
        }
    }
    pub fn leave(&mut self, id: Id) {
        if !self.peers.contains_key(&id) {
            return;
        }
        self.clear(id);
        self.peers.remove(&id);
        self.abort_where(
            |c| c.caller == id || matches!(c.handler,Handler::Resident(p) if p==id),
            "peer_unavailable",
        );
    }
    fn abort_where(&mut self, filter: impl Fn(&Call) -> bool, reason: &'static str) {
        let ids: Vec<_> = self
            .calls
            .iter()
            .filter_map(|(&k, c)| filter(c).then_some(k))
            .collect();
        for k in ids {
            self.complete(k, Err(reason));
        }
    }
    pub fn shutdown(&mut self) {
        self.abort_where(|_| true, "peer_unavailable");
        self.peers.clear();
        self.book = Arc::new(V::Null);
    }
    pub fn refresh(&mut self, book: Arc<V>, app: &str, source: u64) {
        let changed = source != self.source || app != self.app;
        let gone: Vec<_> = self
            .peers
            .iter()
            .filter_map(|(&id, p)| {
                (catalog::changed(&self.book, &book, &p.plugin, app) || (changed && p.input_bound))
                    .then_some(id)
            })
            .collect();
        for id in gone {
            self.leave(id)
        }
        let old = self.book.clone();
        self.abort_where(
            |c| (changed && c.input_bound) || catalog::changed(&old, &book, &c.target, app),
            "stale_target",
        );
        if changed {
            self.source = source;
            if app != self.app {
                for id in self.peers.keys().copied().collect::<Vec<_>>() {
                    self.clear(id)
                }
            }
        }
        self.book = book;
        self.app = app.into();
    }
    pub fn ready(&self, id: Id) -> bool {
        self.peers
            .get(&id)
            .is_some_and(|p| p.ready && p.replies.len() < 64)
    }
    pub fn expire(&mut self) {
        let mut deferred = Vec::new();
        for (&id, p) in &mut self.peers {
            p.flush();
            deferred.extend(p.deferred.drain().map(|(name, value)| (id, name, value)));
        }
        for (id, name, value) in deferred {
            self.share(id, &name, &value);
        }
        let now = Instant::now();
        self.abort_where(|c| now >= c.deadline, "timeout");
    }
    pub fn complete(&mut self, ticket: Id, result: Result<V>) {
        let Some(c) = self.calls.remove(&ticket) else {
            return;
        };
        if matches!(result, Err(reason) if !matches!(reason, "input_required" | "command_rejected"))
        {
            match c.handler {
                Handler::Resident(pid) => {
                    if let Some(p) = self.peers.get_mut(&pid) {
                        p.answer(json!({"type":"action.cancelled","request":ticket}));
                    }
                }
                Handler::Task(control) => control.cancel(),
            }
        }
        let mut msg = json!({"from":c.target,"name":c.action,"id":c.id});
        match result {
            Ok(value) => {
                msg["type"] = "action.done".into();
                msg["value"] = value
            }
            Err(reason) => {
                msg["type"] = "action.failed".into();
                msg["reason"] = reason.into()
            }
        }
        if let Some(reply) = c.user {
            // User controls have no right to collect plugin payloads.
            msg.as_object_mut().unwrap().remove("value");
            let _ = reply.try_send(msg);
        } else if let Some(p) = self.peers.get_mut(&c.caller) {
            if let Some(source) = c.origin {
                msg["$source"] = source.into();
            }
            p.answer(msg)
        }
    }
    pub fn user_call(bus: &Bus, request: &V, reply: SyncSender<V>) -> Result<()> {
        let mut hub = bus.lock().unwrap();
        if hub.book.is_null() || request["revision"] != project::revision(&hub.book) {
            return Err("stale_target");
        }
        let target = key(&request["plugin"])?;
        let action = key(&request["action"])?;
        if !declares(&hub.book["items"][target], "commands", action) {
            return Err("action_unavailable");
        }
        if !hub
            .peers
            .values()
            .any(|p| p.plugin == target && p.scope == "events" && p.ready)
        {
            return Err("peer_unavailable");
        }
        let ticket = request["request"].as_u64().ok_or("invalid_request")?;
        let id = format!("key_{ticket}");
        let call = json!({"plugin":target,"action":action,"id":id});
        hub.invoke(bus, 0, &call, Some(reply), false)
    }
    fn invoke(
        &mut self,
        bus: &Bus,
        caller: Id,
        v: &V,
        user: Option<SyncSender<V>>,
        input_bound: bool,
    ) -> Result<()> {
        let id = key(&v["id"])?;
        let action = key(&v["action"])?;
        let target = key(&v["plugin"])?;
        if self
            .calls
            .values()
            .any(|c| c.caller == caller && c.id == id)
        {
            return Err("duplicate_call");
        }
        if self.calls.len() >= 64
            || self.peers.get(&caller).is_some_and(|p| {
                p.replies.len() + self.calls.values().filter(|c| c.caller == caller).count() >= 64
            })
        {
            return Err("backpressure");
        }
        let ticket = self.serial();
        let p = &self.book["items"][target];
        if p.is_null() {
            return Err("dependency_missing");
        }
        if !project::enabled(&self.book, target, &self.app) {
            return Err("dependency_disabled");
        }
        let from = self
            .peers
            .get(&caller)
            .map(|p| p.plugin.as_str())
            .unwrap_or("$user");
        let input = json!({"type":"action.call","request":ticket,"from":from,"name":action,"input":v["input"]});
        // Calls from another project have no keyboard admission or editor target.
        if caller != 0
            && (p["actions"][action].get("scope").is_some()
                || p["extension"]["commands"][action].get("scope").is_some())
        {
            return Err("input_context_required");
        }
        let handler = if declares(p, "commands", action) {
            let (&pid, _) = self
                .peers
                .iter()
                .find(|(_, p)| p.plugin == target && p.scope == "events")
                .ok_or("peer_unavailable")?;
            if self.peers[&pid].replies.len() >= 64 {
                return Err("backpressure");
            }
            self.send(pid, input)?;
            Handler::Resident(pid)
        } else if p["actions"][action]["callable"] == true {
            if self
                .calls
                .values()
                .any(|c| c.target == target && c.action == action)
            {
                return Err("action_busy");
            }
            Handler::Task(
                edit::invoke(
                    self.paths.clone(),
                    self.book.clone(),
                    self.app.clone(),
                    target.to_owned(),
                    input,
                    bus.clone(),
                )
                .ok_or("action_busy")?,
            )
        } else {
            return Err("action_unavailable");
        };
        self.calls.insert(
            ticket,
            Call {
                input_bound,
                origin: (input_bound
                    && self
                        .peers
                        .get(&caller)
                        .is_some_and(|p| p.feedback.is_some()))
                .then_some(self.source),
                caller,
                user,
                target: target.into(),
                action: action.into(),
                id: id.into(),
                deadline: Instant::now() + Duration::from_secs(120),
                handler,
            },
        );
        Ok(())
    }
    fn share(&mut self, id: Id, name: &str, value: &V) {
        let values = &mut self.peers.get_mut(&id).unwrap().shared;
        if values.get(name).unwrap_or(&V::Null) == value {
            return;
        }
        if value.is_null() {
            values.remove(name);
        } else {
            values.insert(name.to_owned(), value.clone());
        }
        self.notify(id, "state", name, value);
    }
    fn dispatch(&mut self, bus: &Bus, id: Id, r: &V, input_bound: bool) -> Result<()> {
        let plugin = self.peers[&id].plugin.clone();
        if let Some(v) = r.get("emit") {
            let name = key(&v["name"])?;
            if !declares(&self.book["items"][&plugin], "events", name) {
                return Err("undeclared_channel");
            }
            self.notify(id, "event", name, &v["value"]);
        }
        if let Some(v) = r.get("share") {
            for (name, value) in v.as_object().ok_or("invalid_channel_state")? {
                if !declares(&self.book["items"][&plugin], "states", name) {
                    return Err("undeclared_channel");
                }
                self.share(id, name, value);
            }
        }
        self.resolve(id, r)?;
        if let Some(v) = r.get("invoke")
            && let Err(reason) = self.invoke(bus, id, v, None, input_bound)
        {
            let p = self.peers.get_mut(&id).unwrap();
            let mut msg = failure(v, reason);
            if input_bound && p.feedback.is_some() {
                msg["$source"] = self.source.into();
            }
            p.answer(msg);
        }
        Ok(())
    }
    fn resolve(&mut self, id: Id, r: &V) -> Result<()> {
        if let Some(v) = r.get("reply") {
            let n = v["request"].as_u64().ok_or("invalid_call")?;
            if !self
                .calls
                .get(&n)
                .is_some_and(|c| matches!(c.handler,Handler::Resident(p) if p==id))
            {
                return Err("stale_target");
            }
            self.complete(n, reply_result(v));
        }
        for k in ["cancelCall", "finishCall"] {
            if let Some(v) = r.get(k) {
                let (&ticket, call) = self
                    .calls
                    .iter()
                    .find(|(_, c)| c.caller == id && v == &c.id)
                    .ok_or("invalid_call")?;
                if k == "cancelCall" {
                    self.complete(ticket, Err("cancelled"))
                } else if let Handler::Task(task) = &call.handler {
                    task.finish()
                } else {
                    return Err("invalid_call");
                }
            }
        }
        Ok(())
    }
}
