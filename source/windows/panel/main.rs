// The TSF DLL never loads Rune or runs theme scripts. A long-lived worker owns
// the renderer, and the host's stdin pipe bounds its lifetime.
use inkflow_panel::{
    join::{Map, Page},
    surface::Painter,
    theme::{self, Bundle, Live},
};
use std::{
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(windows)]
#[path = "../ipc/sample.rs"]
mod sample;
#[cfg(windows)]
#[path = "../ipc/listener.rs"]
mod listener;
#[cfg(windows)]
mod server;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../../bindings/generated/pipe.rs"]
mod wire;

#[derive(Clone)]
struct Themes {
    stock: PathBuf,
    user: PathBuf,
}

impl Themes {
    fn root(&self, id: &str) -> &Path {
        if theme::safe_name(id) && self.user.join("themes").join(id).is_dir() {
            &self.user
        } else {
            &self.stock
        }
    }
    fn active(&self) -> String {
        theme::read(&self.user.join("active"), 96)
            .map(|s| s.trim().to_owned())
            .unwrap_or_else(|_| include_str!("../../themes.txt").lines().next().unwrap().to_owned())
    }
    fn check(&self, id: &str) -> Result<(), String> {
        let bundle = Bundle::load(self.root(id), id)?;
        Self::verify(&bundle, false)
    }
    fn verify(bundle: &Bundle, gpu: bool) -> Result<(), String> {
        let id = &bundle.id;
        let mut panel = bundle.compile_for(None, !gpu)?;
        theme::verify(&mut panel)?;
        let mut painter = if gpu {
            Painter::try_gpu()?
        } else {
            Painter::cpu()
        };
        let sample = Page::sample();
        let map = panel.present(&sample, 0.)?;
        let mut rgba = vec![0; map.width * map.height * 4];
        if !painter.draw(&mut panel, map.width, &mut rgba) {
            return Err(format!("{id}: paint failed"));
        }
        println!("{id} {}x{} OK", map.width, map.height);
        Ok(())
    }
}

struct Render {
    themes: Themes,
    live: Live,
    painter: Painter,
    gpu: bool,
    gpu_failed: bool,
    backend: String,
    sampled: Option<(Instant, bool, bool)>,
    check_at: Instant,
    bound_theme: String,
    revision: u64,
}

impl Render {
    fn new(themes: Themes) -> Self {
        let live = Live::new(true, true);
        Self {
            themes,
            painter: Painter::cpu(),
            live,
            gpu: false,
            gpu_failed: false,
            backend: String::new(),
            sampled: None,
            check_at: Instant::now(),
            bound_theme: String::new(),
            revision: 0,
        }
    }

    fn refresh(&mut self, page: &Page) {
        let now = Instant::now();
        let bound = page.details["theme"].as_str().unwrap_or_default();
        if now < self.check_at && bound == self.bound_theme {
            return;
        }
        self.bound_theme = bound.to_owned();
        self.check_at = now + Duration::from_millis(250);
        let id = page.details["theme"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| self.themes.active());
        let root = self.themes.root(&id);
        let mut changed = self.live.check(root, Some(page), &id);
        // Keep the last checked choice during a failed or partial publication.
        if let Ok(value) = std::env::var("INKFLOW_RENDERER") {
            self.backend = value;
        } else if let Ok(Some((_, _, body))) =
            inkflow_project_data::snapshot(&self.themes.user.join("studio"), None)
        {
            self.backend = body.lines().find_map(|line| line.strip_prefix("renderer="))
                .unwrap_or_default().to_owned();
        }
        let backend = self.backend.as_str();
        let gpu =
            !self.gpu_failed && backend != "cpu" && (backend == "gpu" || self.live.prefers_gpu());
        if gpu != self.gpu {
            let painter = if gpu {
                match std::panic::catch_unwind(Painter::try_gpu)
                    .unwrap_or_else(|_| Err("GPU initialization failed".into())) {
                    Ok(p) => Some(p),
                    Err(_) => {
                        self.gpu_failed = true;
                        None
                    }
                }
            } else {
                Some(Painter::cpu())
            };
            if let Some(painter) = painter {
                let mut next = Live::new(!gpu, true);
                next.check(root, Some(page), &id);
                self.live = next;
                self.painter = painter;
                self.gpu = gpu;
                changed = true;
            }
        }
        if changed {
            self.revision += 1;
            self.painter.reset();
        }
    }

