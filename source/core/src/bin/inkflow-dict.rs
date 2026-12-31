//! User-initiated dictionary operations. JSON travels over stdin, never argv.
use inkflow_core::{config::Runtime, session::Session};
use serde_json::{Value, json};
use std::{
    io::{self, Read},
    path::PathBuf,
};

fn scope_test(session: &mut Session, sample: &str, req: &Value) -> Result<Value, String> {
    if sample.is_empty() || sample.len() > 256 || sample.chars().any(char::is_control) {
        return Err("无效试打样例".into());
    }
    let mut results = Vec::new();
    let apps = req["applications"].as_array().ok_or("缺少应用标识")?;
    let mut check = |app: &str, private: bool| -> Result<(), String> {
        session.focus(app);
        session.set_private(private);
        for c in sample.chars() {
            let key = if c.is_ascii() {
                c as u32
            } else {
                0x1000000 | c as u32
            };
            session.input(key, 0, 0, 0).map_err(|_| "模拟输入失败")?;
        }
        let has = |word: &str| session.page.words.iter().any(|s| s == word);
        let before = has("范围测试甲");
        let after = has("范围测试乙");
        let control = has("范围测试丙") != private;
        let first = session.page.words.first().cloned();
        let result = session.input(32, 0, 0, 0).map_err(|_| "模拟提交失败")?;
        results.push(
            json!({"application":app,"private":private,"before":before,"after":after,
            "global_control_ok":control,"commit_ok":result.commit==first && (private||first.is_some())}),
        );
        Ok(())
    };
    for app in apps.iter().take(16) {
        check(app.as_str().ok_or("无效的应用标识")?, false)?;
    }
    check("", false)?;
    check(apps.first().and_then(Value::as_str).unwrap_or(""), true)?;
    Ok(Value::Array(results))
}

