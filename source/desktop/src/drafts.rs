//! Editors authorize the UTF-8 range, context and services per request.
//! Accept only a preview tied to the same target and publication.
use super::*;
use inkflow_project_data::{digest_json, pipeline, snapshot, valid_id};
use psychoscript::{HostValue, Limits, Runtime};
use std::io::Read;

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Workflow {
    providers: Vec<String>,
    jobs: Vec<String>,
    before: String,
    after: String,
    materials: std::collections::BTreeMap<String, String>,
    event: String,
    independent: bool,
}

impl Workflow {
    fn parse(request: &V) -> Result<Self> {
        let w: Self = serde_json::from_value(
            request
                .get("workflow")
                .cloned()
                .unwrap_or_else(|| json!({})),
        )?;
        ensure!(
            matches!(w.event.as_str(), "" | "manual" | "before_save" | "change")
                && w.providers.len() <= 64
                && w.providers.iter().all(|p| valid_id(p))
                && w.providers
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == w.providers.len()
                && w.jobs.iter().all(|p| w.providers.contains(p))
                && w.materials.keys().all(|p| w.providers.contains(p))
                && w.materials.values().map(String::len).sum::<usize>() <= 65536
                && w.before.len() + w.after.len() <= 65536
                && !w.before.contains('\0')
                && !w.after.contains('\0')
                && (!w.providers.is_empty()
                    || (w.jobs.is_empty()
                        && w.materials.is_empty()
                        && !w.independent
                        && matches!(w.event.as_str(), "" | "manual"))),
            "invalid_workflow"
        );
        Ok(w)
    }
}

struct Proposal {
    publication: String,
    after: String,
    providers: Vec<String>,
    notes: Vec<V>,
    skipped: Vec<String>,
    alternatives: Vec<V>,
}

// A fresh interpreter per contribution. No HTTP, native worker, editor, resource
// or filesystem bindings. The script gets just the current, authorized fragment.
fn writer(code: &str, text: &str, context: &V) -> Option<V> {
    let context = context.to_string();
    let input = text.to_owned();
    let output = Runtime::make()
        .limits(Limits {
            timeout_ms: Some(250),
            max_steps: Some(1_000_000),
            max_output_bytes: Some(65536),
            max_result_bytes: Some(131072),
            max_heap_bytes: Some(8 << 20),
            ..Default::default()
        })
        .globals(move |_| {
            vec![
                ("input", HostValue::from(input.clone())),
                ("context", HostValue::from(context.clone())),
            ]
        })
        .execute(code)
        .json()
        .ok()?;
    validate_output(output)
}
fn validate_output(output: V) -> Option<V> {
    let obj = output.as_object()?;
    if obj.is_empty()
        || obj
            .keys()
            .any(|k| !matches!(k.as_str(), "text" | "note" | "reject" | "alternatives"))
        || obj.get("alternatives").is_some_and(|v| {
            !v.as_array().is_some_and(|a| {
                a.len() <= 7
                    && a.iter().all(|item| {
                        item.as_str()
                            .is_some_and(|s| s.len() <= 65536 && !s.contains('\0'))
                    })
            })
        })
        || obj.get("reject").is_some_and(|v| !v.is_boolean())
        || ["note", "text"].iter().any(|key| {
            obj.get(*key).is_some_and(|v| {
                !v.as_str().is_some_and(|s| {
                    s.len() <= if *key == "note" { 2048 } else { 65536 } && !s.contains('\0')
                })
            })
        })
    {
        return None;
    }
    Some(output)
}