    fn draw(&mut self, page: &Page) -> Result<(Map, Vec<u8>), String> {
        let seconds = self.live.started.elapsed().as_secs_f64();
        self.live.panel.connect(&self.themes.user.join("work"));
        let map = self.live.panel.present(page, seconds)?;
        let mut pixels = vec![0; map.width * map.height * 4];
        let paint = || self.painter.draw(&mut self.live.panel, map.width, &mut pixels);
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(paint)) {
            Ok(true) => {}
            Err(_) if self.gpu => std::process::exit(72),
            _ => return Err("E_PAINT".into()),
        }
        #[cfg(windows)]
        if self.sampled.is_none_or(|(at, gpu, failed)| {
            gpu != self.gpu || failed != self.gpu_failed || at.elapsed() >= Duration::from_secs(1)
        }) {
            sample::send(wire::SAMPLE_FRAME, 1 + self.gpu as u32 + 2 * self.gpu_failed as u32);
            self.sampled = Some((Instant::now(), self.gpu, self.gpu_failed));
        }
        // UpdateLayeredWindow expects premultiplied BGRA.
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Ok((map, pixels))
    }

    fn frame(&mut self, page: &Page, cached: Option<u64>) -> Result<Vec<u8>, String> {
        self.refresh(page);
        if self.live.panel.next_draw().is_none() && cached == Some(self.revision) {
            return Ok(Vec::new());
        }
        let (map, pixels) = self.draw(page).or_else(|e| {
            self.live.recover(&self.themes.user, page, &e);
            self.revision += 1;
            self.painter.reset();
            self.draw(page)
        })?;
        // The high byte of the backend word counts optional 64x64 BGRA
        // decoration frames. Keep the existing pipe's total size bound.
        let mut frames = self.live.panel.commit_frames.as_slice();
        if pixels.len() + 10 * map.bands.len() + frames.len()
            > inkflow_panel::join::W * inkflow_panel::join::H * 4 + inkflow_panel::join::BANDS * 10
        {
            frames = &[];
        }
        let mut output =
            Vec::with_capacity(16 + 10 * map.bands.len() + pixels.len() + frames.len());
        // LE u16 words followed by tightly packed premultiplied pixels.
        for n in [
            map.width,
            map.height,
            self.live.panel.next_draw().map_or(0, |d| {
                (1. / d.as_secs_f64())
                    .ceil()
                    .clamp(1., inkflow_panel::join::MAX_FPS as f64) as usize
            }),
            self.live.panel.cfg.center as usize,
            self.gpu as usize | ((frames.len() / inkflow_panel::join::COMMIT_BYTES) << 8),
            map.bands.len(),
        ]
        .into_iter()
        .chain(map.bands.into_iter().flatten())
        {
            output.extend_from_slice(&(n as u16).to_le_bytes());
        }
        output.extend_from_slice(&pixels);
        output.extend_from_slice(frames);
        Ok(output)
    }
}

fn main() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let themes = Themes {
        stock: exe.parent().unwrap().to_owned(),
        user: PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("missing LOCALAPPDATA")?)
            .join("InkFlow"),
    };
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, id] = args.as_slice()
        && mode == "--app"
    {
        return inkflow_panel::application::launch(themes.root(id), &themes.user.join("work"), id);
    }
    match args.first().map(String::as_str) {
        #[cfg(windows)]
        Some("--serve") => {
            std::thread::spawn(|| {
                let _ = io::stdin().read(&mut [0]);
                std::process::exit(0);
            });
            server::run(themes).map_err(|e| e.to_string())
        }
        Some("--thumbnail") if args.len() == 2 => {
            let id = &args[1];
            inkflow_panel::surface::thumbnail(&Bundle::load(themes.root(id), id)?)
        }
        Some("--check-gpu") if args.len() == 2 => {
            let id = &args[1];
            Themes::verify(&Bundle::load(themes.root(id), id)?, true)
        }
        Some("--check") if args.len() > 1 => {
            for id in &args[1..] {
                themes.check(id)?;
            }
            Ok(())
        }
        _ => Err("usage: InkFlow-Panel --check ID... | --check-gpu ID".into()),
    }
}
