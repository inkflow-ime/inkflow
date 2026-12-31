//! Publication and activation compile the same in-memory module graph.
pub mod catalog;
pub mod diagnostics;
#[path = "../project.rs"]
pub mod project;
pub use inkflow_services::{connections, native, socket};
use psychoscript::{Limits, LiveSession, Root, Runtime};
use psychoscript_std::modules::{MemoryLoader, Modules};
pub use psychoscript_std::zip;
use serde_json::Value;

pub fn check(p: &Value) -> Result<(), String> {
    assemble(p, false).map(|_| ())
}
pub fn prepare(p: &Value) -> Result<(LiveSession, Root), String> {
    assemble(p, true)?.ok_or("missing_entry".into())
}
fn assemble(p: &Value, execute: bool) -> Result<Option<(LiveSession, Root)>, String> {
    let entry = p["entry"].as_str().ok_or("缺少入口文件")?;
    let files = p["files"].as_object().ok_or("缺少脚本文件")?;
    if !files.contains_key(entry) {
        return Err("入口文件不存在".into());
    }
    let loader = MemoryLoader::new();
    for (path, text) in files {
        if !project::valid_path(path) || !(path.ends_with(".js") || path.ends_with(".ts")) {
            return Err(format!("无效模块路径 {path}"));
        }
        let code = text.as_str().ok_or("模块应为文本")?;
        if path.ends_with(".ts") {
            loader.insert_ts(path, code)
        } else {
            loader.insert_source(path, code)
        }
    }
    let limits = Limits {
        timeout_ms: Some(100),
        max_steps: Some(2_000_000),
        max_heap_bytes: Some(16 << 20),
        ..Default::default()
    };
    let modules = Modules::new(loader).with_limits(limits);
    let dispatch = format!(
        "import handle from './{entry}'\nif (typeof handle !== 'function') throw new Error('entry must export a function');\nexport default raw => JSON.stringify(handle(JSON.parse(raw)) ?? {{}})"
    );
    let compiled = modules
        .prepare_module(&dispatch, "__inkflow__.ts", true)
        .map_err(|e| e.to_string())?;
    if !execute {
        return Ok(None);
    }
    let rt = Runtime::make().limits(limits).extension(modules);
    let mut vm = rt
        .live_session("undefined;", &Default::default())
        .map_err(|_| "runtime")?;
    let root = vm
        .enter(|ctx| {
            let exports = ctx.eval_compiled(&compiled).ok()?;
            let f = ctx.get(exports, "default").ok()?;
            ctx.root(f)
        })
        .map_err(|_| "entry_timeout")?
        .ok_or_else(|| format!("invalid_entry {entry} 请核对模块导入和默认导出"))?;
    Ok(Some((vm, root)))
}