impl Store {
    fn document_edit(
        &self,
        guard: &mut File,
        app: &str,
        span: &str,
        choice: usize,
        instruction: &str,
        workflow: &Workflow,
    ) -> Result<Proposal> {
        ensure!(
            instruction.len() <= 4096 && !instruction.contains('\0'),
            "invalid_instruction"
        );
        let published = || {
            snapshot(&self.home, None)
                .map_err(anyhow::Error::msg)?
                .context("missing_publication")
        };
        let (publication, _, body) = published()?;
        let map: V = serde_json::from_str(
            body.lines()
                .find_map(|l| l.strip_prefix("pipeline="))
                .context("no_rules")?,
        )?;
        let empty = json!({});
        let rules = pipeline::compile(map.get(app).or_else(|| map.get("")).unwrap_or(&empty))
            .map_err(anyhow::Error::msg)?;
        let mut plan = Proposal {
            publication,
            after: span.into(),
            providers: vec![],
            notes: vec![],
            skipped: vec![],
            alternatives: vec![],
        };
        for r in rules.iter().filter(|r| {
            matches!(
                r.action.as_str(),
                "document" | "reject_document" | "writer" | "writer_job"
            ) && r.scope.get("modes").is_some()
        }) {
            if (workflow.providers.is_empty() || workflow.providers.contains(&r.owner))
                && !plan.skipped.contains(&r.owner)
            {
                plan.skipped.push(r.owner.clone());
                plan.notes
                    .push(json!({"provider":r.owner,"note":"缺少实时输入模式"}));
            }
        }
        let rules = inkflow_project_data::extension::filter(&rules, &V::Null);
        let mut steps: Vec<_> = rules
            .iter()
            .filter(|r| {
                matches!(
                    r.action.as_str(),
                    "reject_document" | "document" | "writer" | "writer_job"
                )
            })
            .collect();
        if !workflow.providers.is_empty() {
            for id in &workflow.providers {
                ensure!(
                    plan.skipped.contains(id) || steps.iter().any(|r| &r.owner == id),
                    "unavailable_writer {id}"
                );
            }
            steps.retain(|r| workflow.providers.contains(&r.owner));
            steps.sort_by_key(|r| workflow.providers.iter().position(|id| id == &r.owner));
        }
        ensure!(
            !workflow.independent || workflow.providers.len() <= 7,
            "too_many_writers"
        );
        let mut previous = None;
        let mut candidates = Vec::new();
        for r in steps {
            if workflow.independent && previous != Some(&r.owner) {
                if let Some(owner) = previous {
                    candidates.push((owner, plan.after.clone()));
                }
                plan.after = span.to_owned();
                previous = Some(&r.owner);
            }
            let text = &plan.after;
            if !r.condition.matches(pipeline::Fields {
                text,
                ..Default::default()
            }) {
                continue;
            }
            if matches!(r.action.as_str(), "writer" | "writer_job") {
                let service = r.action == "writer_job";
                if service && !workflow.jobs.contains(&r.owner) {
                    plan.skipped.push(r.owner.clone());
                    continue;
                }
                let context = json!({"instruction":instruction, "operation":if span.is_empty(){"insert"}else{"replace"},
                    "event":if workflow.event.is_empty() {"manual"} else {&workflow.event},
                    "before":workflow.before,"after":workflow.after,"material":workflow.materials.get(&r.owner)});
                let bytes = inkflow_project_data::resources::read(
                    &self.home,
                    &r.source,
                    inkflow_project_data::PROJECT_LIMIT,
                )
                .map_err(anyhow::Error::msg)?;
                let project: V = serde_json::from_slice(&bytes)?;
                ensure!(project["id"] == r.owner, "invalid_owner");
                let file = project["jobs"][&r.to].as_str().context("missing_job")?;
                let code = project["files"][file].as_str().context("missing_source")?;
                guard.unlock()?;
                let output = if service {
                    let payload = json!({"input":text, "context":context});
                    let request = format!("{}\n{}", r.to, payload);
                    let job = inkflow_services::Pending::suggestion(
                        self.work_path(),
                        r.owner.clone(),
                        r.source.clone(),
                        request,
                    );
                    job.wait_document()
                        .ok()
                        .and_then(|v| serde_json::from_str(&v).ok())
                        .and_then(validate_output)
                } else {
                    writer(code, text, &context)
                };
                *guard = self.lock()?;
                ensure!(published()?.0 == plan.publication, "stale_suggestion");
                let Some(output) = output else {
                    plan.skipped.push(r.owner.clone());
                    continue;
                };
                ensure!(output["reject"] != true, "rejected_by {}", r.owner);
                if let Some(note) = output["note"].as_str() {
                    plan.notes.push(json!({"provider":r.owner,"note":note}));
                }
                let mut after = output["text"].as_str();
                for value in output["alternatives"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|_| !workflow.independent)
                {
                    if plan.alternatives.len() == 7 {
                        break;
                    }
                    let id = plan.alternatives.len() + 1;
                    plan.alternatives
                        .push(json!({"choice":id,"provider":r.owner,"text":value}));
                    if id == choice {
                        after = value.as_str()
                    }
                }
                if let Some(after) = after {
                    plan.after = after.to_owned()
                }
            } else if text.contains(&r.from) {
                ensure!(r.action != "reject_document", "rejected_by {}", r.owner);
                let size = text.len() as i64
                    + (r.to.len() as i64 - r.from.len() as i64)
                        * text.matches(&r.from).count() as i64;
                if size > 65536 {
                    plan.skipped.push(r.owner.clone());
                    continue;
                }
                plan.after = text.replace(&r.from, &r.to);
            } else {
                continue;
            }
            plan.providers.push(r.owner.clone());
        }
        if let Some(owner) = previous {
            candidates.push((owner, plan.after));
            plan.after = span.to_owned();
            for (owner, value) in candidates {
                if value == span {
                    continue;
                }
                let id = plan.alternatives.len() + 1;
                ensure!(id <= 7, "too_many_alternatives");
                if id == choice || (choice == 0 && id == 1) {
                    plan.after = value.clone()
                }
                plan.alternatives
                    .push(json!({"choice":id,"provider":owner,"text":value}));
            }
        }
        ensure!(choice <= plan.alternatives.len(), "invalid_choice");
        Ok(plan)
    }

