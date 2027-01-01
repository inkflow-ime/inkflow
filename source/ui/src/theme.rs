use inkflow_project_data::view as plugin_source;
use crate::assets;
use crate::join::{COMMIT_FRAMES, COMMIT_SIDE, Config, H, MAX_CANDIDATES, Page, Panel, W};
use rune_psychoscript::Sources;
use serde_json::{Value, json};
use std::{fs, path::Path, time::Instant};
use std::{rc::Rc, sync::Arc};

fn plugin_view(home: &Path, key: &str) -> Option<(Value, &'static str)> {
    let index = plugin_source::index(home, None).ok()??;
    for (id, entry) in index["items"].as_object()? {
        let Ok(row) = plugin_source::metadata(home, id, entry.clone()) else {continue};
        for slot in ["task", "window"] {
            let base = plugin_source::view_id(&row, slot);
            if base == key
                || key
                    .rsplit_once('-')
                    .is_some_and(|(prefix, _)| prefix == base)
            {
                if row["views"][slot].is_object() && (base != key) == row["workers"].is_object() {
                    return Some((row, slot));
                }
            }
        }
    }
    None
}
fn library(manifest: &Value) -> Sources {
    Sources::new()
        .with("sdk/sdk.tsx", include_str!("../../../sdk/sdk.tsx"))
        .with("sdk/graphics.ts", include_str!("../../../sdk/graphics.ts"))
        .entry(format!(
            "themes/live/{}",
            manifest["entry"].as_str().expect("validated entry")
        ))
}
fn config(m: &Value, fonts: crate::typography::Typography) -> Result<Config, String> {
    let integer = |k: &str, lo: u64, hi: u64| -> Result<u64, String> {
        m[k].as_u64()
            .filter(|v| (lo..=hi).contains(v))
            .ok_or_else(|| format!("E_MANIFEST_{}", k.to_uppercase()))
    };
    let api = crate::join::THEME_API as u64;
    integer("api", api, api)?;
    let optional = |k: &str, lo, hi, default| {
        if m.get(k).is_some() {
            integer(k, lo, hi)
        } else {
            Ok(default)
        }
    };
    if m.get("requiresGpu").is_some_and(|v| !v.is_boolean()) {
        return Err("E_GPU".into());
    }
    Ok(Config {
        fonts,
        width: optional("width", 1, W as u64, 1152)? as usize,
        height: optional("height", 1, H as u64, 64)? as usize,
        row: match (m.get("layout"), m.get("rowCost")) {
            (None, None) => None,
            (Some(Value::String(layout)), None) if layout == "free" => None,
            (Some(Value::String(layout)), cost) if layout == "row" => {
                let cost = cost.filter(|v| v.is_object()).ok_or("E_ROW_COST")?;
                Some(serde::Deserialize::deserialize(cost).map_err(|_| "E_ROW_COST")?)
            }
            _ => return Err("E_LAYOUT".into()),
        },
        limit: optional("maxChars", 1, usize::MAX as u64, usize::MAX as u64)? as usize,
        long_lead: m
            .get("longLead")
            .map(|v| v.as_bool().ok_or("E_LONG_LEAD"))
            .transpose()?,
        max_text_width: optional("maxTextWidth", 1, W as u64, W as u64)? as f32,
        center: m
            .get("center")
            .map(|v| v.as_bool().ok_or("E_CENTER"))
            .transpose()?
            .unwrap_or(false),
        fps: optional("fps", 0, crate::join::MAX_FPS as u64, 0)? as u32,
    })
}
pub use assets::read;
pub use assets::safe_name;
#[derive(Clone, PartialEq, Eq)]
pub struct Bundle {
    pub id: String,
    pub(crate) manifest: Value,
    pub(crate) files: Sources,
    shaders: crate::shader::Sources,
    images: assets::Assets,
    pub(crate) jobs: Option<Arc<Value>>,
}
impl Bundle {
    fn from_sources(id: &str, files: &Value, manifest: Value, images: assets::Assets) -> Self {
        let mut sources = library(&manifest);
        let mut shaders = crate::shader::Sources::new();
        for (name, source) in files.as_object().unwrap() {
            if name.ends_with(".wgsl") && !name.starts_with(assets::PREFIX) {
                shaders.insert(name.clone(), source.as_str().unwrap().into());
            } else if assets::module(name) {
                sources.insert(
                    format!("themes/live/{name}"),
                    source.as_str().unwrap().to_owned(),
                );
            }
        }
        Self {
            id: id.into(),
            manifest,
            files: sources,
            shaders,
            images,
            jobs: None,
        }
    }
    fn rescue() -> Self {
        let manifest: Value =
            serde_json::from_str(include_str!("../../../sdk/rescue/manifest.json")).unwrap();
        let mut files = json!({});
        files[manifest["entry"].as_str().unwrap()] =
            include_str!("../../../sdk/rescue/index.tsx").into();
        Self::from_sources("builtin", &files, manifest, Default::default())
    }
    pub fn load(root: &Path, id: &str) -> Result<Self, String> {
        Self::reload(root, id, None)
    }
    pub(crate) fn plugin(id: &str, scripts_only: bool) -> Result<Self, String> {
        let home = inkflow_project_data::data_dir()
            .ok_or("E_PLUGIN_HOME")?
            .join(inkflow_project_data::STUDIO);
        let (source, slot) = plugin_view(&home, id).ok_or("E_PLUGIN_CHANGED")?;
        let mut p = plugin_source::source(&home, &source)?;
        p["$object"]=source["$object"].clone();
        let view = &p["views"][slot];
        let (files, manifest, images) = if scripts_only {
            // The observer only requests a hot swap for an unchanged window
            // manifest, shader set and asset table. Keep Rune's live textures.
            if slot != "window" {
                return Err("E_WINDOWS".into());
            }
            let (files, manifest) = assets::plugin_files(view)?;
            (files, manifest, Default::default())
        } else {
            let assets = plugin_source::view_assets(&home, &source, slot)?;
            assets::plugin_view(&home, &p, view, &assets)?
        };
        let mut bundle = Self::from_sources(id, &files, manifest, images);
        bundle.jobs = Some(Arc::new(inkflow_services::jobs(&p).ok_or("E_PLUGIN_JOBS")?));
        Ok(bundle)
    }
    fn reload(root: &Path, id: &str, previous: Option<&Self>) -> Result<Self, String> {
        if !safe_name(id) {
            return Err("E_ID".into());
        }
        if id.starts_with("plugin-") {
            return Self::plugin(id, false);
        }
        let dir = root.join("themes").join(id);
        let cached = previous.filter(|b| b.id == id).map(|b| &b.images);
        let dirs = rune::dirs::AppDirs::new("inkflow");
        let (files, manifest, images) =
            assets::directory(&dir, cached, dirs.as_ref().map(|d| d.cache()))?;
        Ok(Self::from_sources(id, &files, manifest, images))
    }
    pub(crate) fn into_files(self) -> Sources {
        self.files
    }
    pub fn images(&self) -> &assets::Assets {
        &self.images
    }
    pub fn compile(&self, p: Option<&Page>) -> Result<Panel, String> {
        self.compile_for(p, false)
    }
    pub(crate) fn pixels(&self) -> Result<crate::shader::Images, String> {
        let mut pixels = std::collections::BTreeMap::new();
        let mut limits =
            rune_codecs::DecodeLimits::new(4096, 4096, 16 * 1024 * 1024, 80 * 1024 * 1024);
        for (name, image) in &self.images {
            if assets::is_font(name) {
                continue;
            }
            let png = rune_codecs::png::decode_rgba8(&image.bytes, limits).map_err(|_| "E_PNG")?;
            if png.info.actl.is_some() {
                return Err("E_APNG_USE_FRAMES".into());
            }
            let (w, h) = (png.info.width, png.info.height);
            limits.max_pixels -= u64::from(w) * u64::from(h);
            pixels.insert(name.clone(), rune::Pixels::from_rgba(w, h, png.pixels));
        }
        Ok(pixels)
    }
    pub(crate) fn shader_node(
        &self,
        pixels: &crate::shader::Images,
        cpu: bool,
    ) -> Result<rune_psychoscript::HostNode, String> {
        crate::shader::node(&self.shaders, pixels, cpu)
    }
    pub fn compile_for(&self, p: Option<&Page>, cpu: bool) -> Result<Panel, String> {
        let mut text = if self.images.keys().any(|key| assets::is_font(key)) {
            rune_text::TextSystem::with_config(rune_text::FontConfig::new())
        } else {
            rune_text::TextSystem::default()
        };
        text.set_respect_user_font_smoothing(false);
        let fonts = crate::typography::Typography::load(&self.manifest, &self.images, |blob| {
            text.add_sfnt_blob(blob)
        })?;
        let cfg = config(&self.manifest, fonts)?;
        let pixels = self.pixels()?;
        // Preload decoration only. The native host can dismiss all candidate
        // pixels immediately, without calling the script during a commit.
        let mut commit_frames = Vec::new();
        if let Some(value) = self.manifest.get("commitFrames") {
            let names = value
                .as_array()
                .filter(|v| v.len() <= COMMIT_FRAMES)
                .ok_or("E_COMMIT_FRAMES")?;
            for name in names {
                let image = name
                    .as_str()
                    .and_then(|k| pixels.get(k))
                    .filter(|image| image.size() == (COMMIT_SIDE as u32, COMMIT_SIDE as u32))
                    .ok_or("E_COMMIT_FRAME")?;
                let mut rgba = image.rgba();
                for px in rgba.chunks_exact_mut(4) {
                    let a = u16::from(px[3]);
                    for c in &mut px[..3] {
                        *c = ((u16::from(*c) * a + 127) / 255) as u8;
                    }
                    #[cfg(windows)]
                    px.swap(0, 2);
                }
                commit_frames.extend_from_slice(&rgba);
            }
        }
        let shader = self.shader_node(&pixels, cpu)?;
        let mut panel = Panel::new(cfg, self.files.clone(), pixels, shader, text)?;
        if let Some(jobs) = &self.jobs {
            panel.bind_task(&self.id, jobs.clone());
        }
        panel.commit_frames = commit_frames;
        if cpu {
            panel.static_mode();
        }
        if let Some(page) = p {
            panel.present(page, 0.)?;
        }
        Ok(panel)
    }
}
/// Validate themes outside the input path during CLI checks.
pub fn verify(panel: &mut Panel) -> Result<(), String> {
    for n in [1, 5, 9, MAX_CANDIDATES] {
        let mut page = Page::sample_with_count(n);
        page.selected = n - 1;
        panel.present(&page, 0.1)?;
    }
    Ok(())
}

