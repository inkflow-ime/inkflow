//! One request per process. No logs, prompts or progress on the protocol streams.
use anyhow::{Result, ensure};
use inkflow_desktop::operations::{Failure, Issue, NAMES, Operations, policy, purpose};
use serde_json::{Value, json};
use std::io::Read;

fn run(operation: &mut String, stage: &mut &str) -> Result<Value> {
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
    *operation = name.clone();
    *stage = "decode";
    let request = match rest {
        ["--schema"] => return Operations::schema(&name),
        [] => json!({}),
        ["--input", "-"] => {
            let mut bytes = Vec::new();
            std::io::stdin().take(8_388_609).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 8_388_608, Failure("request_limit"));
            inkflow_desktop::operations::parse(&bytes)?
        }
        _ => {
            return Err(Issue::new(
                "invalid_request",
                "arguments",
                "Use --schema or pipe one JSON object to --input - .",
            )
            .into());
        }
    };
    *stage = match request["mode"].as_str() {
        Some("commit") => "commit",
        Some("preview") => "preview",
        None if policy(&name) == "preview_or_commit"
            || name == "project_package"
                && request["operation"]
                    .as_str()
                    .is_some_and(|o| o.ends_with("import")) =>
        {
            "preview"
        }
        _ => "execute",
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
    #[cfg(windows)]
    if let ["--verify-update",dir] = args.as_slice() {
        return inkflow_desktop::updates::verify_machine(std::path::Path::new(dir));
    }
    if args.as_slice() == ["--update-task"] {
        return inkflow_desktop::updates::tick(&Store::locate()?);
    }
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
        Some("--verify-update" | "--update-task" | "--language" | "--initialize" | "--preflight" | "--restore" | "selection")
    ) {
        if let Err(e) = internal() {
            eprintln!("{e}");
            std::process::exit(1)
        }
        return;
    }
    let mut operation = String::new();
    let mut stage = "arguments";
    match run(&mut operation, &mut stage) {
        Ok(data) => println!("{}", json!({"ok":true,"data":data})),
        Err(error) => {
            let mut problem = diagnostic(&operation, stage, &error);
            if let Some(index) = error.downcast_ref::<inkflow_desktop::operations::PluginIndex>() {
                let key = problem["field"].as_str().unwrap_or("$");
                problem["field"] = json!(if matches!(key, "$" | "source") {
                    index.to_string()
                } else {
                    format!("{index}.{key}")
                });
            }
            problem["operation"] = json!(if operation.is_empty() {
                "inkflow".to_owned()
            } else {
                operation.replacen('_', " ", 1).replace('_', "-")
            });
            problem["stage"] = json!(stage);
            eprintln!("{}", json!({"ok":false,"error":problem}));
            std::process::exit(1)
        }
    }
}

