#[path = "algorithms.rs"]
pub(crate) mod algorithms;
use crate::{Decoder, Dictionary, Lexeme};
use std::{collections::BTreeMap, sync::Arc};
#[allow(dead_code)]
mod keys {
    include!("../../bindings/generated/actions.rs");
}
use crate::module::{Module, Output};
use keys::*;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    pub tag: Option<String>,
    pub end: Option<usize>,
    pub reading: Option<String>,
    pub parts: Vec<crate::search::Part>,
    pub boundaries: Vec<usize>,
}

#[derive(Default, Clone)]
pub struct Frame {
    pub handled: bool,
    pub commit: Option<String>,
    pub raw: String,
    pub caret: usize,
    pub display: String,
    pub cursor: usize,
    pub anchor: Option<usize>,
    pub selection: [usize; 2],
    pub preview: String,
    pub unique: bool,
    pub select_keys: String,
    pub continuation: String,
    pub recode: bool,
    pub select_labels: Vec<String>,
    pub highlighted: u32,
    pub offset: u32,
    pub size: u32,
    pub has_next: bool,
    pub status: String,
    pub buttons: Vec<(String, String)>,
    pub words: Vec<(String, String, String)>,
    pub composing: bool,
    pub references: Vec<Selection>,
    // Scores belong to this projection, never to persistent selection identities.
    pub(crate) scores: Vec<Option<f64>>,
    pub permissions: Vec<u32>,
}
#[derive(Clone)]
pub(crate) struct Snapshot {
    raw: String,
    caret: usize,
    confirmed: Vec<(usize, String, [String; 2])>,
    feedback: Vec<Feedback>,
    output: Option<Output>,
    faulted: bool,
    quotes: [bool; 2],
}
#[derive(Clone)]
pub(crate) struct Feedback {
    pub text: String,
    pub words: Vec<(String, String)>,
}
#[derive(Clone)]
pub enum Action {
    Edit(String),
    Key(u32, u32),
    Paired(u8),
    Clear,
    Caret(u32),
    AsciiPunct(bool),
    Recode(String),