pub struct Live {
    cpu: bool,
    staged: bool,
    pub panel: Panel,
    pub id: String,
    pub started: Instant,
    pub generation: u64,
    last: Option<Result<Rc<Bundle>, String>>,
    active: Rc<Bundle>,
    previous: Option<Rc<Bundle>>,
    pub requested: String,
}
impl Live {
    pub fn new(cpu: bool, staged: bool) -> Self {
        let active = Rc::new(Bundle::rescue());
        Self {
            cpu,
            staged,
            panel: active.compile_for(None, cpu).expect("built-in theme"),
            id: active.id.clone(),
            started: Instant::now(),
            generation: 0,
            last: None,
            active,
            previous: None,
            requested: String::new(),
        }
    }
    // Static mode intentionally zeros the runtime FPS. Read the original
    // manifest instead, including effects which need a GPU even at rest.
    pub fn prefers_gpu(&self) -> bool {
        let m = &self.active.manifest;
        !self.active.shaders.is_empty()
            || m["fps"].as_u64().unwrap_or(0) > 0
            || m["requiresGpu"].as_bool() == Some(true)
    }
    pub fn activate(&mut self, root: &Path) {
        self.staged = false;
        self.report(root, None);
    }
    fn report(&self, root: &Path, error: Option<&str>) {
        if self.staged {
            return;
        }
        let state = root.join("state");
        let reason = error.map(|e| e.split_whitespace().next().unwrap_or("E_THEME"));
        let status = json!({"api":crate::join::THEME_API,"active":self.id,"requested":self.requested,"generation":self.generation,
            "error":reason,"pid":std::process::id(),"backend":if self.cpu {"cpu"}else{"gpu"},"fps":self.panel.cfg.fps});
        let tmp = state.join(format!(".ui-{}.tmp", std::process::id()));
        if fs::write(&tmp, status.to_string()).is_ok() {
            let _ = fs::rename(tmp, state.join("ui.json"));
        }
        if std::env::var_os("INKFLOW_PRIVATE_TEST").is_some() {
            eprintln!("Theme {status} {error:?}");
        }
    }
    pub fn check(&mut self, root: &Path, page: Option<&Page>, id: &str) -> bool {
        // Published plugin view keys include immutable source and asset identities.
        // A page update cannot change that content. Editable themes still reload.
        if id.starts_with("plugin-") && self.id == id && self.requested == id {
            return false;
        }
        let previous = self
            .last
            .as_ref()
            .and_then(|v| v.as_ref().ok())
            .map(Rc::as_ref);
        let next = Bundle::reload(root, id, previous).map(Rc::new);
        if self.requested == id && self.last.as_ref() == Some(&next) {
            return false;
        }
        self.last = Some(next.clone());
        self.requested = if safe_name(id) { id.into() } else { "?".into() };
        match next.and_then(|b| b.compile_for(page, self.cpu).map(|p| (b, p))) {
            Ok((b, p)) => {
                let old = std::mem::replace(&mut self.active, b);
                self.previous = (old.id == id).then_some(old);
                self.panel = p;
                self.id = self.active.id.clone();
                self.generation += 1;
                self.started = Instant::now();
                self.report(root, None);
                true
            }
            Err(e) => {
                // Never pass input to the previous script after a theme change.
                if self.id != id {
                    let safe = Rc::new(Bundle::rescue());
                    self.panel = safe.compile_for(None, self.cpu).expect("built-in theme");
                    self.id = safe.id.clone();
                    self.active = safe;
                    self.previous = None;
                    self.generation += 1;
                    self.report(root, Some(&e));
                    return true;
                }
                self.report(root, Some(&e));
                false
            }
        }
    }
    pub fn recover(&mut self, root: &Path, page: &Page, error: &str) {
        let previous = self
            .previous
            .take()
            .and_then(|b| b.compile_for(Some(page), self.cpu).ok().map(|p| (b, p)));
        let (b, p) = previous.unwrap_or_else(|| {
            let safe = Rc::new(Bundle::rescue());
            let p = safe.compile_for(None, self.cpu).unwrap();
            (safe, p)
        });
        self.id = b.id.clone();
        self.active = b;
        self.panel = p;
        self.generation += 1;
        self.started = Instant::now();
        self.report(root, Some(error));
    }
}