fn diagnostic(name: &str, stage: &str, error: &anyhow::Error) -> Value {
    if let Some(issue) = error.downcast_ref::<Issue>() {
        return issue.json();
    }
    if let Some(e) = error.downcast_ref::<inkflow_lexicon::compiler::Problem>() {
        return json!({"code":"invalid_lexicon_source","source":e.source,"line":e.line,"field":e.field,"next":"Correct this field and compile to a new path."});
    }
    if stage == "arguments" {
        return json!({"code":if name.is_empty() && error.downcast_ref::<Failure>().is_some_and(|f|f.0=="unsupported") {"unsupported"}else{"invalid_request"},"field":"command","next":"Choose a GROUP OPERATION pair from inkflow --help."});
    }
    if let Some(e) = error.downcast_ref::<serde_json::Error>() {
        return json!({"code":"invalid_request","field":if stage=="decode"{"$"}else{"document"},"line":e.line(),"column":e.column(),"next":"Use one valid UTF-8 JSON object without duplicate keys. Check the indicated position."});
    }
    // Public conflict records come from the routing validator. Never include raw stderr.
    if let Some(conflict) = error.chain().find_map(|e| {
        serde_json::from_str::<Value>(e.to_string().strip_prefix("binding_conflict ")?).ok()
    }) {
        return json!({"code":"binding_conflict","field":"shortcuts","conflict":conflict,"next":"Change one binding or make its scope disjoint. Check config resolve and preview again."});
    }
    if let Some(e) = error.downcast_ref::<Failure>() {
        return explain(name, e.0);
    }
    if let Some(e) = error.downcast_ref::<std::io::Error>() {
        let field = match name {
            "project_read" | "project_remove" | "project_select" => "id",
            "project_check" | "project_preview" => "path or id",
            "resource_import" | "voice_install" | "config_dictionary" | "project_package"
            | "lexicon_inspect" => "path",
            _ => "storage",
        };
        let next = match e.kind() {
            std::io::ErrorKind::NotFound => {
                "Verify the file or installed ID exists. Use project list for installed works."
            }
            std::io::ErrorKind::AlreadyExists => {
                "Choose a new output path. Existing files are not overwritten."
            }
            std::io::ErrorKind::PermissionDenied => {
                "Check file ownership and read/write permissions of the target directory."
            }
            _ => {
                "Check disk space, file type and access to the installation and profile directories."
            }
        };
        return json!({"code":"resource_error","field":field,"reason":format!("{:?}",e.kind()),"next":next});
    }
    for cause in error.chain() {
        let msg = cause.to_string();
        let token = msg.split_whitespace().next().unwrap_or("");
        let code = match token {
            "E_NAME" => {
                return Issue::new(
                    "invalid_name",
                    "ui.manifest.name",
                    "Provide a non-empty name up to 96 UTF-8 bytes.",
                )
                .json();
            }
            "E_ENTRY" => {
                return Issue::new(
                    "invalid_entry",
                    "ui.manifest.entry",
                    "Use a supported entry filename with non-empty source in files.",
                )
                .json();
            }
            "E_MODULE_NAME" | "E_FILE" | "无效源码文件" => return Issue::new(
                "invalid_files",
                "ui.files",
                "Use supported module filenames and source strings. Supply manifest separately.",
            )
            .json(),
            "E_MANIFEST" | "E_JSON" => {
                return Issue::new(
                    "invalid_manifest",
                    "ui.manifest",
                    "Check manifest JSON and its size.",
                )
                .json();
            }
            "select_one_scheme" => {
                return Issue::new(
                    "invalid_parameter_combination",
                    "id",
                    "Choose exactly one of id, path, scheme or preset.",
                )
                .json();
            }
            "select_text_or_events" => {
                return Issue::new(
                    "invalid_parameter_combination",
                    "text",
                    "Send either printable text or events.",
                )
                .json();
            }
            "invalid_events" | "invalid_character" => {
                return Issue::new(
                    "invalid_events",
                    "events",
                    "Use 1–256 events with a single printable character per string.",
                )
                .json();
            }
            "revision_conflict"
            | "方案已变化，请重新读取"
            | "主题已修改，请重新读取"
            | "主题版本已变化"
            | "已手动修改，未覆盖当前设置" => "conflict",
            "未知方案" | "个人方案不存在" | "插件未安装" | "未安装该方案" | "主题尚未发布" => {
                "missing_project"
            }
            "无效应用" | "无效应用标识" => "invalid_app",
            "请先切换当前方案" => "active_scheme",
            "主题有额外文件或本地修改" | "主题文件已删除" | "主题资源已变化" => {
                "local_edits"
            }
            "仅可更新个人主题" => "protected_theme",
            "请单独提交方案选项" | "请单独提交插件选项" => "exclusive_options",
            "请声明方案许可" => "missing_license",
            "未知快捷键" | "快捷键格式错误" => "invalid_key",
            "没有可撤销的 AI 修改" => "no_history",
            _ => match PUBLIC_CODES.iter().find(|&&v| v == token) {
                Some(v) => *v,
                None => continue,
            },
        };
        return explain(name, code);
    }
    explain(name, "validation_failed")
}

const PUBLIC_CODES: &[&str] = &[
    "invalid_kind",
    "weight_kind",
    "mixed_weight_scale",
    "derive",
    "source_limit",
    "expanded_size_limit",
    "entry_limit",
    "empty_index",
    "reading_limit",
    "group_limit",
    "too_many_homonyms",
    "mapping_limit",
    "run_limit",
    "license_limit",
    "output_exists",
    "derived_length",
    "ambiguous_source",
    "duplicate_source",
    "invalid_lexicon_metadata",
    "invalid_priority",
    "no_history",
    "missing_plugin",
    "missing_id",
    "invalid_app",
    "invalid_package",
    "invalid_object",
    "invalid_assets",
    "invalid_entry",
    "project_unavailable",
    "missing_capability",
    "invalid_import",
    "invalid_scheme",
    "invalid_preset",
    "invalid_ui",
    "invalid_context",
    "invalid_event",
    "not_subscribed",
    "execution_required",
    "tasks_required",
    "theme_in_use",
    "protected_theme",
    "scheme_bound",
    "scheme_pack_in_use",
    "missing_scheme",
    "invalid_socket",
    "duplicate_plugin",
    "batch_provider",
    "connection_limit",
    "invalid_settings",
    "invalid_source",
    "invalid_keys",
    "invalid_digest",
    "invalid_action",
    "invalid_options",
    "invalid_input",
    "invalid_operation",
    "invalid_profile",
    "invalid_pack",
    "missing_resource",
    "invalid_extension",
    "invalid_channel",
    "invalid_task",
    "invalid_binding",
    "invalid_window",
    "invalid_layout",
    "invalid_script",
    "invalid_license",
];

