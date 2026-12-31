//! Independent InkFlow session worker. No access to the editor or learning store.
use chinese_ime_lm::{Reranker, SentenceModel};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::sync::Arc;

fn rank(model: &mut Reranker, params: &Value) -> Option<Value> {
    let items = params["items"].as_array()?;
    let penalty = params["penalty"].as_f64()?;
    let length = params["raw"].as_str()?.len() as u64;
    if !(0.0..=10.0).contains(&penalty) || length == 0 {
        return None;
    }
    // Preserve the slots of incomplete candidates, including a partial first choice.
    let mut ids = Vec::new();
    let mut slots = Vec::new();
    let mut texts = Vec::new();
    for (slot, item) in items.iter().take(32).enumerate() {
        ids.push(item["id"].as_u64()?);
        let text = item["text"].as_str()?;
        if item["end"] == length
            && !text.is_empty()
            && text.chars().count() <= model.model().context_length()
        {
            slots.push(slot);
            texts.push(text);
        }
    }
    if texts.len() < 2 {
        return Some(json!([]));
    }
    let scores = model.log_probabilities(params["context"].as_str().unwrap_or(""), &texts);
    if scores.len() != slots.len() || scores.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut sorted: Vec<_> = scores
        .iter()
        .enumerate()
        .map(|(i, s)| (ids[slots[i]], f64::from(*s) - penalty * i as f64))
        .collect();
    sorted.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (slot, (id, _)) in slots.into_iter().zip(sorted) {
        ids[slot] = id;
    }
    Some(json!(ids))
}

fn main() -> io::Result<()> {
    let path = std::env::current_exe()?.with_file_name("model.safetensors");
    let model = SentenceModel::load(&std::fs::read(path)?)
        .map_err(|_| io::Error::other("invalid model"))?;
    let mut model = Reranker::new(Arc::new(model));
    let mut out = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let req: Value = serde_json::from_str(&line?).map_err(|_| io::ErrorKind::InvalidData)?;
        if req["bytes"].as_u64().unwrap_or(0) != 0 {
            break;
        }
        let params = &req["params"];
        let result = match req["method"].as_str() {
            Some("initialize") if params["protocol"] == 1 => Some(json!({"protocol":1})),
            Some("rank") => rank(&mut model, params),
            _ => None,
        };
        let mut reply = json!({"jsonrpc":"2.0","id":req["id"]});
        match result {
            Some(v) => reply["result"] = v,
            None => reply["error"] = json!({"code":-32602,"message":"invalid request"}),
        }
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}
