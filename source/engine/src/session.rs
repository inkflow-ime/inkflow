//! A session owns its input and page versions. Only the engine interprets its private state.
use crate::config::{Options, PREPARING};
use crate::{Action, Composition, Frame};
pub use inkflow_project_data::Event;
use inkflow_project_data::pipeline::{Fields, Rule, Rules, advance, edit};
use std::rc::Rc;

#[derive(Default)]
pub struct KeyResult {
    pub handled: bool,
    pub commit: Option<String>,
}
fn character(key: u32) -> Option<char> {
    match key {
        33..=126 => char::from_u32(key),
        0x10000a0..=0x110ffff => char::from_u32(key - 0x1000000),
        _ => None,
    }
}
fn key_position(flags: u32) -> u16 {
    let physical = (flags >> 16) as u16;
    if flags & 16 != 0 {
        physical.saturating_sub(8)
    } else {
        physical
    }
}

fn mapped(value: &str) -> u32 {
    let ch = value.chars().next().unwrap() as u32;
    if ch <= 126 { ch } else { ch | 0x1000000 }
}
type Result<T> = std::result::Result<T, i32>;
const STALE: i32 = 5;

include!("../../bindings/generated/actions.rs");
#[allow(dead_code)]
#[path = "../../bindings/generated/panel.rs"]
mod panel;
pub use panel::{COMMAND_BYTES, MAX_CANDIDATES, MAX_SHORTCUTS};

#[derive(Default)]
pub struct Page {
    pub resuming: bool,
    pub composing: bool,
    pub raw: String,
    pub display: String,
    pub caret: usize,
    pub focus_end: usize,
    pub offset: u32,
    pub has_next: bool,
    pub pending: bool,
    pub selected: u32,
    pub size: u32,
    pub words: Vec<String>,
    pub annotations: Vec<String>,
    pub details: serde_json::Value,
    pub actions: [u32; MAX_CANDIDATES],
    pub chinese: bool,
    pub url: bool,
    pub tool: u32,
    pub token: u64,
}
impl Page {
    // Only unmodified ASCII keys can collide with named shortcuts.
    pub fn continuation(&self) -> [u64; 2] {
        let mut bits = [0; 2];
        for c in self.details["continuation"]
            .as_str()
            .unwrap_or_default()
            .bytes()
            .filter(u8::is_ascii)
        {
            bits[usize::from(c / 64)] |= 1u64 << (c % 64);
        }
        bits
    }
    pub fn status(&self) -> &str {
        self.details["status"].as_str().unwrap_or_default()
    }
    pub fn button_count(&self) -> usize {
        self.details["buttons"]
            .as_array()
            .map_or(0, Vec::len)
            .min(MAX_SHORTCUTS)
    }
}

#[path = "candidates.rs"]
mod candidates;

struct Active<H: Host> {
    route: Option<crate::routing::Live>,

    stamp: u64,
    workers: H::Workers,
    before_cursor: String,
    limit: usize,
    revision: u64,
    suggestions: Vec<(usize, H::Pending)>,
    original: Option<Frame>,
    rank_from: usize,
    deadline: Option<std::time::Instant>,
    resolved: std::collections::BTreeMap<usize, candidates::Response>,
    opt: Options,
    editor: Composition,
    owner: String,
    continuation: String,

    offer: Option<&'static str>,
    frame: Frame,
    commits: Vec<Option<String>>,
    pages: Option<(Frame, Vec<Option<String>>, usize)>,
    reviewed: Option<u32>,
    filtered_empty: bool,
    preference: Option<(String, candidates::Identity)>,
    picked: Option<Preference>,
    chinese: bool,
    expanded: bool,
    tool: u32,
}

impl<H: Host> Active<H> {
    fn new(opt: Options, editor: Composition, limit: u32) -> Self {
        Self {
            route: None,
            stamp: 0,

            workers: Default::default(),
            before_cursor: String::new(),
            limit: limit as usize,
            revision: 0,
            editor,
            owner: String::new(),
            continuation: String::new(),
            chinese: opt.chinese,
            opt,
            frame: Frame::default(),
            suggestions: vec![],
            original: None,
            rank_from: 0,
            deadline: None,
            resolved: Default::default(),
            offer: None,
            commits: vec![],
            pages: None,
            reviewed: None,
            filtered_empty: false,
            preference: None,
            picked: None,

            expanded: false,
            tool: 0,
        }
    }