    fn preview(
        &self,
        guard: &mut File,
        app: &str,
        target: &V,
        span: &str,
        choice: usize,
        instruction: &str,
        workflow: &Workflow,
    ) -> Result<V> {
        let plan = self.document_edit(guard, app, span, choice, instruction, workflow)?;
        let mut preview = json!({"independent":workflow.independent,"before":span,"after":plan.after,"providers":plan.providers,
            "notes":plan.notes,"skipped":plan.skipped,"alternatives":plan.alternatives,
            "choice":choice,"instruction":instruction});
        preview["receipt"] = json!(digest_json(&json!([
            plan.publication,
            app,
            target,
            preview
        ])));
        Ok(preview)
    }
    // Never re-run a writer at acceptance. The editor supplies the exact
    // preview it displayed. This digest binds it to the generation and target.
    fn verify_preview(&self, app: &str, target: &V, span: &str, mut preview: V) -> Result<V> {
        let (publication, _, _) = snapshot(&self.home, None)
            .map_err(anyhow::Error::msg)?
            .context("missing_publication")?;
        let receipt = preview
            .as_object_mut()
            .and_then(|o| o.remove("receipt"))
            .context("missing_receipt")?;
        ensure!(
            preview["before"] == span
                && preview["after"]
                    .as_str()
                    .is_some_and(|v| v != span && v.len() <= 65536 && !v.contains('\0'))
                && receipt == digest_json(&json!([publication, app, target, preview])),
            operations::Failure("stale_suggestion")
        );
        preview["receipt"] = receipt;
        Ok(preview)
    }
    // Local editor bridge. The caller retains the preview, not the service.
    pub fn selection_proposal(&self) -> Result<V> {
        let request: V = serde_json::from_reader(std::io::stdin().lock().take(6 << 20))?;
        let app = request["app"]
            .as_str()
            .filter(|a| valid_app(a))
            .context("invalid_app")?;
        let span = request["text"]
            .as_str()
            .filter(|s| s.len() <= 65536 && !s.contains('\0'))
            .context("invalid_span")?;
        let target = &request["target"];
        ensure!(
            target
                .as_array()
                .is_some_and(|a| a.len() == 7 && a.iter().all(V::is_u64)),
            "invalid_target"
        );
        let mut guard = self.lock()?;
        if let Some(preview) = request.get("preview") {
            return self.verify_preview(app, target, span, preview.clone());
        }
        let choice = request
            .get("choice")
            .map_or(Some(0), V::as_u64)
            .filter(|n| *n <= 7)
            .context("invalid_choice")?;
        let instruction = request
            .get("instruction")
            .map_or(Some(""), V::as_str)
            .context("invalid_instruction")?;
        self.preview(
            &mut guard,
            app,
            target,
            span,
            choice as usize,
            instruction,
            &Workflow::parse(&request)?,
        )
    }