fn explain(name: &str, code: &str) -> Value {
    let (field, next) = match code {
        "invalid_scheme" => (
            "scheme",
            "Check the scheme ID, base and required components with project sdk and project check.",
        ),
        "invalid_license" => (
            "license",
            "Provide a non-empty license in the source manifest.",
        ),
        "invalid_preset" => (
            "preset",
            "Supply api=1, id, license and only supported preset components.",
        ),
        "invalid_profile" => ("profile", "Supply a complete profile from config export."),
        "invalid_script" => (
            "files",
            "Check the script syntax, entry module and SDK exports.",
        ),
        "invalid_assets" => (
            "assets",
            "Check declared asset names, formats and content digests.",
        ),
        "invalid_digest" => (
            "sha256",
            "Use a SHA-256 digest of 64 lowercase hexadecimal digits.",
        ),
        "invalid_action" => (
            "actions",
            "Check action names, trigger types and required permissions in project sdk.",
        ),
        "invalid_extension" => (
            "extension",
            "Validate the extension actions and modes with project sdk.",
        ),
        "invalid_options" => (
            "options",
            "Use the option names, types and limits declared by the source.",
        ),
        "invalid_input" => (
            "input",
            "Check input rules and declared permissions in project sdk.",
        ),
        "invalid_layout" => (
            "layout",
            "Check mapping keys and readings against the selected scheme base.",
        ),
        "connection_limit" => (
            "headers",
            "Reduce the total size of stored credentials below 1 MiB.",
        ),
        "request_limit" if name == "resource_fetch" => ("size", "Use a resource of at most 1 GiB."),
        "preview_required" => (
            "preview_id",
            "Preview first, then submit the unchanged request with mode=commit and the returned preview_id.",
        ),
        "busy" => (
            "runtime",
            "Wait for the active operation to finish, then read current state and preview again.",
        ),
        "conflict" if name == "project_priority" => (
            "revision",
            "Use data.revision from project order, then preview again.",
        ),
        "conflict" if name == "config_apply" => (
            "revision",
            "Use the scope revision from preview, or the corresponding plugin or scheme catalog revision for options.",
        ),
        "conflict" => (
            "revision",
            "Read current state before retrying. Use project read for a theme, project list for scheme or plugin catalogs. Preview again.",
        ),
        "invalid_settings" => (
            "settings",
            "Preserve the profile and check the settings schema with config describe.",
        ),
        "exclusive_options" => (
            "plugin or scheme",
            "Submit options for one plugin or one scheme separately from other config groups.",
        ),
        "invalid_key" | "invalid_keys" | "unknown_action" => (
            "shortcuts",
            "Use config describe and config resolve to check action, key syntax and scope.",
        ),
        "invalid_app" => (
            "application",
            "Use a lowercase application ID without a path or .exe suffix.",
        ),
        "invalid_priority" => (
            "priority",
            "Use -1000 through 1000 and an installed plugin with input rules. Check project order.",
        ),
        "local_edits" => (
            "id",
            "Export edited sources and resolve local changes before replacement or removal.",
        ),
        "active_scheme" | "protected_theme" => (
            "id",
            "Only personal inactive works can be removed. Choose another active work with project select first. Built-in themes cannot be overwritten.",
        ),
        "scheme_bound" | "theme_in_use" => (
            "id",
            "Remove application bindings with project bind before removal.",
        ),
        "scheme_pack_in_use" => (
            "id",
            "Detach dictionaries referencing this scheme before removal.",
        ),
        "missing_plugin"
        | "missing_project"
        | "missing_id"
        | "missing_scheme"
        | "project_unavailable" => (
            "id",
            "Choose an installed ID from project list. Inspect availability with project read.",
        ),
        "missing_license" => ("scheme.license", "Supply the license of the scheme source."),
        "voice_required" => (
            "plugins",
            "Install a trusted voice package before enabling capture. Check runtime status.",
        ),
        "voice_in_use" | "voice_busy" => (
            "voice",
            "Stop capture and disable all plugins using voice, including application bindings, before removal.",
        ),
        "native_trust_required" => (
            "trust_native",
            "Verify the publisher and checksum independently. Only then authorize native code and preview again.",
        ),
        "administrator_required" => (
            "installation",
            "Use an administrator for this system installation.",
        ),
        "voice_incompatible_or_damaged" | "unmanaged_component_file" | "unsafe_component_path" => (
            "path",
            "Check runtime status and restore a trusted compatible package without symlinks or unmanaged files.",
        ),
        "resource_integrity" | "invalid_resource" | "invalid_object" | "resource_error" => (
            "resource",
            "Compare the declared size and SHA-256 with the trusted file. Check resource verify and permissions.",
        ),
        "missing_external_resource"
        | "missing_resource"
        | "missing_lexicon_resource"
        | "missing_embedded_resource" => (
            "resources",
            "Inspect the package and supply each declared object with resource import or rebuild with embedded objects.",
        ),
        "in_use" | "unmanaged_resource" => (
            "sha256",
            "Run resource inspect and detach all references. Remove only registered imports.",
        ),
        "update_preserves_activation" => (
            "activate",
            "Omit activate when updating. Change activation separately with project select.",
        ),
        "update_target_required" | "unknown_origin" | "id_conflict" => (
            "update",
            "Check project list origins. Specify the matching installed ID, release and revision for an update.",
        ),
        "invalid_origin" | "source_conflict" | "release_conflict" => (
            "release",
            "Check publisher, upstream ID, version, tag and digest against the installed origin.",
        ),
        "incompatible_options" => (
            "values",
            "Reset incompatible scheme options before updating.",
        ),
        "incompatible_learning" => (
            "ids",
            "Select compatible learning domains from project list.",
        ),
        "missing_layout_or_table" => (
            "scheme",
            "Check layout, dictionary version and required tables with project check.",
        ),
        "stale_suggestion" => (
            "receipt",
            "Read the current draft and request a fresh suggestion before deciding.",
        ),
        "no_history" => (
            "history",
            "Use history list. There is no managed change to undo.",
        ),
        "request_limit" => (
            "$",
            "Reduce the request size. CLI JSON input is limited to 8 MiB.",
        ),
        "unsupported" => (
            "capability",
            "Check runtime status and config describe for supported actions on this frontend.",
        ),
        "invalid_package" => (
            "path",
            "Check the archive type, limits and manifest using the matching inspect operation.",
        ),
        "invalid_entry" => (
            "entry",
            "Check that entry exists in files, imports resolve and the module has a default export.",
        ),
        "invalid_event" | "not_subscribed" => (
            "event",
            "Use one subscribed plugin with execute=true, without text, events or a scheme.",
        ),
        "execution_required" | "tasks_required" => (
            "tasks",
            "Remove execution flags for static checks. Tasks require explicit execution permission.",
        ),
        "invalid_context" => (
            "before_cursor",
            "Use synthetic context of at most 1024 UTF-8 bytes without NUL.",
        ),
        "batch_provider" | "invalid_import" => (
            "plugins",
            "Check imports and place batch providers before consumers.",
        ),
        _ => match name {
            "project_apply" | "project_check" => (
                "source",
                "Check each source with project check and its project sdk guide. Verify entry, options, permissions and dependencies.",
            ),
            "project_sdk" => (
                "part",
                "Request the overview for this kind and choose a listed part.",
            ),
            "project_package" => (
                "operation",
                "Use the matching package type and operation. Check path, release and object declarations.",
            ),
            "project_preview" | "project_launch" => (
                "ui",
                "Run project check on the UI and check the Rune panel and platform permissions.",
            ),
            "config_apply" | "config_import" | "config_read" | "config_dictionary" => (
                "config",
                "Check the group, types and frontend limits with config describe. Submit options separately.",
            ),
            "input_simulate" => (
                "input",
                "Choose one source and one of text or events. Check input simulate --schema.",
            ),
            "history_undo" => (
                "history",
                "Check history list and current versions. Resolve intervening edits before undo.",
            ),
            _ if name.starts_with("lexicon_") => (
                "source",
                "Check lexicon metadata, input limits and output path in the scheme SDK.",
            ),
            _ if name.starts_with("connection_") => (
                "service",
                "Check plugin and service with connection describe. Supply secrets only at commit.",
            ),
            _ if name.starts_with("draft_") => (
                "draft",
                "Reopen the draft and check its revision and UTF-8 range.",
            ),
            _ if name.starts_with("runtime_") => (
                "runtime",
                "Check runtime status and the active desktop session before retrying.",
            ),
            _ if name.starts_with("resource_") => (
                "sha256",
                "Check the object digest, size and location with resource list and resource verify.",
            ),
            _ => (
                "$",
                "Inspect the operation schema and current state before retrying. Do not repeat a write until its effect is known.",
            ),
        },
    };
    json!({"code":code,"field":field,"next":next})
}
