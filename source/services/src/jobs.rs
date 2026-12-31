use serde_json::{Value as V, json};
pub fn jobs(p: &V) -> Option<V> {
    let mut scripts = json!({});
    for (k, file) in p["jobs"].as_object().into_iter().flatten() {
        let code = p["files"][file.as_str()?].as_str()?;
        scripts[k] = if p["workers"].is_object() {
            json!(format!("{}\n{code}", include_str!("native.js")))
        } else {
            json!(code)
        };
    }
    Some(
        json!({"owner":p["id"],"install":p["$object"]["install"],"workers":p["workers"],"resources":p["resources"],"services":p.get("services").cloned().unwrap_or(json!({})),"scripts":scripts}),
    )
}
