use crate::join::Panel;
use rune::render::cpu_boot::CpuPainter;
use rune::{
    gpu,
    render::{Gpu, OFFSCREEN_FORMAT, Offscreen, Renderer},
};
use rune_host::{
    platform::memory_pressure::{self, MemoryPressure},
    render::residency::ResidencyDetail,
    window::{rest, retire::Retire},
};
use rune_staging::Readback;
use std::{sync::Arc, time::Instant};

// Keep the full SDK layout viewport. Only transfer the occupied band to
// the CPU, rounded up to a reusable size, and copy directly into the slot.
struct Surface {
    target: Offscreen,
    bank: Option<(usize, Readback)>,
}
impl Surface {
    pub fn new(gpu: &Gpu, width: usize, height: usize) -> Self {
        let texture = gpu.device.create_texture(&gpu::TextureDescriptor {
            label: Some("candidate viewport"),
            size: gpu::Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            format: OFFSCREEN_FORMAT,
            usage: gpu::TextureUsages::RENDER_ATTACHMENT | gpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            target: Offscreen::from_texture(texture),
            bank: None,
        }
    }
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &mut Renderer,
        panel: &mut Panel,
        width: usize,
        dst: &mut [u8],
    ) {
        let band = width.next_multiple_of(64).min(self.target.width as usize);
        if self.bank.as_ref().is_none_or(|(w, _)| *w < band) {
            self.bank = Some((
                band,
                Readback::new(
                    &gpu.device,
                    "candidate pixels",
                    band as u32,
                    self.target.height,
                    4,
                ),
            ));
        }
        let bank = &self.bank.as_ref().unwrap().1;
        panel.draw_band(gpu, renderer, &self.target, bank);
        let buffer = bank.buffer();
        buffer.slice(..).map_async(gpu::MapMode::Read, |_| {});
        gpu::health::poll(&gpu.device, gpu::PollType::wait_indefinitely()).expect("candidate GPU");
        {
            let data = buffer
                .slice(..)
                .get_mapped_range()
                .expect("candidate pixels");
            for (out, row) in dst
                .chunks_exact_mut(width * 4)
                .zip(data.chunks_exact(bank.padded_row() as usize))
            {
                out.copy_from_slice(&row[..width * 4]);
            }
        }
        buffer.unmap();
    }
}

struct Animated {
    surface: Option<Surface>,
    renderer: Renderer,
    retire: Retire,
    gpu: Arc<Gpu>,
}

enum Backend {
    Static(Box<CpuPainter>, Vec<u8>),
    Animated(Box<Animated>),
}

pub struct Painter {
    backend: Backend,
    pressure_due: Option<Instant>,
}

impl Painter {
    pub fn cpu() -> Self {
        Self {
            backend: Backend::Static(Box::new(CpuPainter::new(1)), Vec::new()),
            pressure_due: None,
        }
    }

    pub fn try_gpu() -> Result<Self, String> {
        // Some drivers create their own shader cache only if the XDG cache
        // root already exists. Direct loading no longer runs other drivers
        // that might have created it first. A read-only home is still valid.
        #[cfg(target_os = "linux")]
        if let Some(dirs) = rune::dirs::AppDirs::new("inkflow")
            && let Some(root) = dirs.cache().parent()
            && !root.is_dir()
        {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(root);
        }
        let gpu = Arc::new(Gpu::try_new(Gpu::instance(), None)?);
        let renderer = Renderer::try_new(&gpu.device, OFFSCREEN_FORMAT)?;
        Ok(Self {
            backend: Backend::Animated(Box::new(Animated {
                gpu,
                renderer,
                surface: None,
                retire: Retire::default(),
            })),
            pressure_due: None,
        })
    }

    // The platform has already waited for the panel to stay hidden. Never
    // sample OS memory on an input event or while an animation is running.
    pub fn trim(&mut self, panel: &mut Panel) {
        self.give_back(panel, memory_pressure::current_level());
    }