    Select(Selection, String),
    Delete(Selection, String),
}
pub struct Composition {
    dict: Option<Arc<Dictionary>>,
    assembly: algorithms::Assembly,
    raw: String,
    caret: usize,
    confirmed: Vec<(usize, String, [String; 2])>,
    chinese: bool,
    quotes: [bool; 2],
    decoder: Decoder,
    pub(crate) threshold: i32,
    pub(crate) boost: f64,
    pub(crate) preference_cap: i32,
    pub table: BTreeMap<String, Vec<(String, f64, String)>>,
    pub traditional: bool,
    pub auto_commit: bool,
    pub(crate) confirm: String,
    pub(crate) retain_invalid: bool,
    unique: bool,
    pub(crate) ends: String,
    pub(crate) suffix: String,
    pub(crate) initial: String,
    pub(crate) punctuation: bool,
    pub(crate) max_code: Option<usize>,
    pub(crate) overflow: bool,
    pub(crate) learn_table: bool,
    pub(crate) create_words: bool,
    pub(crate) preferences_enabled: bool,
    pub(crate) reverse: Option<Arc<crate::index::Index>>,
    pub(crate) reverse_key: String,
    pub(crate) index: Option<Arc<crate::index::Index>>,
    pub(crate) paged: bool,
    positions_page: Vec<usize>,
    pub(crate) module: Option<Module>,
    pub(crate) token_modes: bool,
    pub(crate) keys: BTreeMap<char, char>,
    pub(crate) positions: BTreeMap<u16, char>,
    pub(crate) decisions: serde_json::Value,
    pub(crate) word_code: Vec<usize>,
    pub(crate) options: serde_json::Value,
    pub(crate) modes: serde_json::Value,
    pub(crate) direct: bool,
    output: Option<Output>,
    faulted: bool,
    retry: Option<(Snapshot, String, Snapshot)>,
    decision_frame: Option<Box<Frame>>,
    pub(crate) prefix_search: bool,
    pub continuation: String,
    pub entries: Vec<Arc<crate::config::Entries>>,
    pub project_table: Arc<crate::config::Table>,
    pub preferences: Arc<BTreeMap<(String, String), i32>>,
    pub(crate) feedback: Vec<Feedback>,
    pub changes: Vec<(String, String, i32)>,
    pub suggestions: Vec<Lexeme>,
    breaks: Vec<usize>,
    size: u32,
}
pub(crate) fn expand(value: &str) -> String {
    if !value.contains("{{") {
        return value.into();
    }
    let local = jiff::ZonedDateTime::now();
    let mut value = value.replace("{{nl}}", "\n");
    let days = [
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
        "星期日",
    ];
    value = value.replace(
        "{{weekday}}",
        days[local.weekday().to_monday_zero_offset() as usize],
    );
    for (key, fmt) in [
        ("date", "%Y-%m-%d"),
        ("time", "%H:%M"),
        ("year", "%Y"),
        ("month", "%m"),
        ("day", "%d"),
    ] {
        let tag = format!("{{{{{key}}}}}");
        if value.contains(&tag) {
            value = value.replace(&tag, &local.strftime(fmt).to_string())
        }
    }
    value
}
impl Composition {
    pub(crate) fn new(
        size: u32,
        chinese: bool,
        dict: Option<Arc<Dictionary>>,
        assembly: algorithms::Assembly,
    ) -> Self {
        Self {
            dict,
            assembly,
            continuation: Default::default(),
            auto_commit: false,
            confirm: "space".into(),
            retain_invalid: false,
            unique: false,
            ends: String::new(),
            suffix: String::new(),
            initial: String::new(),
            punctuation: false,
            max_code: None,
            overflow: false,
            learn_table: false,
            create_words: false,
            preferences_enabled: true,
            index: None,
            paged: false,
            positions_page: vec![],
            reverse: None,
            reverse_key: String::new(),
            module: None,
            token_modes: false,
            keys: Default::default(),
            positions: Default::default(),
            decisions: Default::default(),
            word_code: vec![],
            options: Default::default(),
            modes: Default::default(),
            output: None,
            direct: false,
            faulted: false,
            retry: None,
            decision_frame: None,
            prefix_search: false,
            raw: String::new(),
            caret: 0,
            confirmed: vec![],
            chinese,
            quotes: [false; 2],
            decoder: Default::default(),
            threshold: 1,
            boost: 3.,
            preference_cap: 5,
            table: Default::default(),
            traditional: false,
            entries: Default::default(),
            project_table: Default::default(),
            preferences: Default::default(),
            feedback: vec![],
            changes: vec![],
            suggestions: vec![],
            breaks: vec![],
            size,
        }
    }
    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            raw: self.raw.clone(),
            caret: self.caret,
            confirmed: self.confirmed.clone(),
            feedback: self.feedback.clone(),
            output: self.output.clone(),
            faulted: self.faulted,
            quotes: self.quotes,
        }
    }
    pub(crate) fn restore(&mut self, snap: Snapshot) -> Frame {
        self.raw = snap.raw;
        self.caret = snap.caret;
        self.confirmed = snap.confirmed;
        self.feedback = snap.feedback;
        self.output = snap.output;
        self.faulted = snap.faulted;
        self.quotes = snap.quotes;
        let frame = self.frame();
        if let Some(stops) = self.output.as_ref().and_then(|o| o.stops.as_ref()) {
            self.breaks = stops.clone();
        }
        frame
    }
    pub fn start(&self) -> usize {
        self.confirmed.last().map_or(0, |x| x.0)
    }
    pub fn prefix(&self) -> String {
        self.confirmed.iter().map(|x| x.1.as_str()).collect()
    }
    pub(crate) fn recover_delivery(
        &mut self,
        snap: Snapshot,
        proposal: Option<String>,
        continuing: bool,
    ) -> Frame {
        let tail = self.snapshot();
        let mut frame = self.restore(snap.clone());
        if let Some(text) = proposal
            && (continuing || !frame.composing)
        {
            // Keep the exact post-commit state, including an empty raw buffer.
            // A retry requires a user decision and goes through the commit rules again.
            self.retry = Some((snap, text.clone(), tail));
            frame.words.clear();
            frame.references.clear();
            frame.scores.clear();
            frame.permissions.clear();
            frame.preview.clear();
            frame.display = text;
            frame.cursor = frame.display.len();
            frame.composing = true;
            frame.status = "未写入，回车重试、退格恢复或 Esc 取消".into();
        }
        frame
    }
    fn reset(&mut self) {
        self.assembly.clear();
        self.decoder.graph = Default::default();
        self.retry = None;
        self.decision_frame = None;
        self.positions_page.clear();
        self.faulted = false;
        self.output = None;
        self.raw.clear();
        self.confirmed.clear();
        self.caret = 0;
        self.breaks.clear();
        self.feedback.clear();
        self.suggestions.clear()
    }
    fn commit(&mut self, text: String) -> Frame {
        let feedback = std::mem::take(&mut self.feedback);
        self.reset();
        self.feedback = feedback;
        Frame {
            handled: true,
            commit: (!text.is_empty()).then_some(text),
            size: self.size,
            ..Default::default()
        }
    }
    fn unlock(&mut self, at: usize) {
        self.confirmed.retain(|x| x.0 <= at);
        self.feedback.truncate(self.confirmed.len());
    }
    fn prev(&self) -> usize {
        self.raw[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |x| x.0)
    }
    fn prev_unit(&self) -> usize {
        self.breaks
            .iter()
            .copied()
            .take_while(|x| *x < self.caret)
            .last()
            .unwrap_or(0)
    }
    pub(crate) fn punct(&mut self, c: char) -> char {
        if !self.chinese {
            return c;
        }
        match c {
            '.' => '。',
            ',' => '，',
            '?' => '？',
            '!' => '！',
            ':' => '：',
            ';' => '；',
            '(' => '（',
            ')' => '）',
            '<' => '《',
            '>' => '》',
            '[' => '【',
            ']' => '】',
            '\\' => '、',
            '"' | '\'' => {
                let n = usize::from(c == '"');
                self.quotes[n] = !self.quotes[n];
                [['’', '‘'], ['”', '“']][n][self.quotes[n] as usize]
            }
            _ => c,
        }
    }
    pub fn edit(&mut self, action: Action) -> Result<Frame, i32> {
        // Only an unacknowledged delivery may require explicit retry.
        if let Some((snap, text, tail)) = self.retry.take() {
            if matches!(action, Action::Key(ENTER, _)) {
                let mut f = self.restore(tail);
                f.commit = Some(text);
                return Ok(f);
            }
            if matches!(action, Action::Key(BACK, _)) {
                return Ok(self.restore(snap));
            }
            if !matches!(action, Action::Clear | Action::Key(ESC | ENTER, _)) {
                self.retry = Some((snap, text, tail));
                return Ok(Frame {
                    handled: false,
                    composing: true,
                    raw: self.raw.clone(),
                    display: self.raw.clone(),
                    caret: self.caret,
                    cursor: self.caret,
                    size: self.size,
                    status: "退格恢复或 Esc 取消".into(),
                    ..Default::default()
                });
            }
        }
        if self.raw.is_empty() && self.output.is_none() {
            self.faulted = false;
            if self.module.as_ref().is_some_and(Module::stopped) {
                self.faulted = true;
                return self.edit_native(action, false, None).map(Self::interrupted);
            }
        }
        if self.faulted {
            return self.edit_native(action, false, None);
        }
        let event = match &action {
            Action::Edit(_) => "action",
            Action::Key(ENTER, _) => "enter",
            Action::Key(_, _) => "key",
            Action::Select(_, _) => "select",
            Action::Caret(_) => "caret",
            Action::Delete(_, _) => "delete",
            _ => "recode",
        };
        let decides = self
            .decisions
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == event));
        if self.module.is_none()
            || event == "enter" && !decides
            || matches!(
                action,
                Action::Clear | Action::Key(ESC, _) | Action::Paired(_) | Action::AsciiPunct(_)
            )
        {
            return self.edit_native(action, false, None);
        }
        let previous = self.snapshot();
        let (key, flags) = match &action {
            Action::Key(k, f) => (*k, *f),
            _ => (0, 0),
        };
        if decides
            && event == "key"
            && previous.raw.is_empty()
            && previous.output.is_none()
            && !self.initial.is_empty()
            && !self.punctuation
            && !char::from_u32(key & 0xffffff).is_some_and(|c| self.initial.contains(c))
        {
            return Ok(Frame::default());
        }
        let selected = if let Action::Select(effect, text) = &action {
            let end = effect.end.unwrap_or(self.raw.len());
            if end < self.start()
                || !crate::module::boundary(&self.raw, end)
                || (end == self.start() && !self.raw.is_empty())
            {
                return Err(5);
            }
            serde_json::json!({"text":text,"tag":effect.tag,"end":end,"full":end==self.raw.len(),"boundaries":effect.boundaries})
        } else {
            serde_json::Value::Null
        };
        let state_only = previous
            .output
            .as_ref()
            .is_some_and(|o| o.composing == Some(true));
        let programmable = self
            .decisions
            .as_array()
            .is_some_and(|d| d.iter().any(|v| v == "action"));
        let cached = self.decision_frame.take();
        let mut f = if decides {
            // A decision consumes the pre-event snapshot. The next frame is
            // built independently; old private items never leak into it.
            if let Some(frame) = cached.filter(|_| self.output.is_none()) {
                *frame
            } else {
                let mut frame = self.base_frame();
                if !programmable {
                    self.project_module(&mut frame);
                }
                frame
            }
        } else {
            self.output = None;
            let f = self.edit_native(action.clone(), state_only, previous.output.as_ref())?;
            if f.commit.is_some()
                || !f.handled && previous.output.is_none()
                || self.raw.is_empty() && !self.direct
            {
                return Ok(f);
            }
            f
        };
        // Native decoding is independent of the per-event script budget.
        let began = std::time::Instant::now();
        let mut input = serde_json::json!({"event":event,"key":key,"flags":flags,"state":previous.output.as_ref().map(|o|&o.state),
            "previous":previous.raw,"previousCaret":previous.caret,"previousAnchor":previous.output.as_ref().and_then(|o|o.anchor),"raw":self.raw,"caret":self.caret,"start":self.start(),"prefix":self.prefix(),
            "deciding":decides,"selected":selected,"graph":[],
            "modes":self.modes,"options":self.options,"items":f.words.iter().take(64).map(|w|&w.0).collect::<Vec<_>>()});
        if programmable {
            self.describe_edit(&mut input, &f);
            if let Action::Edit(name) = &action {
                input["action"] = serde_json::json!(name)
            }
        }
        if !decides && !self.direct && !self.raw.is_empty() && self.assembly.graph_api {
            self.decoder.expose(&mut input, self.start());
        }
        let result = self.module.as_ref().and_then(|m| m.run(input, self, began));
        let result = result.filter(|o| {
            (o.token_mode.is_none() || self.token_modes)
                && (!o.native || decides)
                && (!self.direct
                    || o.tokens.is_none() && o.edges.is_empty() && o.weights.is_empty())
                && o.tokens.as_ref().is_none_or(|ts| {
                    let next = o.raw.as_deref().unwrap_or(&self.raw);
                    ts.iter().all(|t| {
                        next.get(t.start..t.end)
                            .is_some_and(|span| self.assembly.accepts(span, &t.reading))
                    })
                })
        });
        let result = result.filter(|o| {
            if !decides {
                return self.direct || o.raw.is_none();
            }
            o.raw.is_some() || o.commit.is_some() || o.composing.is_some()
                || o.delegate.is_some() || o.native || o.reject
                || o.items.is_some() || o.display.is_some()
        });
        let Some(mut output) = result else {
            // A post-edit hook has already consumed this action. A decision
            // hook has not. Never replay a selection or a private action.
            self.output = None;
            self.faulted = true;
            if decides {
                f = match action {
                    Action::Key(..) | Action::Caret(_) => {
                        self.edit_native(action, state_only, previous.output.as_ref())?
                    }
                    _ => self.base_frame(),
                };
            }
            return Ok(Self::interrupted(f));
        };
        if let Some(delegate) = output.delegate.take() {
            let delegated = match delegate.as_str() {
                "native" => action,
                "syllable_left" => Action::Key(SYLLABLE_LEFT, 0),
                "syllable_right" => Action::Key(SYLLABLE_RIGHT, 0),
                "left" => Action::Key(LEFT, 0),
                "right" => Action::Key(RIGHT, 0),
                "home" => Action::Key(HOME, 0),
                "end" => Action::Key(END, 0),
                "erase_syllable" => Action::Key(ERASE_SYLLABLE, 0),
                _ => return Err(5),
            };
            self.output = None;
            let native_start = std::time::Instant::now();
            let mut next = self.edit_native(delegated, state_only, previous.output.as_ref())?;
            if !next.composing || next.commit.is_some() {
                return Ok(next);
            }
            if event == "action" && self.caret == previous.caret && self.raw == previous.raw {
                let mut unchanged = self.restore(previous);
                unchanged.handled = true;
                return Ok(unchanged);
            }
            if programmable && self.caret != previous.caret && self.raw == previous.raw {
                let began = began + native_start.elapsed();
                let mut after = serde_json::json!({"event":"caret","deciding":false,"key":0,"flags":0,"state":output.state,
                    "raw":self.raw,"previous":previous.raw,"previousCaret":previous.caret,"caret":self.caret,
                    "start":self.start(),"prefix":self.prefix(),"options":self.options,"modes":self.modes,
                    "items":next.words.iter().take(64).map(|w|&w.0).collect::<Vec<_>>()});
                self.describe_edit(&mut after, &next);
                let Some(updated) = self
                    .module
                    .as_ref()
                    .and_then(|m| m.run(after, self, began))
                    .filter(|v| {
                        !v.native
                            && !v.reject
                            && v.raw.is_none()
                            && v.caret.is_none()
                            && v.commit.is_none()
                            && v.items.is_none()
                            && v.composing != Some(false)
                            && v.tokens.is_none()
                            && v.edges.is_empty()
                            && v.weights.is_empty()
                            && v.paths.is_none()
                    })
                else {
                    self.faulted = true;
                    return Ok(Self::interrupted(next));
                };
                output = updated;
            }
            self.output = Some(output);
            self.project_module(&mut next);
            return Ok(next);
        }
        if output.native {
            self.output = None;
            if event == "action" {
                return Ok(self.restore(previous));
            }
            return self.edit_native(action, state_only, previous.output.as_ref());
        }
        if !decides
            && flags & 1 != 0
            && matches!(key, LEFT | RIGHT | HOME | END)
            && output.anchor.is_none()
            && output.raw.is_none()
            && output.commit.is_none()
        {
            let anchor = previous
                .output
                .as_ref()
                .and_then(|p| p.anchor)
                .unwrap_or(previous.caret);
            if anchor >= self.start()
                && self.caret >= self.start()
                && output.display_at(anchor).is_some()
            {
                output.anchor = Some(anchor);
            }
        }
        if output.reject {
            let mut restored = self.restore(previous);
            restored.handled = true;
            restored.status = "方案已拒绝此次输入".into();
            return Ok(restored);
        }
        self.output = None;
        if decides && !programmable && output.raw.is_none() && output.commit.is_none() {
            f = self.base_frame();
        }
        if let Some(text) = output.commit.take() {
            let text = self.prefix() + &text;
            if output.composing != Some(true) {
                return Ok(self.commit(text));
            }
            self.reset();
            f = Frame {
                commit: Some(text),
                handled: true,
                size: self.size,
                ..Default::default()
            };
        }
        if output.composing == Some(false) {
            self.reset();
            return Ok(self.frame());
        }
        if let Some(raw) = output.raw.take() {
            self.raw = raw;
            self.caret = output.caret.unwrap_or(self.raw.len());
            let commit = f.commit.take();
            f = self.base_frame();
            f.commit = commit;
        }
        if let Some(caret) = output.caret
            && self.caret != caret
        {
            self.caret = caret;
            let commit = f.commit.take();
            f = self.base_frame();
            f.commit = commit;
        }

        if self.raw.is_empty() && output.composing != Some(true) {
            self.reset();
            return Ok(f);
        }
        if output.paths.is_some() || !output.transitions.is_empty() {
            output.frozen = Some(self.decoder.graph.clone());
        }
        let decode = output.paths.is_some()
            || !output.transitions.is_empty()
            || output.tokens.is_some()
            || !output.edges.is_empty()
            || !output.weights.is_empty();
        self.output = Some(output);
        if decode {
            let commit = f.commit.take();
            f = self.base_frame();
            f.commit = commit;
        }
        if let Some(stops) = self.output.as_ref().and_then(|o| o.stops.as_ref()) {
            self.breaks.clone_from(stops);
        }
        self.project_module(&mut f);
        Ok(f)
    }
    fn interrupted(mut frame: Frame) -> Frame {
        if frame.composing && frame.status.is_empty() {
            frame.status = "方案脚本中断，本次使用原生编辑".into();
        }
        frame
    }
    pub(crate) fn unavailable(&self) -> bool {
        self.faulted || self.module.as_ref().is_some_and(|m| m.stopped())
    }
    pub(crate) fn filtered(&self) -> bool {
        self.output.as_ref().is_some_and(|o| o.order.is_some())
    }
    fn describe_edit(&self, input: &mut serde_json::Value, f: &Frame) {
        use serde_json::json;
        input["breaks"] = json!(self.breaks);
        input["confirmed"] = json!(self.confirmed.iter().map(|c| c.0).collect::<Vec<_>>());
        // Only dictionary paths carry aligned readings. Never infer a split
        // from displayed whitespace, predictions or synthetic candidate text.
        let mut budget = 512;
        input["segments"] = json!(
            f.references
                .iter()
                .zip(&f.words)
                .take(64)
                .map(|(r, w)| {
                    let mut spans = vec![];
                    let mut offset = 0;
                    for part in &r.parts {
                        let Some(tail) = w.0.get(offset..) else { break };
                        let gap = tail.len() - tail.trim_start().len();
                        offset += gap;
                        if !tail[gap..].starts_with(&part.text) {
                            break;
                        }
                        let base = offset;
                        offset += part.text.len();
                        if part.phonetic.is_none() {
                            continue;
                        }
                        let ends = r
                            .boundaries
                            .iter()
                            .copied()
                            .filter(|n| *n > part.span.start && *n <= part.span.end)
                            .collect::<Vec<_>>();
                        if ends.last() != Some(&part.span.end)
                            || ends.len() != part.reading.split_whitespace().count()
                            || ends.len() != part.text.graphemes(true).count()
                            || ends.len() > budget
                        {
                            continue;
                        }
                        budget -= ends.len();
                        let mut from = part.span.start;
                        for (end, (i, ch)) in ends.into_iter().zip(part.text.grapheme_indices(true))
                        {
                            spans.push(json!([from, end, base + i, base + i + ch.len(), ch]));
                            from = end;
                        }
                    }
                    spans
                })
                .collect::<Vec<_>>()
        );
    }
    fn project_module(&self, f: &mut Frame) {
        let Some(out) = &self.output else { return };
        if out.composing == Some(true) {
            f.composing = true;
            f.handled = true;
        }
        if let Some(order) = &out.order {
            if order.iter().all(|i| *i < f.words.len()) {
                f.has_next = false;
                f.unique = false;
                f.words = order.iter().map(|i| f.words[*i].clone()).collect();
                f.references = order.iter().map(|i| f.references[*i].clone()).collect();
                if !f.scores.is_empty() {
                    f.scores = order.iter().map(|i| f.scores[*i]).collect();
                }
                f.permissions = order.iter().map(|i| f.permissions[*i]).collect();
                f.preview = f.words.first().map(|w| w.0.clone()).unwrap_or_default();
            }
        }
        if let Some(text) = &out.display {
            f.display = text.clone();
            f.cursor = out
                .display_at(self.caret)
                .or(out.cursor)
                .unwrap_or(text.len());
            f.anchor = out.anchor.and_then(|a| out.display_at(a));
            if let Some(a) = out.anchor {
                f.selection = [a, self.caret];
            }
        }
        f.continuation.push_str(&out.continuation);
        f.status = out.status.clone();
        if let Some(items) = &out.items {
            f.words.clear();
            f.references.clear();
            f.scores.clear();
            f.permissions.clear();
            for item in items {
                f.words
                    .push((item.text.clone(), item.note.clone(), "module".into()));
                f.references.push(Selection {
                    tag: item.tag.clone(),
                    end: Some(item.end.unwrap_or(self.raw.len())),
                    ..Default::default()
                });
                f.permissions.push(0);
            }
            f.preview = f.words.first().map(|w| w.0.clone()).unwrap_or_default();
        }
    }
    // Clicks are in displayed UTF-8 bytes. Only explicitly aligned stops
    // can address converted text. Bidi visual order belongs to the platform.
    pub(crate) fn raw_at(&self, frame: &Frame, at: usize) -> Option<usize> {
        if !crate::module::boundary(&frame.display, at) {
            return None;
        }
        if let Some(out) = &self.output
            && out.display.is_some()
        {
            if let Some(points) = &out.alignment {
                return points.iter().find(|p| p[1] == at).map(|p| p[0]);
            }
            if frame.display != self.raw {
                return None;
            }
        }
        if frame.display == self.raw {
            return Some(at);
        }
        let mut shown = 0;
        let mut raw = 0;
        for (end, word, _) in &self.confirmed {
            if at == shown {
                return Some(raw);
            }
            shown += word.len();
            if at < shown {
                return None;
            }
            raw = *end;
        }
        for c in frame.display.get(shown..at)?.chars() {
            if self.raw.get(raw..)?.starts_with(c) {
                raw += c.len_utf8();
            } else if c != ' ' {
                return None;
            }
        }
        crate::module::boundary(&self.raw, raw).then_some(raw)
    }
    fn edit_native(
        &mut self,
        action: Action,
        state_only: bool,
        prior: Option<&Output>,
    ) -> Result<Frame, i32> {
        if self.raw.is_empty() {
            self.feedback.clear()
        }
        self.suggestions.clear();
        let points = prior.and_then(|o| o.alignment.as_deref());
        let left = points
            .and_then(|ps| ps.iter().rev().find(|p| p[0] < self.caret))
            .map(|p| p[0]);
        let right = points
            .and_then(|ps| ps.iter().find(|p| p[0] > self.caret))
            .map(|p| p[0]);
        if let Some(anchor) = prior.and_then(|o| o.anchor).filter(|&a| a != self.caret)
            && let Action::Key(k, flags) = action
        {
            let range = anchor.min(self.caret)..anchor.max(self.caret);
            match k {
                LEFT | RIGHT if flags & 1 == 0 => {
                    self.caret = if k == LEFT { range.start } else { range.end };
                    return Ok(self.frame());
                }
                BACK | DELETE | ERASE_SYLLABLE => {
                    self.caret = range.start;
                    self.raw.replace_range(range, "");
                    return Ok(self.frame());
                }
                _ if (32..=126).contains(&k) || k >= 0x1000000 => {
                    let c = char::from_u32(k & 0xffffff)
                        .filter(|c| !c.is_control())
                        .ok_or(5)?;
                    if self.raw.len() - range.len() + c.len_utf8() <= 512 {
                        self.caret = range.start;
                        self.raw.replace_range(range, "");
                    }
                }
                _ => {}
            }
        }
        match action {
            Action::Clear | Action::Key(ESC, _) => self.reset(),
            Action::Key(ENTER, _) => return Ok(self.commit(self.raw.clone())),
            Action::AsciiPunct(ascii) => self.chinese = !ascii,
            Action::Paired(c) => self.quotes[usize::from(c == b'"')] = false,
            Action::Select(effect, text) => {
                let stop = effect.end.unwrap_or(self.raw.len());
                let start = self.start();
                if stop < start
                    || !crate::module::boundary(&self.raw, stop)
                    || (stop == start && !self.raw.is_empty())
                {
                    return Err(5);
                }
                let mut history = [String::new(), String::new()];
                if let Some(last) = effect.parts.last().filter(|p| p.span.end == stop) {
                    history[1] = last.text.clone();
                    if let Some(prior) = effect.parts.iter().rev().nth(1).filter(|p| p.span.end == last.span.start) {
                        history[0] = prior.text.clone();
                    } else if last.span.start == start && let Some(c) = self.confirmed.last() {
                        history[0] = c.2[1].clone();
                    }
                }
                let words = effect
                    .parts
                    .into_iter()
                    .filter(|p| p.learnable)
                    .map(|p| (p.reading, p.text))
                    .collect();
                self.feedback.push(Feedback {
                    text: text.clone(),
                    words,
                });
                if stop == self.raw.len()
                    && self.create_words
                    && self.raw.len() < 64
                    && self.feedback.iter().all(|f| !f.words.is_empty())
                    && self.feedback.iter().map(|f| f.words.len()).sum::<usize>() > 1
                {
                    let phrase = self.prefix() + &text;
                    let parts = self
                        .feedback
                        .iter()
                        .flat_map(|f| &f.words)
                        .collect::<Vec<_>>();
                    let code = if self.word_code.is_empty() {
                        self.raw.clone()
                    } else if self.word_code.len() == parts.len() {
                        parts
                            .iter()
                            .zip(&self.word_code)
                            .flat_map(|((s, _), n)| s.chars().take(*n))
                            .collect::<String>()
                    } else {
                        String::new()
                    };
                    if crate::pack::valid_entry(&code, &phrase) {
                        self.feedback
                            .last_mut()
                            .unwrap()
                            .words
                            .push((format!("\0{code}"), phrase));
                    }
                }
                if stop == self.raw.len() {
                    return Ok(self.commit(self.prefix() + &text));
                }
                self.confirmed.push((stop, text, history));
                self.caret = self.raw.len();
            }
            Action::Delete(effect, text) => {
                self.raw.get(self.start()..effect.end.ok_or(5)?).ok_or(5)?;
                let code = effect.reading.ok_or(5)?;
                Arc::make_mut(&mut self.preferences).insert((code.clone(), text.clone()), -1);
                self.changes.push((code, text, -1));
            }
            Action::Recode(value) => {
                if value.is_empty()
                    || self.start() + value.len() > 512
                    || value.chars().any(char::is_control)
                {
                    return Err(5);
                }
                self.raw.truncate(self.start());
                self.raw.push_str(&value);
                self.caret = self.raw.len();
            }
            Action::Caret(pos) if crate::module::boundary(&self.raw, pos as usize) => {
                self.caret = pos as usize
            }
            Action::Key(BACK | ERASE_SYLLABLE, _) if self.caret > 0 => {
                let to = self.caret;
                if to == self.start() {
                    self.unlock(to - 1)
                } else {
                    self.caret = if matches!(action, Action::Key(BACK, _)) {
                        left.unwrap_or_else(|| self.prev())
                    } else {
                        self.prev_unit()
                    };
                    self.unlock(self.caret);
                    self.raw.replace_range(self.caret..to, "")
                }
            }
            Action::Key(DELETE, _) if self.caret < self.raw.len() => {
                self.unlock(self.caret);
                let n = right.map(|i| i - self.caret).unwrap_or_else(|| {
                    self.raw[self.caret..].graphemes(true).next().unwrap().len()
                });
                self.raw.replace_range(self.caret..self.caret + n, "");
            }
            Action::Key(LEFT, _) => self.caret = left.unwrap_or_else(|| self.prev()),
            Action::Key(RIGHT, _) if right.is_some() => self.caret = right.unwrap(),
            Action::Key(RIGHT, _) => {
                self.caret += self.raw[self.caret..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
            }
            Action::Key(HOME, _) => self.caret = 0,
            Action::Key(END, _) => self.caret = self.raw.len(),
            Action::Key(SYLLABLE_LEFT, _) => self.caret = self.prev_unit(),
            Action::Key(SYLLABLE_RIGHT, _) => {
                self.caret = self
                    .breaks
                    .iter()
                    .copied()
                    .find(|&x| x > self.caret)
                    .unwrap_or(self.raw.len())
            }
            Action::Key(k, _) if (32..=126).contains(&k) || k >= 0x1000000 => {
                let c = char::from_u32(k & 0xffffff)
                    .filter(|c| !c.is_control())
                    .ok_or(5)?;
                if self.raw.is_empty()
                    && !state_only
                    && prior.and_then(|o| o.anchor).is_none()
                    && !self.initial.is_empty()
                    && !self.punctuation
                    && !self.initial.contains(c)
                    && !self.entries.iter().any(|m| {
                        m.range(c.to_string()..)
                            .next()
                            .is_some_and(|(k, _)| k.starts_with(c))
                    })
                {
                    return Ok(Frame::default());
                }
                let mut extended = self.raw.clone();
                extended.insert(self.caret, c);
                let extended = extended[self.start().min(self.caret)..].to_owned();
                let continuation = self
                    .table
                    .range(extended.clone()..)
                    .next()
                    .is_some_and(|(k, _)| k.starts_with(&extended))
                    || [&self.project_table].iter().any(|t| {
                        t.range(extended.clone()..)
                            .next()
                            .is_some_and(|(k, _)| k.starts_with(&extended))
                    })
                    || self.entries.iter().any(|t| {
                        t.range(extended.clone()..)
                            .next()
                            .is_some_and(|(k, _)| k.starts_with(&extended))
                    })
                    || self.raw.is_empty() && self.initial.contains(c)
                    || !self.raw.is_empty() && (c == '\'' || self.continuation.contains(c));
                if self.punctuation && !c.is_alphabetic() && !continuation {
                    if self.raw.is_empty() && !c.is_ascii_punctuation() {
                        return Ok(Frame::default());
                    }
                    if !self.raw.is_empty() {
                        return Ok(self.frame());
                    }
                    let text = self.punct(c).to_string();
                    return Ok(self.commit(text));
                }
                if self.raw.len() + c.len_utf8() > 512 {
                    let mut f = self.frame();
                    f.status = "组合已达长度上限".into();
                    return Ok(f);
                }
                self.unlock(self.caret);
                self.raw.insert(self.caret, c);
                self.caret += c.len_utf8();
            }
            _ if self.raw.is_empty() => return Ok(Frame::default()),
            _ => {}
        }
        if !crate::module::boundary(&self.raw, self.caret) {
            self.caret = self
                .raw
                .grapheme_indices(true)
                .find(|(i, _)| *i > self.caret)
                .map_or(self.raw.len(), |(i, _)| i);
        }
        if !self.raw.is_empty() && self.start() == self.raw.len() {
            self.unlock(self.raw.len() - 1)
        }
        Ok(self.frame())
    }
    pub fn frame(&mut self) -> Frame {
        let mut f = self.base_frame();
        // Reuse only the unprojected native result for the very next event.
        // Never expose a plugin's reordered page to a scheme decision.
        self.decision_frame = (f.composing
            && !self.faulted
            && self.module.is_some()
            && self.output.is_none()
            && self.decisions.as_array().is_some_and(|d| d.iter().any(|v| v == "key")))
            .then(|| Box::new(f.clone()));
        self.project_module(&mut f);
        f
    }
    pub(crate) fn page(&self, f: &mut Frame, offset: usize) -> bool {
        if self.filtered() {
            return false;
        }
        let Some(index) = &self.index else {
            return false;
        };
        if offset >= self.positions_page.len() {
            return false;
        }
        let end = (offset + self.size as usize).min(self.positions_page.len());
        f.words.clear();
        f.references.clear();
        f.scores.clear();
        f.permissions.clear();
        for &position in &self.positions_page[offset..end] {
            let Some(text) = index.text(position) else {
                return false;
            };
            f.words.push((text.into(), String::new(), "table".into()));
            f.references.push(Selection {
                end: Some(self.raw.len()),
                boundaries: vec![self.raw.len()],
                ..Default::default()
            });
            f.permissions.push(0);
        }
        f.preview = f.words.first().map(|w| w.0.clone()).unwrap_or_default();
        f.unique = self.positions_page.len() == 1;
        f.offset = offset as u32;
        f.has_next = end < self.positions_page.len();
        f.highlighted = 0;
        true
    }
    fn base_frame(&mut self) -> Frame {
        self.positions_page.clear();
        let start = self.start();
        let raw = &self.raw[start..];
        let mut f = Frame {
            raw: self.raw.clone(),
            composing: !raw.is_empty(),
            caret: self.caret,
            display: self.raw.clone(),
            cursor: self.caret,
            selection: [start, self.raw.len()],
            handled: true,
            size: self.size,
            recode: !raw.is_empty() && self.caret == self.raw.len(),
            ..Default::default()
        };
        f.continuation.clone_from(&self.continuation);
        // Jump to the next distinct suffix instead of scanning a prefix bucket.
        fn append<T>(map: &BTreeMap<String, T>, prefix: &str, result: &mut String) {
            let mut lower = prefix.to_owned();
            while let Some((key, _)) = map.range(lower..).next() {
                let Some(tail) = key.strip_prefix(prefix) else {
                    break;
                };
                let Some(c) = tail.chars().next() else {
                    lower = format!("{prefix}\0");
                    continue;
                };
                if !result.contains(c) {
                    result.push(c)
                }
                let Some(next) = char::from_u32(c as u32 + 1)
                    .or_else(|| (c as u32 == 0xd7ff).then_some('\u{e000}'))
                else {
                    break;
                };
                lower = format!("{prefix}{next}");
            }
        }
        append(&self.table, raw, &mut f.continuation);
        append(&self.project_table, raw, &mut f.continuation);
        if let Some(index) = &self.index
            && !raw.is_empty()
        {
            index.continuation(raw, &mut f.continuation)
        }
        for t in &self.entries {
            append(t, raw, &mut f.continuation)
        }
        if raw.is_empty() {
            return f;
        }
        if let Some(index) = &self.reverse
            && let Some(query) = raw.strip_prefix(&self.reverse_key)
        {
            index.lookup(query, 128, |code, _| {
                f.words.push((code.into(), String::new(), "reverse".into()));
                f.references.push(Selection {
                    end: Some(self.raw.len()),
                    ..Default::default()
                });
                f.permissions.push(0);
            });
            f.preview = f.words.first().map(|w| w.0.clone()).unwrap_or_default();
            return f;
        }
        if self.direct {
            return f;
        }
        if self.paged
            && raw.len() <= 64
            && let Some(index) = &self.index
            && !raw
                .char_indices()
                .skip(1)
                .any(|(end, _)| index.contains(&raw[..end]))
        {
            self.positions_page = index.positions(raw);
            if self.page(&mut f, 0) {
                if self.caret >= start {
                    f.display = self.prefix();
                    f.cursor = f.display.len() + self.caret - start;
                    f.display.push_str(raw);
                }
                self.breaks = self
                    .confirmed
                    .iter()
                    .map(|c| c.0)
                    .chain([self.raw.len()])
                    .collect();
                return f;
            }
        }
        self.unique = false;
        let rows = algorithms::generate(self);
        f.unique = self.unique;
        let raw = &self.raw[start..];
        self.breaks = self.confirmed.iter().map(|x| x.0).collect();
        if let Some(first) = rows.first() {
            f.preview = first.text.clone();
            self.breaks
                .extend(first.boundaries.iter().map(|p| start + p));
            if self.caret >= start && (self.assembly.segmented() || start != 0) {
                // A prediction supplies boundaries, never the user's spelling.
                let mut display = self.prefix();
                let mut cursor = display.len();
                let mut last = 0;
                for end in first.boundaries.iter().copied().chain([raw.len()]) {
                    if end <= last || !raw.is_char_boundary(end) {
                        continue;
                    }
                    if self.assembly.segmented()
                        && last > 0
                        && !raw[..last].ends_with('\'')
                        && !raw[last..].starts_with('\'')
                    {
                        display.push(' ');
                    }
                    if self.caret > start + last && self.caret <= start + end {
                        cursor = display.len() + self.caret - start - last;
                    }
                    display.push_str(&raw[last..end]);
                    last = end;
                }
                f.display = display;
                f.cursor = cursor;
            }
        }
        if self.breaks.last() != Some(&self.raw.len()) {
            self.breaks.push(self.raw.len())
        }
        for item in rows {
            f.scores.push((!item.parts.is_empty() && item.score.is_finite()).then_some(item.score));
            let learn = item.parts.iter().any(|p| p.learnable) && item.parts.len() == 1;
            f.permissions.push(
                if learn && (self.preferences_enabled || item.reading.starts_with('\0')) {
                    CAN_REMOVE
                } else {
                    0
                },
            );
            f.references.push(Selection {
                tag: None,
                end: Some(start + item.end),
                reading: learn.then_some(item.reading),
                boundaries: item.boundaries.into_iter().map(|p| p + start).collect(),
                parts: item
                    .parts
                    .into_iter()
                    .map(|mut part| {
                        part.span = part.span.start + start..part.span.end + start;
                        part
                    })
                    .collect(),
            });
            f.words.push((item.text, String::new(), item.source));
        }
        f
    }
}
