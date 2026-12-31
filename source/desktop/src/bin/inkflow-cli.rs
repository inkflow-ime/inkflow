//! One request per process. No logs, prompts or progress on the protocol streams.
use anyhow::{Result, ensure};
use inkflow_desktop::operations::{Failure, NAMES, Operations, policy, purpose};
use serde_json::{Value, json};
use std::io::Read;

fn run() -> Result<Value> {
    let args = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| Failure("invalid_request")))
        .collect::<Result<Vec<_>, _>>()?;
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    if args == ["--version"] {
        return Ok(json!({"version":env!("CARGO_PKG_VERSION"),"api":1}));
    }
    if args == ["--help"] {
        return Ok(
            json!({"api":1,"version":env!("CARGO_PKG_VERSION"),"usage":"inkflow GROUP OPERATION [--input - | --schema]","input":"one UTF-8 JSON object, at most 8 MiB","commands":NAMES.iter().map(|&name|json!({"name":name.replacen('_'," ",1).replace('_',"-"),"effect":policy(name),"summary":purpose(name)})).collect::<Vec<_>>() }),
        );
    }
    let [group, action, rest @ ..] = args.as_slice() else {
        return Err(Failure("invalid_request").into());
    };
    ensure!(
        !group.contains('_') && !action.contains('_'),
        Failure("invalid_request")
    );
    let name = format!("{}_{}", group, action.replace('-', "_"));
    ensure!(NAMES.contains(&name.as_str()), Failure("unsupported"));
    let request = match rest {
        ["--schema"] => return Operations::schema(&name),
        [] => json!({}),
        ["--input", "-"] => {
            let mut bytes = Vec::new();
            std::io::stdin().take(8_388_609).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 8_388_608, Failure("request_limit"));
            inkflow_desktop::operations::parse(&bytes)?
        }
        _ => return Err(Failure("invalid_request").into()),
    };
    Operations::invoke(&name, request)
}
fn internal() -> Result<()> {
    use anyhow::bail;
    use inkflow_desktop::{
        Store,
        locale::{select, tr},
        themes,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    if args.as_slice() == ["--language"] {
        println!("{}", inkflow_desktop::locale::resolve("auto"));
        return Ok(());
    }
    if args.as_slice() == ["--preflight"] {
        println!("{}", Store::locate()?.preflight()?);
        return Ok(());
    }
    #[cfg(windows)]
    if args.as_slice() == ["--initialize"] {
        return Store::locate()?.initialize();
    }
    let store = Store::open()?;
    select(
        store.prefs()?["settings"]["ui_language"]
            .as_str()
            .unwrap_or("auto"),
    );
    ensure!(store.installed(), "{}", tr("请先安装 InkFlow"));
    match args.as_slice() {
        ["--restore"] => {
            store.initialize()?;
            if let Some(key) = store.selection()?.as_deref()
                && themes::id(key)
                && store.files(key).is_ok()
            {
                store.switch_theme(Some(key), None, false, false)?;
            }
        }
        ["selection"] => println!("{}", store.selection_proposal()?),
        _ => bail!("invalid_internal_request"),
    }
    Ok(())
}

fn main() {
    if matches!(
        std::env::args_os()
            .nth(1)
            .and_then(|a| a.into_string().ok())
            .as_deref(),
        Some("--language" | "--initialize" | "--preflight" | "--restore" | "selection")
    ) {
        if let Err(e) = internal() {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return;
    }
    match run() {
        Ok(data) => println!("{}", json!({"ok":true,"data":data})),
        Err(error) => {
            if let Some(e) = error.downcast_ref::<inkflow_lexicon::compiler::Problem>() {
                eprintln!(
                    "{}",
                    json!({"ok":false,"error":{"code":"invalid_lexicon_source","source":e.source,"line":e.line,"field":e.field,"next":"Correct this field and compile to a new path."}})
                );
                std::process::exit(1);
            }
            if let Some(reason) = error.chain().map(|e| e.to_string()).find(|s| {
                matches!(
                    s.as_str(),
                    "invalid_kind"
                        | "weight_kind"
                        | "mixed_weight_scale"
                        | "derive"
                        | "source_limit"
                        | "expanded_size_limit"
                        | "entry_limit"
                        | "empty_index"
                        | "reading_limit"
                        | "group_limit"
                        | "too_many_homonyms"
                        | "mapping_limit"
                        | "run_limit"
                        | "license_limit"
                        | "output_exists"
                        | "derived_length"
                        | "ambiguous_source"
                        | "duplicate_source"
                        | "invalid_lexicon_metadata"
                )
            }) {
                eprintln!(
                    "{}",
                    json!({"ok":false,"error":{"code":reason,"next":"Check the lexicon source, limits and output path in the scheme SDK."}})
                );
                std::process::exit(1);
            }
            let conflict = error.chain().find_map(|e| {
                let text = e.to_string();
                serde_json::from_str::<Value>(text.strip_prefix("binding_conflict ")?).ok()
            });
            let code = if conflict.is_some() {
                "binding_conflict"
            } else if let Some(e) = error.downcast_ref::<Failure>() {
                e.0
            } else if error.is::<serde_json::Error>() {
                "invalid_request"
            } else if error.is::<std::io::Error>() {
                "resource_error"
            } else {
                "operation_failed"
            };
            eprintln!(
                "{}",
                json!({"ok":false,"error":{"code":code,"conflict":conflict,"next":match code{
                    "binding_conflict"=>"Change a binding or make the scopes disjoint, then preview again.",
                    "invalid_key"=>"Check config describe routing and the action scope.",
                    "preview_required"=>"Repeat with mode=preview, then submit the unchanged request with mode=commit and preview_id.",
                    "conflict"=>"Read current revisions and preview again.",
                    "invalid_settings"=>"The installed profile is invalid or uses a different schema. Preserve the original and export with its matching version.",
                    "resource_error"=>"Check installation, paths and resource integrity.",
                    _=>"Inspect --schema and runtime status."
                }}})
            );
            std::process::exit(1)
        }
    }
}
