// Candidate surface adapter. The input session owns selection.
use rune::{Cx, Env, Runtime};
use rune_psychoscript::{Data, HostNode, Script, Sources};
use rune_shape::{Area, FillRule, Shape};
use std::{cell::RefCell, rc::Rc, time::Duration};
include!("../../bindings/generated/panel.rs");
pub const SLOT: usize = W * H * 4 + SLOT_PADDING;
const MARKERS: [&str; MAX_CANDIDATES] = [
    "ime.0", "ime.1", "ime.2", "ime.3", "ime.4", "ime.5", "ime.6", "ime.7", "ime.8", "ime.9",
    "ime.10", "ime.11", "ime.12", "ime.13", "ime.14", "ime.15", "ime.16", "ime.17", "ime.18",
    "ime.19", "ime.20", "ime.21", "ime.22", "ime.23", "ime.24", "ime.25", "ime.26", "ime.27",
    "ime.28", "ime.29", "ime.30", "ime.31",
];

// Track input changes per composition, never in the shared Windows renderer.
// Repainting a page must not restart its activity timeout.
#[derive(Default)]
pub struct Activity {
    previous: Option<(String, usize, usize, usize)>,
    until: f64,
    selecting: bool,
}

impl Activity {
    pub fn observe(&mut self, page: &Page, now: f64) -> &'static str {
        let kind = match &self.previous {
            Some((raw, number, selected, count)) if raw == &page.raw => {
                (*number != page.page || *selected != page.selected || *count != page.words.len())
                    .then_some(true)
            }
            _ => Some(false),
        };
        if let Some(selecting) = kind {
            self.previous = Some((page.raw.clone(), page.page, page.selected, page.words.len()));
            self.selecting = selecting;
            self.until = now + if selecting { 0.82 } else { 0.65 };
        }
        if now >= self.until {
            "idle"
        } else if self.selecting {
            "selecting"
        } else {
            "typing"
        }
    }
}

#[derive(Clone)]
pub struct Page {
    pub seq: u32,
    pub activity: &'static str,
    pub raw: String,
    pub selected: usize,
    pub page: usize,
    pub words: Vec<String>,
    pub annotations: Vec<String>,
    pub details: serde_json::Value,
}
impl Page {
    pub fn parse_details(data: &str) -> Option<serde_json::Value> {
        serde_json::from_str(data).ok()
    }

    pub fn sample() -> Self {
        Self::sample_with_count(5)
    }

    pub(crate) fn sample_with_count(count: usize) -> Self {
        const WORDS: [&str; 9] = [
            "输入法",
            "输入法软件",
            "输入法论坛",
            "输入法匠",
            "输入",
            "输入方式",
            "输入方案",
            "输入法设置",
            "输入法词库",
        ];
        Self {
            seq: 0,
            details: serde_json::Value::Null,
            annotations: Vec::new(),
            activity: "idle",
            raw: "shurufa".into(),
            selected: 0,
            page: 1,
            words: WORDS
                .iter()
                .cycle()
                .take(count)
                .map(|s| (*s).to_owned())
                .collect(),
        }
    }
}
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowCost {
    fixed: u16,
    item: u16,
    gap: u16,
    pager: u16,
}

impl RowCost {
    fn overhead(self, count: usize, paged: bool) -> f32 {
        (self.fixed as usize
            + count * self.item as usize
            + count.saturating_sub(1) * self.gap as usize
            + if paged { self.pager as usize } else { 0 }) as f32
    }
}

