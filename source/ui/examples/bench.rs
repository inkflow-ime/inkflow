// Theme frame-cost benchmark. Runs off the input path against any theme root.
// usage: bench <root> <cpu|gpu> <frames> [theme ids...]
use inkflow_panel::{join::Page, surface::Painter, theme::Bundle};
use std::{path::Path, time::Instant};

fn pct(v: &mut Vec<f64>, p: usize) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[(v.len() * p + 99) / 100 - 1]
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let root = Path::new(&args[1]);
    let cpu = args[2] == "cpu";
    let frames: usize = args[3].parse().unwrap();
    let ids: Vec<String> = if args.len() > 4 { args[4..].to_vec() } else {
        ["workshop", "mountains", "moth"].iter().map(|s| s.to_string()).collect()
    };
    let words = ["输入法", "输入法软件", "输入法论坛", "输入法匠", "输入"];
    for id in &ids {
        let bundle = match Bundle::load(root, id) { Ok(b) => b, Err(e) => { println!("{id} LOAD_ERR {e}"); continue } };
        let mut panel = match bundle.compile_for(None, cpu) { Ok(p) => p, Err(e) => { println!("{id} COMPILE_ERR {e}"); continue } };
        let mut painter = if cpu { Painter::cpu() } else {
            match Painter::try_gpu() { Ok(p) => p, Err(e) => { println!("{id} GPU_ERR {e}"); continue } }
        };
        let mut dst = vec![0u8; panel.cfg.width * panel.cfg.height * 4];
        let mut script = Vec::new();
        let mut paint = Vec::new();
        let mut width = 0usize;
        for f in 0..(frames + 30) {
            let n = 1 + f % 5;
            let mut page = Page::sample();
            page.words = words[..n].iter().map(|s| s.to_string()).collect();
            page.selected = f % n;
            page.seq = f as u32;
            let t = if cpu { 0. } else { f as f64 / 10. };
            let t0 = Instant::now();
            let map = match panel.present(&page, t) { Ok(m) => m, Err(e) => { println!("{id} PRESENT_ERR {e}"); break } };
            let t1 = Instant::now();
            let ok = painter.draw(&mut panel, map.width, &mut dst[..map.width * map.height * 4]);
            let t2 = Instant::now();
            if !ok { println!("{id} PAINT_ERR"); break }
            width = map.width;
            if f >= 30 {
                script.push((t1 - t0).as_secs_f64() * 1000.);
                paint.push((t2 - t1).as_secs_f64() * 1000.);
            }
        }
        if script.len() < frames { continue }
        println!("{id} mode={} fps={} n={} width={} script_p50={:.3} script_p95={:.3} script_max={:.3} paint_p50={:.3} paint_p95={:.3} paint_max={:.3}",
            if cpu { "cpu" } else { "gpu" }, panel.cfg.fps, script.len(), width,
            pct(&mut script, 50), pct(&mut script, 95), *script.last().unwrap(),
            pct(&mut paint, 50), pct(&mut paint, 95), *paint.last().unwrap());
    }
}