    fn from_request(
        mut opt: Options,
        limit: u32,
        owner: &str,
        lookup: Option<&serde_json::Value>,
        prefix: String,
        host: &H,
    ) -> Result<Self> {
        opt.request(lookup, prefix)?;
        if !owner.is_empty() {
            opt.rules = std::sync::Arc::new(
                opt.rules
                    .iter()
                    .filter(|r| r.owner == owner)
                    .cloned()
                    .collect(),
            );
        }
        let editor = opt.open(host)?;
        let mut active = Self::new(opt, editor, limit);
        active.owner = owner.into();
        Ok(active)
    }
    fn scoped(&self) -> bool {
        !self.owner.is_empty() || self.offer.is_some()
    }
    fn wants(&self, r: &Rule, frame: &Frame) -> bool {
        if self.offer.is_some() {
            return r.action == "offer"
                || (r.action == "rank"
                    && r.matches(Fields {
                        composing: true,
                        ..Default::default()
                    }));
        }
        (matches!(r.action.as_str(), "predict" | "rank")
            || (frame.offset == 0 && r.action == "suggest")
            || (r.action == "prefer" && r.scripted() && self.preferred(frame).is_some()))
            && r.matches(Fields {
                raw: &frame.raw,
                composing: true,
                ..Default::default()
            })
    }
    fn run(&mut self, action: Action) -> Result<KeyResult> {
        let mut frame = self.editor.edit(action)?;
        frame.continuation.push_str(&self.continuation);
        if frame.composing && self.scoped() {
            self.tool = 1;
        }
        self.install(frame)
    }
    fn install(&mut self, mut frame: Frame) -> Result<KeyResult> {
        if frame.composing
            && (!self.frame.composing
                || self.editor.module.is_some()
                || self.frame.raw != frame.raw
                || self.frame.caret != frame.caret
                || self.frame.selection != frame.selection
                || self.frame.display != frame.display
                || frame.commit.is_some())
        {
            static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            self.revision = VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let commit = frame.commit.take();
        if !frame.composing || commit.is_some() {
            self.before_cursor.clear();
        }
        self.suggestions.clear();
        self.resolved.clear();
        self.rank_from = 0;
        self.deadline = None;
        self.reviewed = None;
        self.original = (frame.composing && self.opt.rules.iter().any(|r| self.wants(r, &frame)))
            .then(|| frame.clone());
        if !frame.composing {
            self.tool = 0;
            self.expanded = false;
            self.offer = None;
        }
        self.project(frame);
        Ok(KeyResult {
            handled: self.frame.handled,
            commit,
        })
    }
    fn preferred(&self, frame: &Frame) -> Option<&candidates::Identity> {
        self.preference
            .as_ref()
            .filter(|(raw, _)| raw == &frame.raw)
            .map(|x| &x.1)
    }
    fn project(&mut self, mut frame: Frame) {
        let preferred = self.preferred(&frame);
        let had_words = !frame.words.is_empty();
        let commits = candidates::project(
            &mut frame,
            &self.opt.rules,
            &self.resolved,
            preferred,
            self.offer.is_some(),
        );
        frame.buttons = self
            .opt
            .rules
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                r.action == "button"
                    && r.matches(Fields {
                        text: &r.from,
                        raw: &frame.raw,
                        composing: true,
                        ..Default::default()
                    })
            })
            .take(MAX_SHORTCUTS)
            .map(|(i, r)| (format!("b{i}"), r.from.clone()))
            .collect();
        self.filtered_empty = (had_words || self.editor.filtered()) && frame.words.is_empty();
        self.pages = None;
        let capacity = self.limit.min(self.opt.count.max(1) as usize);
        if frame.words.len() > capacity {
            self.pages = Some((frame, commits, 0));
            self.show(0);
        } else {
            frame.size = frame.size.max(frame.words.len() as u32);
            self.frame = frame;
            self.commits = commits;
        }
    }
    fn show(&mut self, start: usize) {
        let (all, commits, current) = self.pages.as_mut().unwrap();
        *current = start;
        let end = (start + self.limit.min(self.opt.count.max(1) as usize)).min(all.words.len());
        // Clone only metadata and the visible slice.
        let words = std::mem::take(&mut all.words);
        let references = std::mem::take(&mut all.references);
        let permissions = std::mem::take(&mut all.permissions);
        let scores = std::mem::take(&mut all.scores);
        let mut page = all.clone();
        page.scores = scores.get(start..end).unwrap_or_default().to_vec();
        all.scores = scores;
        all.words = words;
        all.references = references;
        all.permissions = permissions;
        page.words = all.words[start..end].to_vec();
        page.references = all.references[start..end].to_vec();
        page.permissions = all.permissions[start..end].to_vec();
        page.offset += start as u32;
        page.highlighted = 0;
        page.has_next = end < all.words.len() || all.has_next;
        page.size = page.size.max(page.words.len() as u32);
        self.commits = commits.get(start..end).unwrap_or_default().to_vec();
        page.preview = self
            .commits
            .first()
            .and_then(Option::as_ref)
            .unwrap_or(&page.words[0].0)
            .clone();
        self.frame = page;
        self.reviewed = None;
    }
    fn turn(&mut self, back: bool) -> Result<KeyResult> {
        if self.pages.is_none() && self.editor.paged {
            let step = self.opt.count.max(1) as usize;
            let at = self.frame.offset as usize;
            if self.editor.page(
                &mut self.frame,
                if back {
                    at.saturating_sub(step)
                } else {
                    at + step
                },
            ) {
                self.reviewed = None;
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
        }
        if let Some((all, _, start)) = &self.pages {
            let step = self.limit.min(self.opt.count.max(1) as usize);
            if back && *start > 0 || !back && start + step < all.words.len() {
                self.show(if back { start - step } else { start + step });
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
        }
        Ok(KeyResult {
            handled: true,
            commit: None,
        })
    }
    fn schedule_rank(&mut self, host: &H) {
        if !self.suggestions.is_empty()
            || self.original.is_none()
            || self
                .deadline
                .is_some_and(|t| std::time::Instant::now() >= t)
        {
            return;
        }
        let frame = self.pages.as_ref().map_or(&self.frame, |p| &p.0);
        while self.rank_from < self.opt.rules.len() && !frame.words.is_empty() {
            let index = self.rank_from;
            self.rank_from += 1;
            let r = &self.opt.rules[index];
            if r.action == "rank"
                && self.wants(r, frame)
                && let Some(request) =
                    candidates::request(frame, r, "", None, self.revision, &self.before_cursor)
            {
                self.suggestions
                    .push((index, host.candidate(r, request, &mut self.workers)));
            }
        }
    }
    fn schedule(&mut self, host: &H, allow: bool) {
        if allow
            && let Some(frame) = self.original.as_ref()
            && self.suggestions.is_empty()
        {
            self.deadline = Some(std::time::Instant::now() + std::time::Duration::from_millis(800));
            for (i, r) in self.opt.rules.iter().enumerate() {
                if r.action != "rank"
                    && self.wants(r, frame)
                    && let Some(request) = candidates::request(
                        frame,
                        r,
                        self.offer.unwrap_or_default(),
                        self.preferred(frame),
                        self.revision,
                        &self.before_cursor,
                    )
                {
                    self.suggestions
                        .push((i, host.candidate(r, request, &mut self.workers)));
                }
            }
        }
        if allow {
            self.schedule_rank(host);
        }
    }
    fn render(&self, page: &mut Page) {
        let f = &self.frame;
        let display = &f.display;
        let caret = f.cursor;
        *page = Page {
            composing: f.composing,

            token: page.token.wrapping_add(1),
            size: f.size.max(1),
            offset: f.offset,
            has_next: f.has_next,
            pending: !self.suggestions.is_empty(),
            raw: f.raw.clone(),
            url: f.raw.contains("://") || f.raw.contains('@') || f.raw.starts_with("www."),
            display: display.clone(),
            caret,
            focus_end: f.anchor.unwrap_or(caret),
            selected: f.highlighted,
            words: f.words.iter().map(|(w, _, _)| w.clone()).collect(),
            annotations: f.words.iter().map(|(_, note, _)| note.clone()).collect(),
            details: serde_json::json!({
                "direction":self.opt.definition()["direction"].as_str().unwrap_or("auto"),
                "language":self.opt.definition()["language"],"modes":self.editor.modes,
                "composing":f.composing,"theme":self.opt.theme,"hasNext":f.has_next,"expanded":self.expanded,
                "compositionVersion":self.revision,"canRecode":f.recode,"continuation":f.continuation,
                "selectKeys":f.select_keys, "selectLabels":f.select_labels,
                "raw": f.raw, "preedit": display, "caret": caret, "rawCaret": f.caret,
                "selection": f.selection,"displaySelection":[f.anchor.unwrap_or(caret),caret], "commitPreview": edit(&self.opt.rules,f.preview.clone()).unwrap_or_default(), "status": f.status,
                "buttons": f.buttons,"pending":!self.suggestions.is_empty(),
                "sources":f.words.iter().map(|w|&w.2).collect::<Vec<_>>(), "program":self.opt.program, "project":self.opt.project
            }),
            chinese: self.chinese,
            tool: self.tool,
            ..Default::default()
        };
        for (i, (word, _, _)) in f.words.iter().enumerate() {
            if word.chars().nth(1).is_some() && self.commits.get(i).is_none_or(Option::is_none) {
                page.actions[i] |= CAN_EDGE;
            }
            if self.opt.learning && f.permissions[i] & CAN_REMOVE != 0 {
                page.actions[i] |= CAN_REMOVE;
            }
            if word.contains('\n') {
                page.details["original"][i.to_string()] = word.clone().into();
                page.words[i] = word.replace('\n', " ↵ ");
            }
        }
    }
    fn pick(&mut self, slot: u32, key: u32) -> Result<KeyResult> {
        let index = self
            .frame
            .references
            .get(slot as usize)
            .ok_or(STALE)?
            .clone();
        if key == HIGHLIGHT {
            self.frame.highlighted = slot;
            self.reviewed = None;
            self.frame.preview = self
                .commits
                .get(slot as usize)
                .and_then(Option::as_ref)
                .unwrap_or(&self.frame.words[slot as usize].0)
                .clone();
            return Ok(KeyResult {
                handled: true,
                commit: None,
            });
        }

        if key == REMOVE {
            if !self.opt.learning || index.reading.is_none() {
                return Err(STALE);
            }
            return self.run(Action::Delete(
                index,
                self.frame.words[slot as usize].0.clone(),
            ));
        }
        {
            let (text, note, provider) = &self.frame.words[slot as usize];
            let fields = Fields {
                raw: &self.frame.raw,
                text,
                note,
                provider,
                composing: true,
            };
            for r in self.opt.rules.iter().filter(|r| {
                matches!(r.action.as_str(), "cancel" | "expand" | "review") && r.matches(fields)
            }) {
                match r.action.as_str() {
                    "cancel" => {
                        self.run(Action::Clear)?;
                    }
                    "review" if self.reviewed == Some(slot) => continue,
                    "review" | "expand" => {
                        self.reviewed = Some(slot);
                        self.frame.highlighted = slot;
                        let value = self
                            .commits
                            .get(slot as usize)
                            .and_then(Option::as_ref)
                            .unwrap_or(text);
                        self.frame.preview = value.clone();
                        self.frame.status =
                            edit(&self.opt.rules, value.clone()).unwrap_or_default();
                        self.expanded = true;
                        if r.action == "expand"
                            && let Some((all, _, start)) = &self.pages
                            && start + self.frame.words.len() < all.words.len()
                        {
                            return self.turn(false);
                        }
                    }
                    _ => continue,
                }
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
        }
        if matches!(key, FIRST | LAST) {
            let word = &self.frame.words[slot as usize].0;
            let ch = if key == FIRST {
                word.chars().next()
            } else {
                word.chars().next_back()
            }
            .ok_or(STALE)?;
            self.run(Action::Clear)?;
            return Ok(KeyResult {
                handled: true,
                commit: Some(ch.to_string()),
            });
        }
        // Record the resolved slot after key remapping, paging and review.
        // Never infer the action from the original physical key.
        if self.opt.plugin_learning && self.offer.is_none() {
            let (word, _, owner) = &self.frame.words[slot as usize];
            self.picked = Some(Preference {
                raw: self.frame.raw.clone(),
                word: (
                    word.clone(),
                    owner.clone(),
                    self.commits.get(slot as usize).cloned().flatten(),
                    index.clone(),
                ),
                rules: self.opt.rules.clone(),
                scheme: self.opt.scheme.clone(),
                domain: self.opt.learning_id.clone(),
            });
        }
        let word = self
            .commits
            .get(slot as usize)
            .and_then(Option::as_ref)
            .unwrap_or(&self.frame.words[slot as usize].0)
            .clone();
        let mut r = self.run(Action::Select(index, word))?;
        if let Some(text) = &mut r.commit {
            text.push_str(&self.editor.suffix)
        }

        if matches!(key, FINISH | REPLACE) {
            while self.frame.composing && !self.frame.words.is_empty() {
                let before = self.editor.start();
                r = self.pick(self.frame.highlighted, PICK)?;
                if self.editor.start() <= before {
                    break;
                }
            }
        }
        Ok(r)
    }
}
struct Preference {
    rules: Rules,
    scheme: String,
    domain: String,
    raw: String,
    word: candidates::Identity,
}
pub struct Session<H: Host> {
    punctuation: Option<bool>,
    route: crate::routing::Live,
    waiting: Option<(u32, u64, String, u64)>,
    // Retain the first real key's snapshot only while waiting for engine startup.
    pending_context: String,
    preference: Option<Preference>,
    proposed: Option<(u64, Preference)>,
    confirmation: Option<(Rules, String)>,
    rewrite: Option<(usize, H::Pending)>,
    receipt: Option<u64>,
    sent: Option<std::time::Instant>,
    checkpoint: Option<crate::composition::Snapshot>,
    proposal: Option<String>,
    expected_chars: u32,
    recall: Option<(
        u64,
        crate::composition::Snapshot,
        Options,
        Vec<(String, String)>,
    )>,
    undo: Vec<(String, String)>,
    feedback: Option<(u64, String, Vec<(String, String, i32)>)>,
    delivered: bool,
    pending_pair: Option<(u8, String)>,
    typed: std::collections::VecDeque<(u32, u32)>,
    suspended: Option<Page>,
    starting: Option<std::time::Instant>,
    preview_offset: usize,
    rt: Rc<H>,
    active: Option<Active<H>>,
    private: bool,
    pub page_limit: u32,
    application: String,
    source: u64,
    pub page: Page,
}
fn press_event(key: u32, composing: bool) -> Option<inkflow_project_data::Event> {
    use inkflow_project_data::Event;
    match key {
        BACK | DELETE | ERASE_SYLLABLE => Some(Event::Delete),
        32 | 49..=57 | ENTER if composing => None,
        ENTER => Some(Event::Enter),
        32..=126 => Some(Event::Typing),
        _ => None,
    }
}

impl<H: Host> Drop for Session<H> {
    fn drop(&mut self) {
        self.active = None;
        self.rt.resources().idle();
    }
}
impl<H: Host> Session<H> {
    pub fn new(rt: Rc<H>) -> Self {
        Self {
            route: Default::default(),
            waiting: None,
            pending_context: String::new(),
            rt,
            preference: None,
            proposed: None,
            confirmation: None,
            rewrite: None,
            receipt: None,
            sent: None,
            checkpoint: None,
            proposal: None,
            expected_chars: 0,
            punctuation: None,
            recall: None,
            undo: Vec::new(),
            feedback: None,
            delivered: false,
            pending_pair: None,
            typed: Default::default(),
            suspended: None,
            starting: None,
            preview_offset: 0,
            active: None,
            private: false,
            page_limit: MAX_CANDIDATES as u32,
            application: String::new(),
            source: 0,
            page: Page::default(),
        }
    }
    /// A new field invalidates pending clicks even within the same application.
    pub fn focus(&mut self, application: &str) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.bind_source(application, NEXT.fetch_add(1, Ordering::Relaxed));

        if !self.private {
            self.rt.focus_events(self.source, &self.application);
        }
    }
    pub fn blur(&mut self) {
        self.punctuation = None;
        self.route = Default::default();
        if self.source == 0 {
            return;
        }
        self.rt.blur_events(self.source);
        self.source = 0;
        self.preference = None;
        self.active = None;
        self.clear();
    }
    // On Windows, only the foreground notification can activate a source.
    pub fn bind_source(&mut self, application: &str, source: u64) {
        self.preference = None;
        self.punctuation = None;
        self.route = Default::default();
        self.source = source;
        self.active = None;
        self.clear();
        self.application.clear();
        if crate::pack::valid_app(application) {
            self.application.push_str(application);
        }
    }
    #[cfg(not(windows))]
    pub fn begin_edit(&self, spec: &str) -> Option<H::Edit> {
        if self.private || self.page.composing {
            return None;
        }
        let (_, key) = spec.split_once(' ')?;
        self.options().ok()?;
        if !self.route.allows(key.split_once('/')?.0) {
            return None;
        }
        self.rt.begin_edit(self.source, spec)
    }
    pub fn plugin_route(&self, route: &str, invoke: bool) -> bool {
        !self.private
            && (!self.page.composing || route.starts_with("command."))
            && self.options().is_ok()
            && self.route.allows(
                route
                    .split_once(' ')
                    .map_or(route, |(_, name)| name)
                    .split('/')
                    .next()
                    .unwrap_or_default(),
            )
            && self.rt.plugin_route(self.source, route, invoke)
    }
    pub fn set_private(&mut self, value: bool) {
        if value != self.private {
            self.active = None;
            self.clear();
            self.preference = None;
            self.punctuation = None;
            self.route = Default::default();
            self.private = value;
            // Windows foreground ownership belongs to the tray feedback connection.
            #[cfg(not(windows))]
            if self.source != 0 {
                if value {
                    self.rt.blur_events(self.source);
                } else {
                    let app = self.application.clone();
                    self.focus(&app);
                }
            }
        }
    }
    pub fn idle(&mut self) {
        if !self.page.composing && self.receipt.is_none() {
            self.active = None;
            self.clear();
            self.rt.resources().idle();
        }
    }
    pub fn transient(&self) -> bool {
        self.confirmation.is_some() || self.active.as_ref().is_some_and(|a| a.offer.is_some())
    }
    pub fn personal_active(&self) -> bool {
        self.active.as_ref().is_some_and(|a| a.opt.learning)
    }
    pub fn closing(&self, key: u32, result: &KeyResult) -> Option<&'static std::ffi::CStr> {
        if self.private
            || !result.handled
            || !self.page.chinese
            || self.page.url
            || self.page.composing
            || !self.page.display.is_empty()
        {
            return None;
        }
        let commit = result.commit.as_deref()?;
        if !b"([<{\"'".contains(&u8::try_from(key).ok()?) {
            return None;
        }
        Some(match commit.chars().last()? {
            '（' => c"）",
            '【' => c"】",
            '〖' => c"〗",
            '《' => c"》",
            '〈' => c"〉",
            '“' => c"”",
            '‘' => c"’",
            '「' => c"」",
            '『' => c"』",
            _ => return None,
        })
    }

    // A platform that can place the cursor may commit both characters now.
    // Frontends using provisional preedit call paired only after accepting it.
    pub fn pending_pair(&self) -> bool {
        self.pending_pair.is_some()
    }
    pub fn complete_pair(&mut self, key: u32, result: &mut KeyResult) -> usize {
        if self.confirmation.is_some() {
            return 0;
        }
        if let Some((opening, prefix)) = self.pending_pair.take() {
            if let Some(close) = &mut result.commit {
                let bytes = close.len();
                close.insert_str(0, &prefix);
                self.expected_chars = close.chars().count() as u32;
                self.paired(opening);
                return bytes;
            }
            return 0;
        }
        let Some(close) = self.closing(key, result) else {
            return 0;
        };
        let Ok(rules) = self.current_rules() else {
            return 0;
        };
        let Some(output) = advance(&rules, close.to_str().unwrap().into(), 0, self.rt.live())
        else {
            return 0;
        };
        if output.confirm {
            self.receipt = None;
            self.feedback = None;
            self.recall = None;
            self.proposed = None;
            self.pending_pair = Some((key as u8, result.commit.take().unwrap()));
            self.preview_edit(rules, output);
            return 0;
        }
        let text = result.commit.as_mut().unwrap();
        if text.len() + output.text.len() > 56000 {
            return 0;
        }
        text.push_str(&output.text);
        self.expected_chars = text.chars().count() as u32;
        self.paired(key as u8);
        output.text.len()
    }

    pub fn paired(&mut self, key: u8) {
        if matches!(key, b'"' | 39)
            && let Some(a) = &mut self.active
            && !a.frame.composing
        {
            let _ = a.run(Action::Paired(key));
        }
    }
    fn options(&self) -> Result<Options> {
        let mut opt = self.rt.input_options(!self.private, &self.application)?;
        if let Some(chinese) = self.punctuation {
            opt.chinese = chinese
        }
        if !self.private {
            self.route.sync(self.rt.modes(), &opt, &self.application);
            opt.rules = self.route.rules();
            opt.plugin_learning &= opt.rules.iter().any(|r| r.action == "prefer");
        }
        Ok(opt)
    }
    fn current_rules(&self) -> Result<Rules> {
        Ok(self.options()?.rules)
    }
    #[cfg(windows)]
    pub fn routing_serial(&self) -> u32 {
        self.route.serial()
    }
    fn sync_edit_scope(&self) {
        let stale = self.page.composing
            && self
                .active
                .as_ref()
                .is_some_and(|a| a.editor.unavailable() || a.stamp != self.route.stamp());
        self.route.suspend_edit(stale);
    }
    pub fn routing_stamp(&self) -> u64 {
        if self.private || self.source == 0 {
            return 0;
        }
        self.rt
            .with_options(|opt| {
                self.route.sync(self.rt.modes(), opt, &self.application);
                self.sync_edit_scope();
                self.rt
                    .bind_routes(self.source, self.route.stamp(), &opt.revision, || {
                        self.route.bindings()
                    });
                self.route.stamp()
            })
            .unwrap_or_default()
    }
    /// Numeric alignment only for the current page of a synthetic trial.
    /// Do not infer offsets for stale, private or externally rewritten frames.
    pub fn trial_alignment(&self) -> Option<serde_json::Value> {
        if self.rt.live() || self.private || self.page.pending || !self.page.composing {
            return None;
        }
        let frame = &self.active.as_ref()?.frame;
        if frame.raw != self.page.raw
            || frame.references.len() != self.page.words.len()
            || !frame.words.iter().map(|w| &w.0).eq(self.page.words.iter())
        {
            return None;
        }
        Some(serde_json::Value::Array(frame.references.iter().take(MAX_CANDIDATES).map(|r| {
            serde_json::json!({"end":r.end, "boundaries":r.boundaries.iter().take(512).collect::<Vec<_>>()})
        }).collect()))
    }
    pub fn trial_choices(&self, code: &str) -> Result<(u64, Vec<(String, serde_json::Value)>)> {
        self.options()?;
        self.sync_edit_scope();
        Ok((self.route.stamp(), self.route.choices(code)))
    }
    pub fn routing_text(&self) -> String {
        self.route.wire()
    }
    #[cfg(windows)]
    pub fn routing(&self) -> String {
        if self.routing_stamp() == 0 {
            return String::new();
        }
        self.routing_text()
    }
    fn refresh_rules(&mut self) -> Result<()> {
        if !self.private && self.active.is_some() {
            self.rt
                .with_options(|opt| self.route.sync(self.rt.modes(), opt, &self.application))?;
        }
        if (self.page.composing || self.checkpoint.is_some())
            && let Some(active) = self.active.as_ref()
            && (!self
                .rt
                .still_authorized(&active.opt, &self.application, self.private)?
                || active.scoped() && self.private
                || !self.private && (active.scoped() || active.stamp != self.route.stamp()) && {
                    let current = self.route.rules();
                    !active.opt.rules.iter().all(|r| r.permitted_by(&current))
                })
        {
            self.active = None;
            self.clear();
            return Err(11);
        }
        Ok(())
    }
    pub fn final_text(&mut self, text: String) -> Result<KeyResult> {
        if self.private
            || self.source == 0
            || text.is_empty()
            || text.contains('\0')
            || text.len() > 56000
            || self.confirmation.is_some()
        {
            return Err(STALE);
        }
        self.clear();
        self.active = None;
        let mut result = KeyResult {
            handled: true,
            commit: Some(text),
        };
        self.propose(&mut result, false);
        if let Some(text) = &result.commit {
            self.reserve_receipt(text);
        }
        Ok(result)
    }
    // A terminal proposal is held by the original session. Only the explicit
    // choice below can consume it. Never run an edit transform on it twice.
    fn propose(&mut self, result: &mut KeyResult, direct: bool) {
        if !direct && self.checkpoint.is_some() {
            self.proposal = result.commit.clone();
        }
        if self.private {
            return;
        }
        let Some(text) = result.commit.take() else {
            return;
        };
        if text.len() > 65536 {
            // No single job or cross-platform edit can represent this result.
            self.delivery_event(self.page.token, "failed");
            if !self.page.details.is_object() {
                self.page.details = serde_json::json!({});
            }
            self.page.details["status"] = "提交内容超出输入接口限制".into();
            result.handled = true;
            return;
        }
        let Ok(rules) = self.current_rules() else {
            return;
        };
        let Some(output) = advance(&rules, text, 0, self.source != 0 && self.rt.live()) else {
            self.proposal = None;
            self.restore_checkpoint();
            self.delivery_event(self.page.token, "blocked");
            return;
        };
        if direct {
            self.clear()
        }
        if !output.confirm {
            result.commit = Some(output.text);
            return;
        }
        result.handled = true;
        self.preview_edit(rules, output);
    }
    fn preview_edit(&mut self, rules: Rules, output: inkflow_project_data::pipeline::EditPlan) {
        if let Some(index) = output.job {
            let rule = &rules[index];
            let request = format!("{}\n{}", rule.to, output.text);
            let pending = self.rt.suggestion(rule, request);
            self.rewrite = Some((index, pending));
            self.page = Page {
                token: self.page.token.wrapping_add(1),
                composing: true,
                pending: true,
                size: 1,
                words: vec!["正在处理…".into()],
                annotations: vec!["Esc 取消".into()],
                details: serde_json::json!({"composing":true,"pending":true,"status":"正在处理，Esc 取消","sources":["confirmation"]}),
                ..Default::default()
            };
            self.confirmation = Some((rules, output.text));
            self.show_typed();
        } else {
            self.confirm(rules, output.text);
        }
    }
    fn confirm(&mut self, rules: Rules, text: String) {
        self.preview_offset = 0;
        self.confirmation = Some((rules, text));
        self.show_confirmation();
    }
    fn show_confirmation(&mut self) {
        let text = &self.confirmation.as_ref().unwrap().1;
        let prefix = self.pending_pair.as_ref().map_or("", |(_, s)| s.as_str());
        let full = format!("{prefix}{text}");
        let count = full.chars().count().div_ceil(512).max(1);
        self.preview_offset = self.preview_offset.min(count - 1);
        let text: String = full
            .chars()
            .skip(self.preview_offset * 512)
            .take(512)
            .collect();
        self.page = Page {
            token: self.page.token.wrapping_add(1),
            composing: true,
            size: 1,
            offset: self.preview_offset as u32,
            has_next: self.preview_offset + 1 < count,
            ..Default::default()
        };
        self.page.words.push(text.replace('\n', " ↵ "));
        self.page.annotations.push("确认上屏".into());
        self.page.details = serde_json::json!({"composing":true,"status":"选择确认，Esc 取消","commitPreview":text,"sources":["confirmation"]});
        if count > 1 {
            self.page.details["status"] = format!(
                "预览 {}/{}，翻页查看，确认全文",
                self.preview_offset + 1,
                count
            )
            .into();
        }
        self.show_typed();
    }
    fn show_typed(&mut self) {
        let tail: String = self
            .typed
            .iter()
            .rev()
            .take(32)
            .rev()
            .filter_map(|&(k, _)| if k == 32 { Some(' ') } else { character(k) })
            .collect();
        if self.page.details.is_object() {
            self.page.details["preedit"] = tail.clone().into();
            self.page.details["caret"] = tail.len().into();
        }
        self.page.display = tail;
        self.page.caret = self.page.display.len();
        self.page.focus_end = self.page.caret;
    }
    fn decide(&mut self, key: u32, flags: u32, token: u64, row: u32) -> Result<KeyResult> {
        if matches!(key, PICK | HIGHLIGHT | REPLACE) && (token != self.page.token || row != 0) {
            return Err(STALE);
        }
        let mut result = KeyResult {
            handled: true,
            commit: None,
        };
        if key == POLL && token != self.page.token {
            return Err(STALE);
        }
        if key == BACK && self.typed.pop_back().is_some() {
            self.show_typed();
            return Ok(result);
        }
        if self.rewrite.is_none() && matches!(key, PREV | NEXT | UP | DOWN) {
            self.preview_offset = if matches!(key, PREV | UP) {
                self.preview_offset.saturating_sub(1)
            } else {
                self.preview_offset + 1
            };
            self.show_confirmation();
            return Ok(result);
        }
        if (character(key).is_some() || key == 32)
            && (self.rewrite.is_some() || !matches!(key, 32 | 49))
        {
            if self.typed.len() >= 128 {
                return Ok(KeyResult::default());
            }
            self.typed.push_back((key, flags));
            self.show_typed();
            return Ok(result);
        }
        if let Some((index, job)) = &self.rewrite {
            let (rules, original) = self.confirmation.as_ref().ok_or(STALE)?;
            let current = self.current_rules().is_ok_and(|r| &r == rules);
            if current && !matches!(key, ESC | BACK) {
                if key != POLL {
                    return Ok(result);
                }
                let Some(response) = job.take() else {
                    result.handled = false;
                    return Ok(result);
                };
                let value = response
                    .ok()
                    .filter(|v| !v.is_empty() && v.len() <= 56000 && !v.contains('\0'))
                    .unwrap_or_else(|| original.clone());
                let start = if rules[*index].action == "button" {
                    0
                } else {
                    *index + 1
                };
                let next = advance(rules, value, start, true);
                self.rewrite = None;
                if let Some(next) = next {
                    self.preview_edit(rules.clone(), next);
                    return Ok(result);
                }
                return self.finish_confirmation(Some("blocked"));
            }
            self.rewrite = None;
            return self.finish_confirmation(Some("cancelled"));
        }
        if !matches!(key, 32 | 49 | ENTER | FINISH | PICK | REPLACE | ESC | BACK) {
            return Ok(result);
        }
        self.finish_confirmation(matches!(key, ESC | BACK).then_some("cancelled"))
    }

    fn finish_confirmation(&mut self, reason: Option<&'static str>) -> Result<KeyResult> {
        let decision = self.page.token;
        let (rules, text) = self.confirmation.take().ok_or(STALE)?;
        let mut result = KeyResult {
            handled: true,
            commit: None,
        };
        if let Some(active) = self.active.as_ref().filter(|a| a.frame.composing) {
            active.render(&mut self.page);
        } else {
            self.page = Page {
                token: self.page.token.wrapping_add(1),
                ..Default::default()
            };
        }
        if let Some(status) = reason {
            self.proposal = None;
            self.restore_checkpoint();
            self.delivery_event(decision, status);
        } else if self
            .pending_pair
            .as_ref()
            .is_some_and(|(_, prefix)| prefix.len() + text.len() > 56000)
        {
            self.delivery_event(decision, "failed");
            self.page.details = serde_json::json!({"status":"配对内容超出输入接口限制"});
        } else if !self.private && self.current_rules().is_ok_and(|current| current == rules) {
            result.commit = Some(text);
        } else {
            self.delivery_event(decision, "cancelled");
        }
        Ok(result)
    }

    pub fn clear(&mut self) {
        self.recall = None;
        self.checkpoint = None;
        self.proposal = None;
        self.sent = None;
        self.undo.clear();
        self.pending_context.clear();
        if self.confirmation.is_some() {
            self.delivery_event(self.page.token, "cancelled");
        }
        if let Some(token) = self.receipt.take() {
            self.delivery_event(token, "unknown");
        }
        self.confirmation = None;
        self.rewrite = None;
        self.waiting = None;
        self.typed.clear();
        self.suspended = None;
        self.starting = None;
        self.pending_pair = None;
        self.proposed = None;
        self.receipt = None;
        self.feedback = None;
        self.delivered = false;
        if let Some(a) = &mut self.active {
            a.picked = None;
        }
        if let Some(a) = &mut self.active
            && (a.route.is_some() && a.stamp != self.route.stamp() || a.run(Action::Clear).is_err())
        {
            self.active = None;
        }
        self.page = Page {
            token: self.page.token.wrapping_add(1),
            ..Default::default()
        };
    }
    // The current composition owns all actions emitted by its panel.
    pub fn ui_command(&mut self, token: u64, command: &str) -> Result<KeyResult> {
        self.refresh_rules()?;

        let result = self.ui_command_inner(token, command);
        // select/page already go through live_key. Standalone panel actions
        // need their own receipt even when the action cleared the page.
        if !self.private
            && !self.page.composing
            && let Ok(KeyResult {
                commit: Some(text), ..
            }) = &result
            && (command.starts_with("commit:") || command.starts_with("dispatch:"))
        {
            self.proposed = None;
            self.reserve_receipt(text);
        }

        result
    }
    fn ui_command_inner(&mut self, token: u64, command: &str) -> Result<KeyResult> {
        if token == 0
            || token != self.page.token
            || !self.page.composing
            || command.len() > panel::COMMAND_BYTES
            || command.contains('\0')
        {
            return Err(STALE);
        }
        let (op, value) = command.split_once(':').ok_or(STALE)?;
        if self.suspended.is_some()
            || (self.confirmation.is_some() && !matches!(op, "select" | "cancel" | "page"))
        {
            return Err(STALE);
        }
        let handled = KeyResult {
            handled: true,
            commit: None,
        };
        match op {
            "select" => {
                let index = value.parse::<usize>().map_err(|_| STALE)?;
                if index >= self.page.words.len() {
                    return Err(STALE);
                }
                self.live_key(PICK, false, token, index as u32)
            }
            "page" if matches!(value, "next" | "prev") => {
                self.live_key(if value == "next" { NEXT } else { PREV }, false, token, 0)
            }
            "cancel" if self.confirmation.is_some() => self.live_key(ESC, false, token, 0),
            "cancel" => {
                self.clear();
                Ok(handled)
            }
            "dispatch" if !self.private && self.source != 0 && self.rt.live() => {
                let name = value.strip_suffix('\n').unwrap_or(value);
                let a = self.active.as_ref().ok_or(STALE)?;
                let index = name
                    .strip_prefix('b')
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or(STALE)?;
                let rules = self.current_rules()?;
                if rules != a.opt.rules || !a.frame.buttons.iter().any(|(id, _)| id == name) {
                    return Err(STALE);
                }
                let text = if a.frame.preview.is_empty() {
                    a.frame.raw.clone()
                } else {
                    a.frame.preview.clone()
                };
                self.clear();
                self.preview_edit(
                    rules,
                    inkflow_project_data::pipeline::EditPlan {
                        text,
                        confirm: true,
                        job: Some(index),
                    },
                );
                Ok(handled)
            }
            "commit" if !self.private && !value.is_empty() => {
                let mut result = KeyResult {
                    handled: true,
                    commit: Some(value.to_owned()),
                };
                self.propose(&mut result, true);
                Ok(result)
            }

            _ => Err(STALE),
        }
    }

    pub fn live_key(&mut self, key: u32, shift: bool, token: u64, row: u32) -> Result<KeyResult> {
        self.live_input(key, shift as u32, token, row, "")
    }
    pub fn live_input(
        &mut self,
        key: u32,
        flags: u32,
        token: u64,
        row: u32,
        before_cursor: &str,
    ) -> Result<KeyResult> {
        use inkflow_project_data::Event;
        // Restore consumes the last acknowledged selection. It must reach input()
        // before a new physical event clears the history.
        if self.private || key == RESTORE {
            return self.input(key, flags, token, row);
        }
        if !self.page.composing || self.transient() {
            self.pending_context.clear();
            if self.source != 0
                && self.rt.permits_candidates()
                && character(key).is_some()
                && before_cursor.len() <= 1024
                && !before_cursor.contains('\0')
            {
                self.pending_context.push_str(before_cursor);
            }
        }
        // Keep one delivery in flight. A probe or a second key cannot settle the first.
        if let Some(pending) = self.receipt {
            if self
                .sent
                .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(3))
            {
                self.failed_delivery(pending, "unknown");
            } else {
                if key == POLL {
                    return Ok(KeyResult {
                        handled: false,
                        commit: None,
                    });
                }
                if self.typed.len() >= 128
                    || !(character(key).is_some() || matches!(key, 32 | BACK | ENTER | ESC))
                {
                    return Err(STALE);
                }
                self.typed.push_back((key, flags));
                if self.suspended.is_none() {
                    self.queue_next();
                }
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
        }
        if self.confirmation.is_none() {
            self.proposal = None;
            self.checkpoint = self
                .active
                .as_ref()
                .filter(|a| {
                    a.frame.composing
                        && (a.opt.rules.iter().any(|r| r.action == "emit")
                            || a.scoped()
                            || a.editor.module.is_some()
                            || a.editor.auto_commit
                            || a.editor.overflow
                            || matches!(key, 32 | 49..=57 | PICK | FINISH | ENTER | COMMIT_RAW)
                            || character(key).is_some_and(|c| c.is_ascii_punctuation()))
                })
                .map(|a| a.editor.snapshot());
        }
        let previous = if !self.page.raw.is_empty()
            && self.page.composing
            && self.page.tool == 0
            && !self.page.url
            && matches!(key, 32 | 49..=57 | PICK | FINISH)
        {
            self.checkpoint.clone()
        } else {
            None
        };
        self.feedback = None;
        self.recall = None;
        let pressed = press_event(key, self.page.composing);
        let before = (self.page.offset, self.page.selected);
        let token_before = self.page.token;
        self.proposed = None;
        if self.confirmation.is_none()
            && let Some(active) = &mut self.active
        {
            active.picked = None;
        }
        let result = self.input(key, flags, token, row);
        if self.starting.is_none() {
            self.pending_context.clear();
        }
        let result = result?;
        let selected = if self.confirmation.is_none() && self.source != 0 && self.rt.live() {
            self.active.as_mut().and_then(|a| a.picked.take())
        } else {
            None
        };
        if result.commit.is_some() {
            self.page.token = self.page.token.wrapping_add(1);
            self.reserve_receipt(result.commit.as_deref().unwrap());
            if let Some(active) = &mut self.active
                && active.opt.learning
                && self.source != 0
            {
                let segments = std::mem::take(&mut active.editor.feedback);
                let expected = segments.iter().map(|p| p.text.as_str()).collect::<String>();
                let rows: Vec<_> = if result.commit.as_deref() == Some(expected.as_str()) {
                    segments
                        .into_iter()
                        .flat_map(|p| p.words)
                        .filter(|(k, _)| active.editor.preferences_enabled || k.starts_with('\0'))
                        .map(|(k, w)| (k, w, 1))
                        .collect()
                } else {
                    vec![]
                };
                if !rows.is_empty() || !self.undo.is_empty() {
                    self.feedback = Some((self.receipt.unwrap(), active.opt.domain(), rows));
                }
            }
            if let Some(code) = previous
                && let Some(active) = self
                    .active
                    .as_ref()
                    .filter(|a| !a.scoped() && !a.frame.composing)
            {
                self.recall = Some((self.page.token, code, active.opt.clone(), Vec::new()));
            }
            self.proposed = selected
                .filter(|p| {
                    !self.active.as_ref().is_some_and(|a| a.frame.composing)
                        && result.commit.as_ref() == Some(p.word.2.as_ref().unwrap_or(&p.word.0))
                })
                .map(|p| (self.receipt_id(), p))
        }
        if let Some(a) = &mut self.active
            && a.opt.learning
            && !a.editor.changes.is_empty()
        {
            self.rt
                .feedback(a.opt.domain(), std::mem::take(&mut a.editor.changes));
        }
        if self.page.composing && self.page.status().is_empty() && self.rt.learning_warning() {
            self.page.details["status"] = "部分学习记录未保存，请检查存储及容量".into();
        }
        if token_before != self.page.token {
            self.rt
                .publish(self.source, Event::Composition(self.page.token));
            self.rt.publish(
                self.source,
                Event::Candidates(
                    self.page.token,
                    self.page.selected,
                    self.page.words.len() as u32,
                ),
            );
        }
        if let Some(event) = pressed {
            self.text_press(event);
            return Ok(result);
        }
        let r = &result;
        match key {
            _ if r.handled && r.commit.as_ref().is_some_and(|s| !s.is_empty()) => self.rt.publish(
                self.source,
                if key == ENTER {
                    Event::EnterCommit
                } else {
                    Event::Commit
                },
            ),
            UP | DOWN | PREV | NEXT | HIGHLIGHT
                if r.handled && (self.page.offset, self.page.selected) != before =>
            {
                self.rt.publish(self.source, Event::Select)
            }
            // Numbers can select a candidate or extend a literal identifier.
            ENTER => self.rt.publish(self.source, Event::Enter),
            32 | 49..=57 => self.rt.publish(self.source, Event::Typing),
            _ => {}
        }
        Ok(result)
    }
    fn reserve_receipt(&mut self, text: &str) {
        self.sent = Some(std::time::Instant::now());
        self.expected_chars = text.chars().count() as u32;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1u64 << 48);
        self.receipt = Some(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    }
    pub fn receipt_id(&self) -> u64 {
        self.receipt.unwrap_or(0)
    }
    fn delivery_event(&self, token: u64, status: &'static str) {
        if !self.private && self.source != 0 {
            self.rt.publish(self.source, Event::Delivery(token, status));
        }
    }
    fn restore_checkpoint(&mut self) {
        if let (Some(snap), Some(active)) = (self.checkpoint.take(), self.active.as_mut()) {
            let frame =
                active
                    .editor
                    .recover_delivery(snap, self.proposal.take(), active.frame.composing);
            if active.install(frame).is_ok() {
                if let Some(page) = self.suspended.as_mut() {
                    active.render(page);
                } else {
                    active.render(&mut self.page);
                }
            }
        }
    }
    pub fn failed_delivery(&mut self, token: u64, status: &'static str) {
        if self.receipt == Some(token) {
            self.receipt = None;
            self.feedback = None;
            self.recall = None;
            self.proposed = None;
            if status == "failed"
                && !self.private
                && self.source != 0
                && self.refresh_rules().is_ok()
            {
                self.restore_checkpoint();
                if self.suspended.is_none() {
                    self.queue_next();
                }
            }
            self.checkpoint = None;
            self.proposal = None;
            self.sent = None;
            if !self.page.details.is_object() {
                self.page.details = serde_json::json!({});
            }
            if self.page.status().is_empty() {
                self.page.details["status"] = "投递未确认，请核对输入位置".into();
            }
            self.delivery_event(token, status);
        }
    }
    pub fn acknowledge(&mut self, token: u64) {
        if !self.private && self.receipt == Some(token) && self.source != 0 {
            self.receipt = None;
            self.sent = None;
            self.proposal = None;
            self.checkpoint = None;
            if let Some((id, domain, mut rows)) = self.feedback.take()
                && id == token
                && let Ok(opt) = self.options()
                && opt.learning
                && opt.domain() == domain
                && self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.opt.revision == opt.revision && a.opt.rules == opt.rules)
            {
                if let Some(active) = &self.active
                    && active.opt.definition()["preference"]["feedback"] == true
                {
                    // Only expose this receipt's eligible segments. A policy can decline
                    // a unit update, but never supply a key, domain or arbitrary count.
                    let editor = &active.editor;
                    let result=editor.module.as_ref().and_then(|module|{
                        if rows.len()>64{return None}
                        let input=serde_json::json!({"event":"feedback","raw":"","items":rows.iter().map(|(code,text,_)|serde_json::json!({"reading":code,"text":text})).collect::<Vec<_>>()});
                        module.run(input,editor,std::time::Instant::now())?.accept
                    });
                    let mut accepted = result.unwrap_or_default().into_iter();
                    rows.retain(|_| accepted.next() == Some(true));
                }
                // Undo the original dictionary identities, never the typed layout codes.
                if let Some(info) = &mut self.recall {
                    info.3 = rows
                        .iter()
                        .map(|(code, word, _)| (code.clone(), word.clone()))
                        .collect();
                }
                let mut changes: Vec<_> = self
                    .undo
                    .drain(..)
                    .map(|(code, text)| (code, text, 0))
                    .collect();
                changes.extend(rows);
                self.rt.feedback(domain, changes);
                if !self.page.composing {
                    self.active = None;
                }
            }
            self.delivery_event(token, "delivered");
            self.delivered = true;
            if let Some((id, preference)) = self.proposed.take()
                && id == token
                && let Ok(opt) = self.options()
                && opt.plugin_learning
                && opt.rules == preference.rules
                && opt.scheme == preference.scheme
                && opt.learning_id == preference.domain
            {
                self.preference = Some(preference);
            }
        }
    }
    pub fn can_restore(&self) -> bool {
        self.recall.is_some() && self.receipt.is_some() && !self.private
    }
    pub fn committed(&mut self, count: u32, token: u64) {
        if token != 0 && self.receipt == Some(token) && count != self.expected_chars {
            self.failed_delivery(token, if count == 0 { "failed" } else { "partial" });
            return;
        }
        if count > 0 && !self.private {
            if token != 0 && self.receipt != Some(token) {
                return;
            }
            self.acknowledge(token);
            self.rt.publish(self.source, Event::Committed(count));
        }
    }
    pub fn text_press(&self, event: Event) {
        if !self.private {
            self.rt.publish(self.source, event);
        }
    }
    pub fn language_changed(&self, chinese: bool) {
        if !self.private {
            self.rt.publish(
                self.source,
                if chinese {
                    Event::Chinese
                } else {
                    Event::English
                },
            );
        }
    }
    pub fn draft_key(&mut self, key: u32) -> Result<KeyResult> {
        if self.confirmation.is_some()
            || self.private
            || !(matches!(
                key,
                32..=126
                    | BACK
                    | DELETE
                    | LEFT
                    | RIGHT
                    | HOME
                    | END
                    | UP
                    | DOWN
                    | PREV
                    | NEXT
                    | ESC
                    | ENTER
            ))
        {
            return Err(STALE);
        }
        self.refresh_rules()?;

        // These characters go to the task buffer, not the application.
        self.key_inner(key, 0, 0, 0)
    }
    // Only keys that never reached the engine are deferred. The frontends
    // revalidate the same target before each poll and clear this state on blur.
    fn queue_next(&mut self) {
        if self.confirmation.is_some() || (self.typed.is_empty() && self.waiting.is_none()) {
            return;
        }
        let token = self.page.token.wrapping_add(1);
        self.suspended = Some(std::mem::take(&mut self.page));
        self.page = Page {
            token,
            composing: true,
            pending: true,
            resuming: true,
            size: 1,
            details: serde_json::json!({"pending":true,"composing":true,"status":"继续输入"}),
            ..Default::default()
        };
        self.show_typed();
    }
    fn await_engine(&mut self, key: u32, flags: u32, failed: bool) -> Result<KeyResult> {
        self.active = None;
        if (ACTION_FIRST..=ACTION_LAST).contains(&key) {
            if !failed {
                let action = self
                    .route
                    .action((key - ACTION_FIRST) as usize)
                    .ok_or(STALE)?;
                self.waiting = Some((
                    key,
                    self.route.stamp(),
                    action["id"].as_str().ok_or(STALE)?.into(),
                    self.source,
                ));
            }
        } else {
            self.typed.push_front((key, flags));
        }
        let since = self.starting.get_or_insert_with(std::time::Instant::now);
        if !failed && since.elapsed() < std::time::Duration::from_secs(3) {
            self.queue_next();
            self.page.details["status"] = "正在启动引擎".into();
        } else {
            self.starting = None;

            self.waiting = None;
            // Never silently submit literal keystrokes on startup failure.
            let raw: String = self
                .typed
                .drain(..)
                .filter_map(|(k, _)| match k {
                    32 => Some(' '),
                    ENTER => Some('\n'),
                    _ => character(k),
                })
                .collect();
            if self.private || raw.is_empty() {
                self.clear();
                if !self.private {
                    self.page.details = serde_json::json!({"status":"引擎未就绪，动作已取消"});
                }
            } else {
                let rules = self.current_rules()?;
                if let Some(plan) = advance(&rules, raw, 0, self.source != 0 && self.rt.live()) {
                    self.preview_edit(rules, plan);
                } else {
                    self.delivery_event(self.page.token, "blocked");
                }
            }
        }
        Ok(KeyResult {
            handled: true,
            commit: None,
        })
    }
    pub fn input(&mut self, key: u32, flags: u32, token: u64, row: u32) -> Result<KeyResult> {
        self.refresh_rules()?;
        if key == WIDTH {
            if self.private || self.page.composing {
                return Ok(KeyResult::default());
            }
            if flags & 4 == 0 {
                self.options()?;
                self.route.toggle_width();
                self.page.token = self.page.token.wrapping_add(1);
            }
            return Ok(KeyResult {
                handled: true,
                commit: None,
            });
        }
        if key == RESTORE {
            if self.private
                || !self.delivered
                || self.page.composing
                || self.source == 0
                || token != self.page.token
            {
                return Err(STALE);
            }
            let (id, raw, original, learned) = self.recall.take().ok_or(STALE)?;
            let mut opt = self.options()?;
            opt.count = opt.count.min(self.page_limit);
            if id != token || original != opt {
                return Err(STALE);
            }
            let editor = opt.open(self.rt.as_ref())?;
            let mut active = Active::<H>::new(opt, editor, self.page_limit);
            active.route = Some(self.route.clone());
            active.stamp = self.route.stamp();
            let frame = active.editor.restore(raw);
            let result = active.install(frame)?;
            if active.frame.words.is_empty() {
                return Err(STALE);
            }
            active.render(&mut self.page);
            self.active = Some(active);
            self.undo = learned;
            self.delivered = false;
            return Ok(result);
        }
        if self.confirmation.is_some() {
            let result = self.decide(key, flags, token, row)?;
            self.queue_next();
            return Ok(result);
        }
        if self.suspended.is_some() {
            if key == POLL && token != self.page.token {
                return Err(STALE);
            }
            if key == ESC {
                self.clear();
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
            if self.starting.is_some() && key == BACK {
                self.typed.pop_back();
                if self.typed.is_empty() {
                    self.clear();
                } else {
                    self.show_typed();
                }
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
            if key != POLL {
                if self.typed.len() >= 128 {
                    return Ok(KeyResult::default());
                }
                if character(key).is_none() && !matches!(key, 32 | BACK | ENTER) {
                    return Err(STALE);
                }
                self.typed.push_back((key, flags));
            }
            let generation = self.page.token;
            self.page = self.suspended.take().unwrap();
            self.page.token = generation;
            let (code, flags) = if let Some((code, stamp, id, source)) = self.waiting.take() {
                self.options()?;
                if self
                    .starting
                    .is_some_and(|at| at.elapsed() >= std::time::Duration::from_secs(3))
                    && stamp == self.route.stamp()
                {
                    return self.await_engine(code, 0, true);
                }
                if self.source != source
                    || stamp != self.route.stamp()
                    || self
                        .route
                        .action((code - ACTION_FIRST) as usize)
                        .is_none_or(|a| a["id"] != id)
                {
                    self.starting = None;
                    self.pending_context.clear();
                    self.page.details = serde_json::json!({"status":"目标已变化，动作已取消"});
                    self.queue_next();
                    return Ok(KeyResult {
                        handled: true,
                        commit: None,
                    });
                }
                (code, 0)
            } else {
                self.typed.pop_front().ok_or(STALE)?
            };
            let mut result = match self.key_inner(code, flags, 0, 0) {
                Ok(r) => {
                    self.starting = None;
                    r
                }
                Err(PREPARING) => return self.await_engine(code, flags, false),
                Err(_) if self.starting.is_some() => return self.await_engine(code, flags, true),
                Err(code) => {
                    self.clear();
                    return Err(code);
                }
            };
            if !result.handled && result.commit.is_none() {
                result.commit = if code == 32 {
                    Some(" ".into())
                } else {
                    character(code).map(|c| c.to_string())
                };
            }
            result.handled = true;
            self.propose(&mut result, false);
            self.queue_next();
            return Ok(result);
        }
        if (ACTION_FIRST..=ACTION_LAST).contains(&key) {
            if self.private {
                return Ok(KeyResult::default());
            }
            if flags & 4 != 0 {
                return Ok(KeyResult {
                    handled: true,
                    commit: None,
                });
            }
            self.options()?;
            let action = self
                .route
                .action((key - ACTION_FIRST) as usize)
                .ok_or(STALE)?;
            if self.page.composing {
                let active = self.active.as_ref().ok_or(STALE)?;
                if token == 0
                    || token != self.page.token
                    || active.stamp != self.route.stamp()
                    || action["edit"] != true
                    || action["owner"] != format!("scheme.{}", active.opt.project)
                    || self.page.tool != 0
                    || self.page.url
                    || active.scoped()
                    || action["scope"]["candidates"] == true && self.page.words.is_empty()
                {
                    return Err(STALE);
                }
            } else if token != self.route.stamp() || action["edit"] == true {
                return Err(STALE);
            }
        }
        if !self.page.composing {
            self.undo.clear()
        }
        let mut result = self.key_inner(key, flags, token, row);
        if matches!(result, Err(PREPARING)) {
            if self.private
                || (character(key).is_none() && !(ACTION_FIRST..=ACTION_LAST).contains(&key))
            {
                return Ok(KeyResult::default());
            }
            return self.await_engine(key, flags, false);
        }
        if !(F1..=F8).contains(&key)
            && let Ok(r) = &mut result
        {
            self.propose(r, false)
        }

        result
    }
    fn key_inner(&mut self, key: u32, flags: u32, token: u64, row: u32) -> Result<KeyResult> {
        let shift = flags & 1 != 0;
        if key == POLL && (token != self.page.token || !self.page.pending) {
            return Err(STALE);
        }
        if matches!(key, PREV | NEXT) && token != 0 && token != self.page.token {
            return Err(STALE);
        }
        if (F1..=F8).contains(&key) {
            let Some((name, _)) = self
                .active
                .as_ref()
                .and_then(|a| a.frame.buttons.get((key - F1) as usize))
                .filter(|_| self.page.composing)
            else {
                return Ok(KeyResult::default());
            };
            return self.ui_command(self.page.token, &format!("dispatch:{name}\n"));
        }
        let pointed = matches!(key, PICK | HIGHLIGHT | REMOVE | FIRST | LAST | REPLACE);
        if pointed && (token != self.page.token || row as usize >= self.page.words.len()) {
            return Err(STALE);
        }
        if key == CARET
            && (token != self.page.token
                || !self.page.composing
                || !self.page.display.is_char_boundary(row as usize))
        {
            return Err(STALE);
        }
        if matches!(key, REMOVE | FIRST | LAST) {
            let flag = if key == REMOVE { CAN_REMOVE } else { CAN_EDGE };
            if self.page.actions[row as usize] & flag == 0 {
                return Err(STALE);
            }
        }
        if key == OFFER {
            if self.private || self.source == 0 || self.page.composing || !self.rt.live() {
                return Ok(KeyResult::default());
            }
            let event = if std::mem::take(&mut self.delivered) {
                "delivered"
            } else {
                "focus"
            };
            let opt = self.options()?;
            if !opt.rules.iter().any(|r| r.action == "offer") {
                return Ok(KeyResult::default());
            }
            let mut a = Active::<H>::from_request(
                opt,
                self.page_limit,
                "",
                None,
                String::new(),
                self.rt.as_ref(),
            )?;
            a.offer = Some(event);
            a.install(Frame {
                handled: true,

                composing: true,
                size: a.opt.count,
                ..Default::default()
            })?;
            a.schedule(self.rt.as_ref(), true);
            a.render(&mut self.page);
            self.active = Some(a);
            return Ok(KeyResult {
                handled: true,
                commit: None,
            });
        }
        if self.active.as_ref().is_some_and(|a| a.offer.is_some())
            && !pointed
            && !matches!(key, POLL | ESC | PREV | NEXT | UP | DOWN | EXPAND | FINISH)
            && (self.page.words.is_empty() || !matches!(key, 32 | 49..=57))
        {
            // An idle offer is dismissed by the same key that starts the new input.
            let before = std::mem::take(&mut self.pending_context);
            self.clear();
            self.pending_context = before;
            self.active = None;
        }
        let mut key = key;
        if !self.page.composing && !pointed {
            let mut opt = self.options()?;
            // Retire native sessions even if this key bypasses the engine.
            if self.active.as_ref().is_some_and(|a| {
                a.opt.rules != opt.rules || a.route.is_some() && a.stamp != self.route.stamp()
            }) {
                self.active = None;
            }
            let mut local = None;
            if (ACTION_FIRST..=ACTION_LAST).contains(&key) {
                let a = self
                    .route
                    .action((key - ACTION_FIRST) as usize)
                    .ok_or(STALE)?;
                if let Some(name) = a["toggle"].as_str() {
                    let id = format!("{}.{}", a["owner"].as_str().ok_or(STALE)?, name);
                    if self.route.toggle(&id)? {
                        self.pending_context.clear();
                        self.page.token = self.page.token.wrapping_add(1);
                        return Ok(KeyResult {
                            handled: true,
                            commit: None,
                        });
                    }
                }
                if let Some(prefix) = a["prefix"].as_str() {
                    let prefix = prefix.to_string();
                    let owner = a["owner"]
                        .as_str()
                        .and_then(|s| s.strip_prefix("plugin."))
                        .ok_or(STALE)?;
                    let mut active = Active::<H>::from_request(
                        opt,
                        self.page_limit,
                        owner,
                        a.get("lookup"),
                        prefix.clone(),
                        self.rt.as_ref(),
                    )?;
                    active.before_cursor = std::mem::take(&mut self.pending_context);
                    active.continuation = a["continuation"].as_str().unwrap_or_default().into();
                    let result = active.run(Action::Recode(prefix))?;
                    active.schedule(self.rt.as_ref(), self.rt.permits_candidates());
                    active.render(&mut self.page);
                    self.active = Some(active);
                    return Ok(result);
                }
            }
            if let Some(ch) = character(key) {
                let input = ch.to_string();
                let fields = Fields {
                    text: &input,
                    ..Default::default()
                };
                for r in opt
                    .rules
                    .iter()
                    .filter(|r| r.key_rule() && r.condition.accepts_key(flags) && r.matches(fields))
                {
                    match r.action.as_str() {
                        "temporary" => {
                            local = Some(r.clone());
                            break;
                        }
                        "map" => {
                            key = mapped(&r.to);
                            break;
                        }
                        "emit" => {
                            if let Some(value) = r.output(fields, 256) {
                                let active = Active::<H>::from_request(
                                    opt.clone(),
                                    self.page_limit,
                                    &r.owner,
                                    None,
                                    String::new(),
                                    self.rt.as_ref(),
                                )?;
                                self.checkpoint = Some(active.editor.snapshot());
                                self.active = Some(active);
                                return Ok(KeyResult {
                                    handled: true,
                                    commit: Some(value),
                                });
                            }
                        }
                        "consume" => {
                            return Ok(KeyResult {
                                handled: true,
                                commit: None,
                            });
                        }
                        "pass" => return Ok(KeyResult::default()),
                        _ => {}
                    }
                }
            }
            opt.count = opt.count.min(self.page_limit);
            if let Some(rule) = local {
                let mut active = Active::<H>::from_request(
                    opt,
                    self.page_limit,
                    &rule.owner,
                    rule.dictionary.as_deref(),
                    String::new(),
                    self.rt.as_ref(),
                )?;
                active.editor.ends = rule.ends;
                active.editor.suffix = rule.suffix;
                self.active = Some(active);
            } else if let Some(ch) = self.route.wide_literal(key) {
                return Ok(KeyResult {
                    handled: true,
                    commit: Some(ch.to_string()),
                });
            } else if opt.scheme.is_empty() {
                self.active = None;
                return Ok(KeyResult::default());
            } else if self.active.as_ref().is_none_or(|a| {
                a.opt != opt
                    || a.scoped()
                    || a.editor
                        .module
                        .as_ref()
                        .is_some_and(crate::module::Module::stopped)
            }) {
                // An unbound key must reach the application even on a cold start.
                // Waiting for a dictionary would force us to replay it as text.
                if !opt.project.is_empty()
                    && let Some(c) = character(key)
                {
                    use inkflow_project_data::schemes::{bindings, position};
                    let item = opt.definition();
                    let mut keys = bindings(item, &opt.values).peekable();
                    if keys.peek().is_some()
                        && !keys.any(|(k, _)| {
                            position(k)
                                .map_or_else(|| k.starts_with(c), |n| n == key_position(flags))
                        })
                    {
                        return Ok(KeyResult::default());
                    }
                }
                let engine = match opt.open(self.rt.as_ref()) {
                    Ok(engine) => engine,
                    Err(10) if self.rt.live() && self.starting.is_none() => {
                        return Ok(KeyResult::default());
                    }
                    Err(e) => {
                        return Err(e);
                    }
                };
                let mut active = Active::<H>::new(opt, engine, self.page_limit);
                if active.editor.module.is_some() {
                    active.editor.modes = self.route.scheme_modes(&active.opt.project);
                }
                if !self.private {
                    active.route = Some(self.route.clone());
                    active.stamp = self.route.stamp();
                }
                self.active = Some(active);
            } else if let Some(active) = &mut self.active
                && active.opt.learning
                && active.editor.preferences_enabled
            {
                // A cancelled composition can retain an editor opened while
                // the asynchronous preference store was still loading.
                active.editor.preferences = self.rt.preferences(
                    &active.opt.domain(), active.editor.create_words,
                )?;
            }
            if let Some(active) = &mut self.active {
                active.before_cursor = std::mem::take(&mut self.pending_context);
                if let Some(pref) = &self.preference
                    && active.opt.plugin_learning
                    && active.opt.rules == pref.rules
                    && active.opt.scheme == pref.scheme
                    && active.opt.learning_id == pref.domain
                {
                    active.preference = Some((pref.raw.clone(), pref.word.clone()));
                } else {
                    self.preference = None;
                    active.preference = None;
                }
            }
        }
        let a = self.active.as_mut().ok_or(STALE)?;
        if !self.page.composing
            && self.checkpoint.is_none()
            && (a.scoped() || a.editor.module.is_some() || a.editor.auto_commit)
        {
            self.checkpoint = Some(a.editor.snapshot());
        }
        let p = &mut self.page;
        let composing = p.composing;
        let len = p.words.len() as u32;
        let mut done = KeyResult {
            handled: true,
            commit: None,
        };
        if key == POLL {
            if token != p.token || !composing {
                return Err(STALE);
            }
            if !a.suggestions.is_empty() {
                let expired = a.deadline.is_some_and(|t| std::time::Instant::now() >= t);
                let original = a.original.as_ref().ok_or(STALE)?;
                let merged = a
                    .pages
                    .as_ref()
                    .map_or(a.frame.words.len(), |p| p.0.words.len());
                a.suggestions.retain(|(index, job)| {
                    if expired {
                        return false;
                    }
                    let Some(result) = job.take() else {
                        return true;
                    };
                    if let Ok(text) = result
                        && let Some(value) = candidates::Response::read(
                            &a.opt.rules[*index],
                            text,
                            candidates::limit(&a.opt.rules[*index], original).min(
                                if a.opt.rules[*index].action == "rank" {
                                    merged
                                } else {
                                    original.words.len()
                                },
                            ),
                            original,
                        )
                    {
                        a.resolved.insert(*index, value);
                    }
                    false
                });
                if a.suggestions.is_empty() {
                    let mut projected = original.clone();
                    // Re-decode a frozen revision once, after all providers have replied.
                    // Never feed generated edges back to a predictor.
                    if a.suggestions.is_empty()
                        && a.rank_from == 0
                        && !a.scoped()
                        && !a.editor.filtered()
                    {
                        a.editor.suggestions = a
                            .resolved
                            .values()
                            .flat_map(|r| r.edges.iter().cloned())
                            .take(128)
                            .collect();
                        if !a.editor.suggestions.is_empty() {
                            projected = a.editor.frame();
                            for response in a.resolved.values_mut() {
                                response.remap(original, &projected)
                            }
                            a.original = Some(projected.clone());
                        }
                    }
                    a.project(projected);
                    a.schedule_rank(self.rt.as_ref());
                    if a.offer.is_some() && a.frame.words.is_empty() && a.suggestions.is_empty() {
                        self.clear();
                        return Ok(done);
                    }
                    a.render(p);
                    return Ok(done);
                }
                return Ok(KeyResult::default());
            }
            return Err(STALE);
        }

        a.suggestions.clear();
        a.original = None;
        p.pending = false;
        let mut bound = false;
        if let Some(c) = character(key)
            && (!a.editor.keys.is_empty() || !a.editor.positions.is_empty())
        {
            let pos = key_position(flags);
            if let Some(label) = a
                .editor
                .positions
                .get(&pos)
                .or_else(|| a.editor.keys.get(&c))
            {
                key = mapped(&label.to_string());
                bound = true;
            } else if !composing || !c.is_ascii_digit() && !a.editor.ends.contains(c) {
                return Ok(KeyResult::default());
            }
        }
        // Resolve the scheme's keys before ordinary plugin transformations.
        if composing
            && !bound
            && let Some(ch) = character(key)
            && !a.frame.continuation.contains(ch)
        {
            let input = ch.to_string();
            let fields = Fields {
                text: &input,
                raw: &p.raw,
                composing: true,
                ..Default::default()
            };
            for rule in a
                .opt
                .rules
                .iter()
                .filter(|r| r.key_rule() && r.condition.accepts_key(flags) && r.matches(fields))
            {
                match rule.action.as_str() {
                    "recode" => {
                        if !a.frame.recode {
                            a.frame.status = "当前组合不能整体改码".into();
                            a.render(p);
                            return Ok(done);
                        }
                        let code = rule.to.clone();
                        let mut result = a.run(Action::Recode(code))?;
                        if !result.handled {
                            result.handled = true;
                            a.frame.status = "引擎拒绝改码".into();
                        }
                        a.schedule(self.rt.as_ref(), self.rt.permits_candidates());
                        a.render(p);
                        return Ok(result);
                    }
                    "map" => {
                        key = mapped(&rule.to);
                        break;
                    }
                    "pass" => return Ok(KeyResult::default()),
                    "consume" => return Ok(done),
                    "emit" if !rule.code.is_empty() || rule.condition != Default::default() => {
                        let Some(value) = rule.output(fields, 256) else {
                            continue;
                        };
                        done.commit = Some(value);
                        if composing {
                            a.run(Action::Clear)?;
                            a.render(p);
                        }
                        return Ok(done);
                    }
                    _ => {}
                }
            }
        }
        let character = match key {
            32..=126 => char::from_u32(key),
            0x1000000..=0x110ffff => char::from_u32(key - 0x1000000),
            _ => None,
        };
        if composing
            && character
                .is_some_and(|c| a.editor.ends.contains(c) && !a.frame.continuation.contains(c))
        {
            if a.filtered_empty {
                return Ok(done);
            }
            let mut result = if len > 0 {
                a.pick(p.selected, FINISH)?
            } else {
                let raw = p.raw.clone();
                a.run(Action::Clear)?;
                KeyResult {
                    handled: true,
                    commit: Some(raw),
                }
            };
            if let Some(text) = &mut result.commit {
                if !a.editor.suffix.is_empty() && text.ends_with(&a.editor.suffix) {
                    text.truncate(text.len() - a.editor.suffix.len())
                }
                text.push(character.unwrap());
            }
            a.render(p);
            return Ok(result);
        }
        if composing
            && a.editor
                .max_code
                .is_some_and(|n| a.frame.raw[a.editor.start()..].chars().count() >= n)
            && character.is_some_and(|c| a.editor.initial.contains(c))
            && a.frame.caret == a.frame.raw.len()
        {
            if !a.editor.overflow
                || len == 0
                || a.frame.words[p.selected as usize].2 == "literal"
                || a.frame.references[p.selected as usize].end != Some(a.frame.raw.len())
            {
                a.frame.status = "已满码，请先选词或删除".into();
                a.render(p);
                return Ok(done);
            }
            let mut result = a.pick(p.selected, PICK)?;
            if result.commit.is_some() {
                let prior = std::mem::take(&mut a.editor.feedback);
                let tail = a.run(Action::Key(key, flags))?;
                if let Some(text) = tail.commit {
                    result.commit.as_mut().unwrap().push_str(&text)
                }
                a.editor.feedback = prior;
                if !self.private {
                    a.schedule(self.rt.as_ref(), self.rt.permits_candidates());
                }
            }
            a.render(p);
            return Ok(result);
        }
        let managed = !shift
            && !bound
            && (!a.editor.keys.is_empty()
                || !a.editor.positions.is_empty()
                || !character.is_some_and(|c| a.frame.continuation.contains(c)));
        let slot = character
            .and_then(|c| {
                if a.frame.select_keys.is_empty() {
                    "123456789".find(c)
                } else {
                    a.frame.select_keys.chars().position(|ch| ch == c)
                }
            })
            .map(|i| i as u32);
        let confirm_key = key == 32 && a.editor.confirm != "enter"
            || key == ENTER
                && a.editor.confirm != "space"
                && !a
                    .editor
                    .decisions
                    .as_array()
                    .is_some_and(|d| d.iter().any(|s| s == "enter"));
        let chosen = if managed && confirm_key && len > 0 {
            Some(p.selected)
        } else {
            slot.filter(|&i| managed && i < len)
        };
        let result = match key {
            ESC if a.reviewed.is_some() => {
                a.reviewed = None;
                a.expanded = false;
                a.frame.status.clear();
                done
            }
            _ if chosen.is_some() => a.pick(chosen.unwrap(), PICK)?,
            _ if composing
                && a.editor.punctuation
                && len > 0
                && character.is_some_and(|c| {
                    c.is_ascii_punctuation() && c != '\'' && !a.frame.continuation.contains(c)
                }) =>
            {
                let mut picked = a.pick(p.selected, FINISH)?;
                if let Some(value) = &mut picked.commit {
                    let punct = a.editor.punct(character.unwrap());
                    value.push(punct);
                    if let Some(segment) = a.editor.feedback.last_mut() {
                        segment.text.push(punct)
                    }
                }
                picked
            }
            _ if managed && slot.is_some() && len > 0 => done,
            _ if managed
                && len == 0
                && a.filtered_empty
                && (confirm_key
                    || slot.is_some()
                    || key == FINISH
                    || character.is_some_and(|c| c.is_ascii_punctuation() && c != '\'')) =>
            {
                done
            }
            UP if managed && p.selected > 0 => a.pick(p.selected - 1, HIGHLIGHT)?,
            DOWN if managed && p.selected + 1 < len => a.pick(p.selected + 1, HIGHLIGHT)?,
            UP if managed && p.offset > 0 => a.turn(true)?,
            DOWN if managed && p.has_next => a.turn(false)?,
            UP | DOWN if managed && len > 0 => done,

            PREV | NEXT if len > 0 => a.turn(key == PREV)?,
            EXPAND if composing => {
                a.expanded = !a.expanded;
                done
            }
            PICK | HIGHLIGHT | REPLACE | REMOVE | FIRST | LAST => a.pick(row, key)?,
            FINISH if len > 0 => a.pick(p.selected, key)?,
            PUNCT => {
                a.chinese = !a.chinese;
                self.punctuation = Some(a.chinese);
                a.opt.chinese = a.chinese;
                a.run(Action::AsciiPunct(!a.chinese))?
            }
            // An explicit language switch is independent of editor/bindings.
            COMMIT_RAW if composing => {
                done.commit = Some(p.raw.clone());
                a.run(Action::Clear)?;
                done
            }
            CARET => {
                let raw = a.editor.raw_at(&a.frame, row as usize).ok_or(STALE)?;
                a.run(Action::Caret(raw as u32))?
            }
            SYLLABLE_LEFT | SYLLABLE_RIGHT | ERASE_SYLLABLE if composing => {
                a.run(Action::Key(key, 0))?
            }
            ACTION_FIRST..=ACTION_LAST if composing => {
                let action = self
                    .route
                    .action((key - ACTION_FIRST) as usize)
                    .ok_or(STALE)?;
                let name = action["id"]
                    .as_str()
                    .and_then(|s| s.rsplit('.').next())
                    .ok_or(STALE)?;
                a.run(Action::Edit(name.into()))?
            }

            _ => {
                if !(matches!(key, 32..=126 | BACK | DELETE | LEFT | RIGHT | HOME | END)
                    || composing && matches!(key, ENTER | ESC | UP | DOWN | PREV | NEXT)
                    || key >= 0x1000000)
                {
                    return Ok(KeyResult::default());
                }
                let result = a.run(Action::Key(key, flags & 0xffff000d))?;
                if a.editor.auto_commit
                    && character.is_some()
                    && a.original.is_none()
                    && a.frame.continuation.is_empty()
                    && a.frame.words.len() == 1
                    && a.frame.unique
                    && !a
                        .opt
                        .rules
                        .iter()
                        .any(|r| matches!(r.action.as_str(), "suggest" | "predict" | "rank"))
                    && a.frame.references[0].end == Some(a.frame.raw.len())
                    && a.pages.is_none()
                    && a.frame.caret == a.frame.raw.len()
                {
                    a.pick(0, PICK)?
                } else {
                    result
                }
            }
        };
        if !self.private && !matches!(key, UP | DOWN | PREV | NEXT | HIGHLIGHT | EXPAND) {
            a.schedule(self.rt.as_ref(), self.rt.permits_candidates());
        }
        a.render(p);
        Ok(result)
    }
}

pub trait Job {
    fn take(&self) -> Option<std::result::Result<String, &'static str>>;
}
/// The driver owns I/O and process lifetimes. No platform handles enter the decoder.
pub trait Host {
    type Workers: Default;
    type Pending: Job;
    type Edit;
    fn learning_warning(&self) -> bool;
    fn feedback(&self, domain: String, rows: Vec<(String, String, i32)>);
    fn resources(&self) -> &crate::resources::Resources;
    fn open_object(&self, entry: &serde_json::Value) -> Result<std::fs::File>;
    fn modes(&self) -> &crate::routing::Shared;
    fn permits_algorithm(&self) -> bool;
    fn live(&self) -> bool;
    fn permits_candidates(&self) -> bool {
        self.live()
    }
    fn with_options<T>(&self, read: impl FnOnce(&Options) -> T) -> Result<T>;
    fn input_options(&self, personal: bool, app: &str) -> Result<Options>;
    fn still_authorized(&self, active: &Options, app: &str, private: bool) -> Result<bool>;

    fn preferences(
        &self,
        domain: &str,
        consistent: bool,
    ) -> std::result::Result<std::sync::Arc<std::collections::BTreeMap<(String, String), i32>>, i32>;
    fn bind_routes(
        &self,
        source: u64,
        stamp: u64,
        rev: &str,
        bindings: impl FnOnce() -> Vec<String>,
    );
    fn candidate(&self, rule: &Rule, request: String, workers: &mut Self::Workers)
    -> Self::Pending;
    fn suggestion(&self, rule: &Rule, request: String) -> Self::Pending;
    #[cfg(not(windows))]
    fn begin_edit(&self, source: u64, spec: &str) -> Option<Self::Edit>;
    fn plugin_route(&self, source: u64, route: &str, invoke: bool) -> bool;
    fn focus_events(&self, source: u64, app: &str);
    fn blur_events(&self, source: u64);
    fn publish(&self, source: u64, event: Event);
}