fn run() -> Result<Value, String> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let resources = args.next().ok_or("缺少词库资源")?;
    let profile = args
        .next()
        .filter(|p| p.is_absolute())
        .ok_or("个人词库路径无效")?;
    let req: Value = serde_json::from_reader(io::stdin().lock().take(8 * 1024 * 1024))
        .map_err(|_| "词库请求格式错误")?;
    if req["action"] == "scheme_trial" {
        let rt = Runtime::trial(
            resources,
            profile,
            req["input"].as_str().ok_or("缺少试打配置")?,
            req["tasks"] == true,
        )
        .map_err(|_| "无效试打配置")?;
        use inkflow_project_data::schemes::{effective_values, positions};
        let options = rt.options().map_err(|_| "无效试打配置")?;
        let item = inkflow_project_data::schemes::CATALOG
            .profiles
            .get(&options.scheme)
            .unwrap_or(&options.routes["items"][&options.scheme]);
        let values = effective_values(
            item,
            &options.routes["bindings"][req["application"].as_str().unwrap_or_default()]["values"],
        )
        .map_err(|_| "无效试打参数")?;
        let mut session = Session::new(std::rc::Rc::new(rt));
        session.focus(req["application"].as_str().unwrap_or_default());
        session.set_private(req["private"] == true);
        let mut steps = vec![];
        let events = req["events"]
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 256)
            .ok_or("invalid_events")?;
        let mut bytes = 0;
        for event in events {
            let flags = event["flags"].as_u64().unwrap_or(0) as u32;
            let mut row = event["select"].as_u64().unwrap_or(0) as u32;
            let mut route = Value::Null;
            let mut token = session.page.token;
            let (key, flags) = if let Some(code) = event["code"].as_str() {
                let (stamp, choices) = session.trial_choices(code).map_err(|_| "invalid_routes")?;
                let p = &session.page;
                let state = p.composing as u32
                    | ((!p.words.is_empty() as u32) << 1)
                    | (((p.tool != 0) as u32) << 2)
                    | ((p.url as u32) << 3);
                let (mut key, trace) = inkflow_engine::routing::explain(
                    &choices,
                    state,
                    event["plain"].as_u64().unwrap_or(0) as u32,
                    p.continuation(),
                );
                route = trace;
                route["chord"] = event["chord"].clone();
                if key == 0 {
                    key = event["fallback"].as_u64().unwrap_or(0) as u32;
                }
                if (512..=1535).contains(&key) && !p.composing {
                    token = stamp
                }
                if matches!(key, 0xfffa | 0xfff9) {
                    row = if key == 0xfffa { 1 } else { 2 };
                    key = if (row as usize) < p.words.len() {
                        270
                    } else {
                        0
                    };
                }
                if matches!(key, 279 | 280) {
                    row = p.selected;
                }
                if key >= 0xfff8 || key == 272 {
                    route["platform_only"] = json!(true);
                    key = 0;
                }
                (key, flags)
            } else if let Some(n) = event["position"].as_u64() {
                let (n, c) = positions()
                    .find(|(id, _)| u64::from(*id) == n)
                    .ok_or("invalid_position")?;
                (c as u32, flags | (u32::from(n) << 16))
            } else if event.get("select").is_some() {
                (270, flags)
            } else if let Some(s) = event.as_str() {
                let c = s
                    .chars()
                    .next()
                    .filter(|_| s.chars().count() == 1)
                    .ok_or("invalid_character")?;
                (c as u32 | if c.is_ascii() { 0 } else { 0x1000000 }, flags)
            } else {
                (event["key"].as_u64().ok_or("missing_key")? as u32, flags)
            };
            let result = if key == 0 {
                Default::default()
            } else {
                session
                    .live_input(
                        key,
                        flags,
                        token,
                        row,
                        req["before"].as_str().unwrap_or_default(),
                    )
                    .map_err(|e| format!("event_failed {e}"))?
            };
            let receipt = session.receipt_id();
            if receipt != 0 {
                if event["delivery"] == "failed" {
                    session.failed_delivery(receipt, "failed");
                } else {
                    session.acknowledge(receipt);
                }
            }
            let pending = session.page.pending;
            let initial = session.page.words.clone();
            let began = std::time::Instant::now();
            while session.page.pending && began.elapsed().as_millis() < 900 {
                std::thread::sleep(std::time::Duration::from_millis(4));
                session
                    .input(297, 0, session.page.token, 0)
                    .map_err(|_| "poll_failed")?;
            }
            let p = &session.page;
            let mut step = json!({"handled":result.handled,"commit":result.commit,"raw":p.raw,"display":p.display,"status":p.status(),"selected":p.selected,"page":p.token,"offset":p.offset,"composing":p.composing,"candidates":p.words.iter().enumerate().map(|(id,text)|json!({"id":id,"text":text})).collect::<Vec<_>>()});
            if !route.is_null() {
                step["route"] = route;
            }
            step["has_next"] = json!(p.has_next);
            step["caret"] = json!(p.caret);
            step["delivery"] = if result.commit.is_none() {
                Value::Null
            } else if event["delivery"] == "failed" {
                json!("failed")
            } else {
                json!("success")
            };
            if pending {
                step["tasks"] =
                    json!({"before":initial,"changed":initial!=p.words,"timeout":p.pending});
            }
            if req["trace"] == true {
                if let Some(alignment) = session.trial_alignment() {
                    step["alignment"] = alignment;
                }
                step["details"] = p.details.clone();
                step["annotations"] = json!(p.annotations);
            }
            bytes += step.to_string().len();
            if bytes > 4_000_000 {
                return Err("output_limit".into());
            }
            steps.push(step);
        }
        return Ok(
            json!({"steps":steps,"values":values,"coverage":"synthetic_session","external_tasks":req["tasks"]}),
        );
    }
    let rt = Runtime::new(resources, profile, None).map_err(|_| "无法准备试打词库")?;
    let options = rt.options().map_err(|_| "词库范围配置无效")?;
    if req["action"] != "scope_test" || !options.scopes.is_empty() {
        return Err("无效试打请求".into());
    }
    let sample = req["sample"].as_str().ok_or("缺少试打编码")?;
    let mut session = Session::new(std::rc::Rc::new(rt));
    scope_test(&mut session, &sample, &req)
}
fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--scheme-worker")) {
        if inkflow_engine::module::worker().is_err() {
            std::process::exit(1);
        }
        return;
    }
    match run() {
        Ok(v) => println!("{v}"),
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(1)
        }
    }
}