    fn give_back(&mut self, panel: &mut Panel, pressure: MemoryPressure) {
        let all = pressure.is_low();
        let viewport = (panel.cfg.width * panel.cfg.height * 4) as u64;
        let (rt, mut snapshot) = panel.rest_script();
        let budgeted = rune::image::gpu_budget_active();
        if all {
            rt.on_memory_pressure(pressure == MemoryPressure::Critical, true);
        }
        if budgeted {
            rt.rest_unseen();
        } else {
            if all {
                rt.drop_images();
            }
            rt.rest();
        }
        if all {
            rt.sweep_images_after_on_rest(budgeted);
        }
        match &mut self.backend {
            Backend::Static(painter, canvas) => {
                *canvas = Vec::new();
                if painter.give_back(all, &mut rt.text.atlas.resident_caches) {
                    rt.invalidate();
                }
                // A fresh canvas cannot reuse the previous frame's tile hashes.
                painter.forget();
            }
            Backend::Animated(state) => {
                let Animated {
                    gpu,
                    renderer,
                    surface,
                    retire,
                } = state.as_mut();
                let dropped = if all {
                    surface.take().is_some()
                } else {
                    surface.as_mut().and_then(|s| s.bank.take()).is_some()
                };
                #[cfg(target_os = "linux")]
                {
                    snapshot["vulkanDirect"] = Gpu::is_direct_driver_instance(&gpu.instance).into();
                }
                snapshot["rendererBytesBeforeTrim"] =
                    renderer.gpu_resource_usage().total().bytes.into();
                let active = renderer.cache_budget();
                let idle = if all { 0 } else { active.min(viewport * 2) };
                renderer.set_cache_budget(idle);
                // Rune owns atlas synchronization, cache eviction, non-blocking
                // polling and the retry deadline for work still in flight.
                retire.give_back_with_drop(
                    gpu,
                    renderer,
                    rt,
                    all,
                    Instant::now(),
                    ResidencyDetail::Owners,
                    dropped,
                );
                if !all {
                    renderer.trim_uploads();
                }
                renderer.set_cache_budget(active);
                snapshot["rendererBytes"] = renderer.gpu_resource_usage().total().bytes.into();
                snapshot["idleLayerBudgetBytes"] = idle.into();
            }
        }
        snapshot["pressureTrim"] = all.into();
        crate::memory::publish("panel", snapshot);
        rest::maybe_trim_heap();
        self.pressure_due = (!all).then(|| Instant::now() + rest::SUSTAINED_TRIM_AFTER);
    }

    // Both event loops sleep until this deadline or the next incoming message.
    // After a deep trim only Rune's outstanding GPU submissions can wake us.
    pub fn poll_hidden(&mut self, panel: &mut Panel, now: Instant) -> Option<Instant> {
        if self.pressure_due.is_some_and(|due| due <= now) {
            let level = memory_pressure::current_level();
            if level.is_low() {
                self.give_back(panel, level);
            } else {
                self.pressure_due = Some(now + rest::SUSTAINED_TRIM_AFTER);
            }
        }
        if let Backend::Animated(state) = &mut self.backend {
            state.retire.poll_due(now);
            if let Some(due) = state.retire.deadline() {
                return Some(self.pressure_due.map_or(due, |t| t.min(due)));
            }
        }
        self.pressure_due
    }

    pub fn reset(&mut self) {
        if let Backend::Static(painter, canvas) = &mut self.backend {
            painter.forget();
            canvas.clear();
        }
    }
    pub fn draw(&mut self, panel: &mut Panel, width: usize, dst: &mut [u8]) -> bool {
        let height = panel.cfg.height;
        self.pressure_due = None;
        match &mut self.backend {
            Backend::Static(painter, canvas) => {
                canvas.resize(panel.cfg.width * height * 4, 0);
                if let Err(reason) = panel.draw_static(painter, canvas) {
                    if std::env::var_os("INKFLOW_PRIVATE_TEST").is_some() {
                        eprintln!("InkFlow CPU paint: {reason:?}");
                    }
                    painter.forget();
                    return false;
                }
                for (out, row) in dst
                    .chunks_exact_mut(width * 4)
                    .zip(canvas.chunks_exact(panel.cfg.width * 4))
                {
                    for (a, b) in out.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                        a.copy_from_slice(&[b[2], b[1], b[0], b[3]]);
                    }
                }
            }
            Backend::Animated(state) => {
                let Animated {
                    gpu,
                    renderer,
                    surface,
                    ..
                } = state.as_mut();
                if surface.as_ref().is_some_and(|s| {
                    s.target.height as usize != height || s.target.width as usize != panel.cfg.width
                }) {
                    *surface = None;
                }
                surface
                    .get_or_insert_with(|| Surface::new(gpu, panel.cfg.width, height))
                    .draw(gpu, renderer, panel, width, dst);
            }
        }
        true
    }
}

// A settings preview is a single frame rendered in the isolated draft checker.
// The reply is a pair of little-endian dimensions followed by straight RGBA8.
pub fn thumbnail(bundle: &crate::theme::Bundle) -> Result<(), String> {
    use std::io::Write;
    let page = crate::join::Page {
        raw: "chun".into(),
        annotations: ["chūn","chún","chún","chún","chún"].map(String::from).to_vec(),
        words: ["春", "纯", "唇", "淳", "醇"].map(String::from).to_vec(),
        ..crate::join::Page::sample()
    };
    let mut panel = bundle.compile_for(Some(&page), true)?;
    let map = panel.present(&page, 0.25)?;
    let (w, h) = (map.width, map.height);
    let mut pixels = vec![0; w * h * 4];
    if !Painter::cpu().draw(&mut panel, w, &mut pixels) {
        return Err("E_THUMBNAIL".into());
    }
    for pixel in pixels.chunks_exact_mut(4) {
        let a = pixel[3] as u32;
        if a > 0 && a < 255 {
            for channel in &mut pixel[..3] {
                *channel = ((*channel as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    let mut out = std::io::stdout().lock();
    out.write_all(&(w as u32).to_le_bytes())
        .and_then(|_| out.write_all(&(h as u32).to_le_bytes()))
        .and_then(|_| out.write_all(&pixels))
        .map_err(|e| e.to_string())
}