    pub fn draft(&self, args: &[&str], payload: V) -> Result<V> {
        let [action, id, tail @ ..] = args else {
            bail!("draft operation and id required")
        };
        ensure!(valid_id(id), "invalid_id");
        let incoming = if *action == "save" {
            let buf = payload.as_str().context("missing_text")?.to_owned();
            ensure!(
                buf.len() <= 1_048_576 && !buf.contains('\0'),
                "invalid_text"
            );
            Some(buf)
        } else {
            None
        };
        let request = payload;
        let mut guard = self.lock()?;
        let file = self.home.join("drafts").join(format!("{id}.json"));
        let exists = file.try_exists()?;
        let mut doc: V = if exists {
            serde_json::from_str(&read(&file, 7 << 20)?)?
        } else {
            json!({"version":0,"text":""})
        };
        let version = doc["version"].as_u64().context("invalid_version")?;
        let text = doc["text"].as_str().context("invalid_text")?;
        let rev = if exists {
            digest_json(&doc)
        } else {
            "new".into()
        };
        if *action == "open" {
            ensure!(exists && tail.is_empty(), "draft_missing");
            return Ok(json!({"revision":rev,"text":text}));
        }
        let [expected, rest @ ..] = tail else {
            bail!("revision required")
        };
        ensure!(*expected == rev, operations::Failure("conflict"));
        let next = if let Some(input) = incoming {
            ensure!(rest.is_empty(), "invalid_save");
            input
        } else {
            let [a, b, proof @ ..] = rest else {
                bail!("select start and end UTF-8 byte offsets")
            };
            let start = a.parse::<usize>()?;
            let end = b.parse::<usize>()?;
            let span = text
                .get(start..end)
                .filter(|s| s.len() <= 65536)
                .context("invalid_span")?;
            let target = json!([id, rev, start, end]);
            let previews = self.home.join("drafts").join(format!("{id}.previews"));
            if *action == "propose" {
                ensure!(
                    request
                        .as_object()
                        .is_some_and(|m| m.keys().all(|s| matches!(
                            s.as_str(),
                            "choice" | "instruction" | "workflow" | "contextBytes"
                        ))),
                    operations::Failure("invalid_request")
                );
                ensure!(proof.is_empty(), "invalid_action");
                let choice = request
                    .get("choice")
                    .map_or(Some(0), V::as_u64)
                    .context("invalid_choice")? as usize;
                let instruction = request
                    .get("instruction")
                    .map_or(Some(""), V::as_str)
                    .context("invalid_instruction")?;
                ensure!(choice <= 7, "invalid_choice");
                let mut workflow = Workflow::parse(&request)?;
                if let Some(size) = request.get("contextBytes") {
                    let n = size
                        .as_u64()
                        .filter(|n| *n <= 32768)
                        .context("invalid_context")? as usize;
                    workflow.before =
                        text[text.ceil_char_boundary(start.saturating_sub(n))..start].into();
                    workflow.after =
                        text[end..text.floor_char_boundary((end + n).min(text.len()))].into();
                }
                let preview = self.preview(
                    &mut guard,
                    "",
                    &target,
                    span,
                    choice,
                    instruction,
                    &workflow,
                )?;
                ensure!(
                    exists && serde_json::from_str::<V>(&read(&file, 7 << 20)?)? == doc,
                    "revision_conflict"
                );
                let pending = previews.join(preview["receipt"].as_str().unwrap());
                if !pending.try_exists()? && previews.try_exists()? {
                    ensure!(
                        fs::read_dir(&previews)?.take(32).count() < 32,
                        "too_many_previews"
                    );
                }
                let mut chosen = json!({"before":span,"after":preview["after"],"choice":choice,"id":preview["receipt"]});
                if workflow.independent {
                    chosen["alternatives"] = preview["alternatives"].clone();
                }
                let (publication, _, _) = snapshot(&self.home, None)
                    .map_err(anyhow::Error::msg)?
                    .context("missing_publication")?;
                chosen["receipt"] = json!(digest_json(&json!([publication, "", target, chosen])));
                put(&pending, serde_json::to_vec(&chosen)?)?;
                return Ok(preview);
            }
            let (receipt, choice) = match (*action, proof) {
                ("accept" | "reject", [id]) => (*id, 0),
                ("accept" | "reject", [id, n]) => (*id, n.parse::<usize>()?),
                _ => bail!("invalid_action"),
            };
            ensure!(inkflow_project_data::digest_id(receipt), "invalid_receipt");
            let pending = previews.join(receipt);
            let chosen: V = serde_json::from_str(
                &read(&pending, 4 << 20).context(operations::Failure("stale_suggestion"))?,
            )?;
            ensure!(
                chosen["id"] == receipt
                    && (chosen["choice"] == choice
                        || (choice > 0 && chosen["alternatives"].get(choice - 1).is_some())),
                operations::Failure("stale_suggestion")
            );
            if *action == "reject" {
                fs::remove_file(pending)?;
                return Ok(json!({"rejected":true,"revision":rev}));
            }
            let confirmed = self.verify_preview("", &target, span, chosen)?;
            let result = if confirmed["choice"] == choice {
                &confirmed["after"]
            } else {
                &confirmed["alternatives"][choice - 1]["text"]
            }
            .as_str()
            .context("invalid_preview")?;
            let mut output = text.to_owned();
            output.replace_range(start..end, result);
            ensure!(output.len() <= 1_048_576, "invalid_text");
            output
        };
        doc = json!({"version":version.checked_add(1).context("version_limit")?,"text":next});
        put(&file, serde_json::to_vec(&doc)?)?;
        // Only remove our own obsolete preview objects after the document is durable.
        let previews = self.home.join("drafts").join(format!("{id}.previews"));
        if let Ok(files) = fs::read_dir(previews) {
            for file in files.flatten().filter(|f| {
                f.file_name()
                    .to_str()
                    .is_some_and(inkflow_project_data::digest_id)
            }) {
                let _ = fs::remove_file(file.path());
            }
        }
        Ok(json!({"revision":digest_json(&doc)}))
    }
}