#[derive(Clone)]
pub struct Config {
    pub width: usize,
    pub height: usize,
    pub fonts: crate::typography::Typography,
    pub limit: usize,
    pub row: Option<RowCost>,
    pub max_text_width: f32,
    pub long_lead: Option<bool>,
    pub center: bool,
    pub fps: u32,
}
#[derive(Clone)]
struct Label {
    text: String,
    w: f32,
    h: f32,
    baseline: f32,
    num_w: f32,
    num_h: f32,
    note: String,
    note_size: (f32, f32),
}
impl Label {
    fn width(&self, show_comment: bool) -> f32 {
        self.w
            + self.num_w
            + 7.
            + if show_comment && !self.note.is_empty() {
                self.note_size.0 + 7.
            } else {
                0.
            }
    }
    fn height(&self, show_comment: bool) -> f32 {
        self.h
            .max(self.num_h)
            .max(if show_comment { self.note_size.1 } else { 0. })
    }
}
impl Config {
    fn label(&self, word: &str, i: usize) -> Label {
        // Only shorten the measured label. The engine's candidate and its revision
        // remain untouched, even if a wide font takes the row over its budget.
        let count = word.chars().count();
        // Measure the full candidate once. In expanded pages a tight width
        // can hide most of a long sentence. Bound the number of Rune shaping
        // passes by searching the prefix that fits, keeping the commit intact.
        let measure = |limit: usize| {
            let text = if count > limit {
                word.chars()
                    .take(limit.saturating_sub(1))
                    .collect::<String>()
                    + "…"
            } else {
                word.to_owned()
            };
            let (w, h) = rune_text::measure(&text, &[], self.fonts.candidate, None);
            (text, w, h)
        };
        let cap = count.min(self.limit);
        let mut best = measure(cap);
        if best.1 > self.max_text_width && cap > 1 {
            let (mut lo, mut hi) = (1, cap);
            best = measure(lo);
            while hi - lo > 1 {
                let middle = (lo + hi) / 2;
                let attempt = measure(middle);
                if attempt.1 <= self.max_text_width {
                    lo = middle;
                    best = attempt;
                } else {
                    hi = middle;
                }
            }
        }
        let (text, w, h) = best;
        let (num_w, num_h) = rune_text::measure(&(i + 1).to_string(), &[], self.fonts.number, None);
        let lines = rune_text::measure_line_metrics(&text, self.fonts.candidate, None);
        Label {
            text,
            w: w.ceil(),
            h: h.ceil(),
            num_w: num_w.ceil(),
            num_h: num_h.ceil(),
            note: String::new(),
            note_size: (0., 0.),
            baseline: lines.first().map_or(0., |x| x.baseline),
        }
    }
}
pub(crate) fn obj<const N: usize>(pairs: [(&str, Data); N]) -> Data {
    Data::Map(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}
fn num(v: f32) -> Data {
    Data::Number(v as f64)
}
fn payload(p: &Page, labels: &[Label], cfg: &Config, seconds: f64) -> Data {
    let preedit = p.details["preedit"].as_str().unwrap_or(&p.raw);
    let (pw, ph) = if cfg.fonts.show_preedit && !preedit.is_empty() {
        rune_text::measure(preedit, &[], cfg.fonts.preedit, None)
    } else {
        (0., 0.)
    };
    let items = labels
        .iter()
        .enumerate()
        .map(|(i, m)| {
            obj([
                ("id", Data::String(i.to_string())),
                (
                    "text",
                    Data::String(
                        p.details["original"][i.to_string()]
                            .as_str()
                            .unwrap_or(&p.words[i])
                            .to_owned(),
                    ),
                ),
                ("label", Data::String(m.text.clone())),
                ("comment", Data::String(m.note.clone())),
                ("commentWidth", num(m.note_size.0)),
                ("commentHeight", num(m.note_size.1)),
                ("numberWidth", num(m.num_w)),
                (
                    "source",
                    Data::String(p.details["sources"][i].as_str().unwrap_or("engine").into()),
                ),
                (
                    "selectLabel",
                    Data::String(
                        p.details["selectLabels"][i]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                    ),
                ),
                ("ordinal", Data::Integer((i + 1) as i64)),
                ("width", num(m.width(cfg.fonts.show_comment))),
                ("numberHeight", num(m.num_h)),
                ("tileHeight", num(m.height(cfg.fonts.show_comment))),
                ("textWidth", num(m.w)),
                ("height", num(m.h)),
                ("baseline", num(m.baseline)),
                ("selected", Data::Bool(p.selected == i)),
            ])
        })
        .collect();
    obj([
        ("items", Data::List(items)),
        ("showComment", Data::Bool(cfg.fonts.show_comment)),
        (
            "level",
            Data::Integer(p.details["level"].as_i64().unwrap_or(0)),
        ),
        ("task", Data::Bool(p.details["task"] == true)),
        (
            "overlay",
            Data::String(p.details["overlay"].as_str().unwrap_or_default().into()),
        ),
        (
            "actions",
            Data::List(
                p.details["buttons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .enumerate()
                    .filter_map(|(i, item)| {
                        let name = item[0].as_str()?;
                        let label = item[1].as_str()?;
                        let b = cfg.label(label, 0);
                        Some(obj([
                            ("id", Data::String(name.into())),
                            (
                                "key",
                                Data::String(if i < MAX_SHORTCUTS {
                                    format!("F{}", i + 1)
                                } else {
                                    String::new()
                                }),
                            ),
                            ("label", Data::String(label.into())),
                            ("width", num(b.w)),
                            ("height", num(b.h)),
                        ]))
                    })
                    .collect(),
            ),
        ),
        ("direction",Data::String(p.details["direction"].as_str().unwrap_or("auto").into())),
        ("language",Data::String(p.details["language"].as_str().unwrap_or_default().into())),
        ("composing", Data::Bool(p.details["composing"]==true)),

        ("raw", Data::String(p.raw.clone())),
        ("preedit", Data::String(preedit.into())),
        ("preeditWidth", num(pw.ceil())),
        ("preeditHeight", num(ph.ceil())),
        (
            "caret",
            Data::Integer(p.details["caret"].as_i64().unwrap_or(p.raw.len() as i64)),
        ),
        (
            "rawCaret",
            Data::Integer(p.details["rawCaret"].as_i64().unwrap_or(p.raw.len() as i64)),
        ),
        (
            "selection",
            Data::List(
                (0..2)
                    .map(|i| Data::Integer(p.details["selection"][i].as_i64().unwrap_or(0)))
                    .collect(),
            ),
        ),
        (
            "displaySelection",
            Data::List(
                (0..2)
                    .map(|i| Data::Integer(p.details["displaySelection"][i].as_i64().unwrap_or(0)))
                    .collect(),
            ),
        ),
        (
            "commitPreview",
            Data::String(
                p.details["commitPreview"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            ),
        ),
        (
            "status",
            Data::String(p.details["status"].as_str().unwrap_or_default().into()),
        ),
        (
            "pending",
            Data::Bool(p.details["pending"].as_bool().unwrap_or(false)),
        ),
        (
            "compositionVersion",
            Data::Integer(p.details["compositionVersion"].as_i64().unwrap_or_default()),
        ),
        ("canRecode", Data::Bool(p.details["canRecode"] == true)),
        (
            "continuation",
            Data::String(p.details["continuation"].as_str().unwrap_or_default().into()),
        ),
        (
            "selectKeys",
            Data::String(p.details["selectKeys"].as_str().unwrap_or_default().into()),
        ),
        ("expanded", Data::Bool(p.details["expanded"] == true)),
        ("sequence", Data::Integer(p.seq.into())),
        ("page", Data::Integer(p.page as i64)),
        ("seconds", Data::Number(seconds)),
        ("activity", Data::String(p.activity.into())),
        ("height", Data::Integer(cfg.height as i64)),
        ("maxWidth", Data::Integer(cfg.width as i64)),
        ("platform", Data::String(std::env::consts::OS.to_owned())),
        ("hasPrev", Data::Bool(p.page > 1)),
        (
            "hasNext",
            Data::Bool(p.details["hasNext"].as_bool().unwrap_or(false)),
        ),
    ])
}
struct Painted {
    i: usize,
    area: Area,
}
#[derive(Default)]
struct Stage {
    labels: Vec<Label>,
    built: Vec<Painted>,
    crop: Option<usize>,
    width: Option<usize>,
}
struct Hit {
    i: usize,
    origin: [f32; 2],
    clip: [f32; 4],
    area: Area,
}
pub struct Map {
    pub width: usize,
    pub height: usize,
    pub bands: Vec<[usize; 5]>,
}
impl Map {
    // Intersect each pixel-center scan line with Rune's flattened contours.
    // Apply the same even-odd fill rule, including holes. Coalesce equal spans vertically.
    fn append(&mut self, hit: Hit) -> Result<(), String> {
        let [ox, oy] = hit.origin;
        let [_, lo, _, hi] = hit.area.bounds().ok_or("E_EMPTY")?;
        let mut cuts = Vec::<f32>::new();
        let mut prev = Vec::<usize>::new();
        let mut next = vec![];
        let [left_clip, top_clip, right_clip, bottom_clip] = hit.clip;
        for y in (oy + lo).max(top_clip).floor() as usize
            ..((oy + hi).min(bottom_clip).ceil() as usize).min(self.height)
        {
            cuts.clear();
            next.clear();
            let line = y as f32 + 0.5 - oy;
            for contour in hit.area.contours() {
                let Some(&start_point) = contour.last() else {
                    continue;
                };
                let mut a = start_point;
                for &b in contour {
                    if (a[1] > line) != (b[1] > line) {
                        cuts.push(ox + a[0] + (line - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                    }
                    a = b;
                }
            }
            cuts.sort_unstable_by(f32::total_cmp);
            for pair in cuts.chunks_exact(2) {
                let left = ((pair[0].max(left_clip) - 0.5).ceil() as usize).min(self.width);
                let right = ((pair[1].min(right_clip) - 0.5).ceil() as usize).min(self.width);
                if right <= left {
                    continue;
                }
                let idx = if let Some(&j) = prev
                    .iter()
                    .find(|&&j| self.bands[j][0] == left && self.bands[j][2] == right)
                {
                    self.bands[j][3] = y + 1;
                    j
                } else {
                    if self.bands.len() >= BANDS {
                        return Err("E_PICK_BUDGET".into());
                    }
                    self.bands.push([left, y, right, y + 1, hit.i]);
                    self.bands.len() - 1
                };
                next.push(idx);
            }
            std::mem::swap(&mut prev, &mut next);
        }
        Ok(())
    }
}
pub struct Panel {
    rt: Runtime<View>,
    port: crate::interaction::Port,
    last: Option<std::time::Instant>,
    stage: Rc<RefCell<Stage>>,
    pub cfg: Config,
    pub commit_frames: Vec<u8>,
    shaders_pending: bool,
    cached: Vec<String>,
    notes: Vec<String>,
    paged: bool,
}
struct View {
    script: Script,
    port: crate::interaction::Port,
}

impl Panel {
    pub(crate) fn new(
        cfg: Config,
        files: Sources,
        images: crate::shader::Images,
        shader: HostNode,
        text: rune_text::TextSystem,
    ) -> Result<Self, String> {
        let shared = Rc::new(RefCell::new(Stage::default()));
        let region = HostNode::new("imeRegion", |a| {
            let mut el = crate::container(a, rune::el().hit());
            if let Some(press) = a.press_later("onSecondary") {
                el = el.on_secondary_press(move |s: &mut View, _, tx| press.run(s, tx, vec![]));
            }
            Ok(el)
        })
        .props(|k| k == "onSecondary");
        let sticker = HostNode::new("imeSticker", move |a| {
            super::leaf(a)?;
            let name = a.string("assetName").ok_or("E_ASSET_NAME")?;
            let image = images.get(name).ok_or("E_ASSET_MISSING")?;
            let w = a.number("imageWidth").ok_or("E_WIDTH")?;
            let h = a.number("imageHeight").ok_or("E_HEIGHT")?;
            if !(1.0..=W as f64).contains(&w) || !(1.0..=H as f64).contains(&h) {
                return Err("E_IMAGE_SIZE".into());
            }
            // Native pixels participate in Rune paint order but never in candidate hit maps.
            Ok(rune::el().size(w as f32, h as f32).pixels(image))
        })
        .props(|k| matches!(k, "assetName" | "imageWidth" | "imageHeight"));
        let handle = shared.clone();
        let frameref = shared.clone();
        let frame = HostNode::new("imeFrame", move |a| {
            super::leaf(a)?;
            let width = a
                .number("frameWidth")
                .filter(|x| x.is_finite() && *x >= 1. && *x <= W as f64)
                .ok_or("E_FRAME_WIDTH")?;
            if frameref
                .borrow_mut()
                .width
                .replace(width.ceil() as usize)
                .is_some()
            {
                return Err("E_MULTIPLE_FRAMES".into());
            }
            if let Some(h) = a.number("frameHeight") {
                if !(1.0..=H as f64).contains(&h) {
                    return Err("E_FRAME_HEIGHT".into());
                }
                frameref.borrow_mut().crop = Some(h.ceil() as usize);
            }
            Ok(rune::el().size(0., 0.))
        })
        .props(|k| matches!(k, "frameWidth" | "frameHeight"));
        let fonts = cfg.fonts.clone();
        let geometry = RefCell::new(Vec::<(rune_shape::Path, Area)>::new());
        let candidate = HostNode::new("imeChip", move |a| {
            super::leaf(a)?;
            let id = a.string("candidateId").ok_or("E_ID")?;
            let i = id.parse::<usize>().map_err(|_| "E_ID")?;
            let mut stage = handle.borrow_mut();
            let m = stage.labels.get(i).ok_or("E_UNKNOWN_ID")?;
            let w = a.number("tileWidth").ok_or("E_WIDTH")? as f32;
            let h = a.number("tileHeight").ok_or("E_HEIGHT")? as f32;
            let cx = a.number("labelX").map(|x| x as f32).unwrap_or(w / 2.);
            let cy = a.number("labelY").map(|x| x as f32).unwrap_or(h / 2.);
            let tw = m.width(fonts.show_comment);
            let th = m.height(fonts.show_comment);
            if !(tw..=W as f32).contains(&w)
                || !(th..=H as f32).contains(&h)
                || !(tw / 2. - 0.01..=w - tw / 2. + 0.01).contains(&cx)
                || !(th / 2. - 0.01..=h - th / 2. + 0.01).contains(&cy)
            {
                return Err("E_LABEL_BOUNDS".into());
            }
            let path = super::read_curve(a, "outlinePath")?;
            let mut cache = geometry.borrow_mut();
            let area = if let Some((_, a)) = cache.iter().find(|(p, _)| *p == path) {
                a.clone()
            } else {
                let a = Area::new(&path, FillRule::EvenOdd);
                if cache.len() >= 16 {
                    cache.remove(0);
                }
                cache.push((path, a.clone()));
                a
            };
            let [x0, y0, x1, y1] = area.bounds().ok_or("E_EMPTY")?;
            if x0 < -0.01
                || y0 < -0.01
                || x1 > w + 0.01
                || y1 > h + 0.01
                || !area.contains([cx, cy])
            {
                return Err("E_SHAPE".into());
            }
            let fill = super::read_paint(a, "paint")?;
            let ink = super::read_paint(a, "ink")?;
            let number = if a.get("numberInk").is_some() {
                super::read_paint(a, "numberInk")?
            } else {
                ink
            };
            let label = {
                let label = rune::row().center().gap(7.).size(tw + 2., th).pin(
                    Some((cx - tw / 2. - 1.).round()),
                    Some((cy - th / 2.).round()),
                    None,
                    None,
                );
                let label = label
                    .child(
                        rune::text((i + 1).to_string())
                            .font(fonts.number)
                            .color(number),
                    )
                    .child(rune::text(m.text.clone()).font(fonts.candidate).color(ink));
                if fonts.show_comment && !m.note.is_empty() {
                    label.child(rune::text(m.note.clone()).font(fonts.comment).color(number))
                } else {
                    label
                }
            };
            let surface = Shape::new().fill_area(&area, fill);
            let native = rune::canvas(surface)
                .size(w, h)
                .trace_name(MARKERS[i])
                .child(label);
            stage.built.push(Painted { i, area });
            Ok(a.on_press(rune::el().size(w, h).child(native), "onPress"))
        })
        .props(|k| {
            matches!(
                k,
                "candidateId"
                    | "tileWidth"
                    | "tileHeight"
                    | "outlinePath"
                    | "paint"
                    | "ink"
                    | "numberInk"
                    | "labelX"
                    | "labelY"
            )
        });
        let port = crate::interaction::Port::default();
        let script = Script::with_options(
            "inkflow",
            files,
            super::options(port.clone(), cfg.fonts.clone())
                .node(shader)
                .node(region)
                .node(frame)
                .node(sticker)
                .node(candidate)
                .time_limit(Duration::from_millis(35)),
        );
        if let Some(e) = script.error() {
            return Err(format!("E_COMPILE {e:?}"));
        }
        let mut rt = Runtime::with_text(
            View {
                script,
                port: port.clone(),
            },
            |s: &View, cx: &mut Cx<View>| s.script.surface(cx, &s.port.surface()),
            (cfg.width as f32, cfg.height as f32),
            Env::new(true, 1.0),
            text,
        );
        rt.poll = Some(|s, now, tx| s.script.poll(now, tx));
        Ok(Self {
            rt,
            port,
            last: None,
            stage: shared,
            cfg,
            shaders_pending: false,
            cached: vec![],
            notes: vec![],
            paged: false,
            commit_frames: vec![],
        })
    }
    pub fn present(&mut self, p: &Page, seconds: f64) -> Result<Map, String> {
        if p.words.len() > MAX_CANDIDATES
            || if p.words.is_empty() {
                p.details["task"] != true || p.selected != 0
            } else {
                p.selected >= p.words.len()
            }
        {
            return Err("E_PAGE".into());
        }
        self.rt.set_transparent(true);
        let paged = p.page > 1 || p.details["hasNext"].as_bool().unwrap_or(false);
        let labels_changed = p.words != self.cached
            || p.annotations != self.notes
            || (self.cfg.row.is_some() && paged != self.paged);
        let input = rune_text::lend(&mut self.rt.text, || {
            let mut stage = self.stage.borrow_mut();
            if labels_changed {
                // Keep the longest available prefix for the lead. Shorten only
                // rendered labels when several long phrases share a single row.
                let mut lead = self.cfg.clone();
                if lead.long_lead == Some(true) {
                    lead.limit = lead.limit.max(28);
                    lead.max_text_width = lead.max_text_width.max(360.);
                }
                let mut labels: Vec<_> = p
                    .words
                    .iter()
                    .enumerate()
                    .map(|(i, w)| {
                        if i == 0 {
                            lead.label(w, i)
                        } else {
                            self.cfg.label(w, i)
                        }
                    })
                    .collect();
                for (label, note) in labels.iter_mut().zip(&p.annotations) {
                    if note.is_empty() {
                        continue;
                    }
                    label.note = note.clone();
                    let (w, h) = rune_text::measure(note, &[], self.cfg.fonts.comment, None);
                    label.note_size = (w.ceil(), h.ceil());
                }
                if let Some(row) = self.cfg.row {
                    let mut remaining = self.cfg.width as f32 - row.overhead(labels.len(), paged);
                    for label in &labels {
                        remaining -= label.width(self.cfg.fonts.show_comment) - label.w;
                    }
                    // Reserve a readable prefix for later labels, sharing tight rows evenly.
                    let reserve = (remaining / labels.len().max(1) as f32)
                        .floor()
                        .clamp(0., 58.);
                    let mut reserved = labels.iter().map(|l| l.w.min(reserve)).sum::<f32>();
                    for (i, label) in labels.iter_mut().enumerate() {
                        reserved -= label.w.min(reserve);
                        let available = remaining - reserved;
                        if label.w > available {
                            let mut measure = if i == 0 {
                                lead.clone()
                            } else {
                                self.cfg.clone()
                            };
                            measure.max_text_width = available;
                            let fitted = measure.label(&p.words[i], i);
                            label.text = fitted.text;
                            label.w = fitted.w;
                            label.h = fitted.h;
                            label.baseline = fitted.baseline;
                        }
                        remaining -= label.w;
                    }
                }
                self.paged = paged;
                self.notes = p.annotations.clone();
                stage.labels = labels;
                self.cached = p.words.clone();
            }
            stage.width = None;
            stage.built.clear();
            stage.crop = None;
            payload(p, &stage.labels, &self.cfg, seconds)
        });
        let changed = self.port.settle(Some(p.seq), &p.details);
        self.rt.update(|script, tx| {
            // A static menu must drop old labels and resize with its hit regions.
            if self.cfg.fps == 0 && (changed || labels_changed) && p.details["task"] != true {
                tx.instant();
            }
            tx.request_poll();
            if changed && script.port.live() {
                script.script.fire("input", [input.clone()]);
            }
            script.script.fire("frame", [input]);
        });
        let now = std::time::Instant::now();
        let dt = self
            .last
            .replace(now)
            .map_or(0., |last| now.duration_since(last).as_secs_f64());
        self.rt.frame(dt);
        if let Some(e) = self.rt.state.script.error() {
            return Err(format!("E_RENDER {e:?}"));
        }
        let stage = self.stage.borrow();
        let width = stage.width.unwrap_or(self.cfg.width);
        let height = stage.crop.unwrap_or(self.cfg.height);
        if width > self.cfg.width || height > self.cfg.height {
            return Err("E_VIEWPORT".into());
        }
        let mut map = Map {
            width,
            height,
            bands: Vec::new(),
        };
        // Native regions only describe OS click-through. Rune dispatches the events.
        for rect in self.rt.hit_regions() {
            let [x, y, r, b] = self.rt.to_window(*rect);
            let l = x.floor() as usize;
            let t = y.floor() as usize;
            let r = (r.ceil() as usize).min(width);
            let b = (b.ceil() as usize).min(height);
            if l < r && t < b {
                if map.bands.len() >= BANDS {
                    return Err("E_BANDS".into());
                }
                map.bands.push([l, t, r, b, REGION]);
            }
        }
        let mut visible = Vec::new();
        self.rt.visit_layout(|n| {
            if let Some(i) = MARKERS.iter().position(|&m| Some(m) == n.trace_name) {
                visible.push((i, n.rect, n.visible, n.opacity, n.disabled));
            }
        });
        let mut occurrences = [0usize; MAX_CANDIDATES];
        for (i, [x, y, _, _], [l, t, w, h], opacity, disabled) in visible {
            let occurrence = occurrences[i];
            occurrences[i] += 1;
            if disabled || opacity <= 0. || w <= 0. || h <= 0. {
                continue;
            }
            if let Some(shape) = stage.built.iter().filter(|s| s.i == i).nth(occurrence) {
                map.append(Hit {
                    i,
                    origin: [x, y],
                    clip: [l, t, l + w, t + h],
                    area: shape.area.clone(),
                })?;
            }
        }
        Ok(map)
    }
    pub fn pointer(&mut self, kind: u32, x: f32, y: f32, dx: f32, dy: f32) -> Option<String> {
        if ![x, y, dx, dy]
            .iter()
            .all(|n| n.is_finite() && n.abs() < 65536.)
        {
            return None;
        }
        if kind != 7 {
            self.port.begin();
        }
        match kind {
            0 => self.rt.pointer_move(x, y),
            1 => self.rt.pointer_down(x, y),
            2 => self.rt.pointer_up(x, y),
            3 => self.rt.pointer_leave(),
            4 => self.rt.wheel_xy(x, y, dx, dy),
            5 => self.rt.secondary_down(x, y),
            6 => self.rt.secondary_up(x, y),
            8 => self.rt.button_down(x, y, rune::PointerButton::Middle),
            9 => self.rt.button_up(x, y, rune::PointerButton::Middle),
            _ => self.rt.cancel_pointer(),
        }
        self.port.end()
    }
    pub(crate) fn bind_task(&self, id: &str, jobs: std::sync::Arc<serde_json::Value>) {
        self.port.bind_task(id, jobs);
    }
    pub fn connect(&self, work: &std::path::Path) {
        self.port.connect(work);
    }
    pub fn next_draw(&self) -> Option<Duration> {
        let fps = self.cfg.fps;
        let frame = if fps > 0 {
            Some(Duration::from_secs_f64(1. / fps as f64))
        } else if self.shaders_pending || self.rt.animating() {
            Some(Duration::from_secs_f64(1. / 60.))
        } else {
            None
        };
        frame
            .into_iter()
            .chain(self.rt.next_wake())
            .chain(self.port.busy().then_some(Duration::from_millis(20)))
            .chain(
                self.port
                    .refresh_frames()
                    .map(|_| Duration::from_millis(16)),
            )
            .min()
            .map(|d| d.max(Duration::from_millis(4)))
    }
    pub fn clear(&mut self) {
        self.rt.cancel_pointer();
        if self.port.settle(None, &serde_json::Value::Null) {
            self.rt.state.script.fire("close", []);
        }
        self.last = None;
        self.cached.clear();
        self.notes.clear();
        self.stage.borrow_mut().labels.clear();
    }
    pub(crate) fn rest_script(
        &mut self,
    ) -> (&mut rune_host::runtime::RuntimeCore, serde_json::Value) {
        let script = &mut self.rt.state.script;
        let before = script.memory();
        script.trim_idle();
        let mut snapshot = crate::memory::script(script);
        snapshot["scriptLiveBytesBeforeTrim"] = before.into();
        (self.rt.core_mut(), snapshot)
    }
    pub fn static_mode(&mut self) {
        self.cfg.fps = 0;
        self.rt.set_srgb_blend(true);
        rune::render::cpu_boot::attach_text(&mut self.rt.text.atlas);
    }

    // CpuPainter retains tile information across calls. Keep one stable BGRA
    // canvas, never use a rotating shared slot as a retained rendering target.
    pub fn draw_static(
        &mut self,
        painter: &mut rune::render::cpu_boot::CpuPainter,
        canvas: &mut [u8],
    ) -> Result<(), rune::render::cpu_boot::NeedsGpu> {
        use rune::render::cpu_boot::{Scene, Target};
        let rt = &mut self.rt;
        let _ = painter.fill_masks(&mut rt.text.atlas);
        let size = (self.cfg.width as u32, self.cfg.height as u32);
        let scene = Scene::new(
            &rt.instances,
            &rt.text.atlas,
            &rt.images,
            size,
            rt.clear_color(),
        )
        .srgb_blend(true)
        .fade_stops(rt.fade_stops());
        painter.paint(&scene, &mut Target::new(canvas, size.0, size.1))?;
        Ok(())
    }
    pub fn draw_band(
        &mut self,
        gpu: &rune::render::Gpu,
        renderer: &mut rune::render::Renderer,
        target: &rune::render::Offscreen,
        bank: &rune_staging::Readback,
    ) {
        renderer.render_runtime_to_offscreen_with(
            &gpu.device,
            &gpu.queue,
            target,
            &mut self.rt,
            |encoder| bank.copy_from(encoder, target.texture()),
        );
        // Offscreen panels have no window event loop to wake a static view after compilation.
        self.shaders_pending = renderer.element_shaders_pending();
    }
    pub fn draw(
        &mut self,
        gpu: &rune::render::Gpu,
        renderer: &mut rune::render::Renderer,
        target: &rune::render::Offscreen,
    ) {
        renderer.render_runtime_to_offscreen(&gpu.device, &gpu.queue, target, &mut self.rt);
    }
}
