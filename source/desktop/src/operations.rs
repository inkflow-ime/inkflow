//! Typed local CLI operations. The invoking host restricts account access.

use crate::{Store, authoring::Simulation, health, read, themes};
#[path = "management.rs"]
mod management;
#[path = "diagnostics.rs"]
mod diagnostics;
pub use diagnostics::{Issue, PluginIndex};
pub(crate) use management::risk;
use management::*;
pub use management::{Failure, parse, policy};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value as V, json};
use std::collections::BTreeMap;
type Reply = anyhow::Result<V>;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    /// Send {id,options?,keys?} and the plugin catalog revision separately. Null values reset overrides. Keys may name editing actions or one-shot channels.commands. User commands run locally only.
    plugin: Option<BTreeMap<String, V>>,
    /// Send {id,app?,values:{key:value}} separately with the scheme revision. Null resets an override.
    scheme: Option<BTreeMap<String, V>>,
    settings: Option<BTreeMap<String, V>>,
    /// An empty string unbinds. Null restores the declared binding. Only explicit overrides are stored.
    shortcuts: Option<BTreeMap<String, Option<String>>>,
    /// On Windows use app, app|class or app|class|exact title and :inline or :panel.
    /// See config describe.window_rule for inheritance. Window keys apply to this map only.
    /// Lowercase application IDs. Use the executable stem without .exe on
    /// Windows. Keep dots in Linux IDs. Valid values come from config describe.
    applications: Option<BTreeMap<String, Option<String>>>,
    /// Independent phrase packs, keyed by name. See config describe for entry format.
    packs: Option<BTreeMap<String, V>>,
    /// Per-pack application allowlists. null removes a restriction.
    pack_scopes: Option<BTreeMap<String, V>>,
    /// Use the revision from preview when changing scopes or deleting a restricted pack.
    revision: Option<String>,
    /// Explicit shortcuts keyed by lowercase code, null deletes one.
    phrases: Option<BTreeMap<String, Option<String>>>,
    #[serde(skip)]
    preview: bool,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeTest {
    name: String,
    /// Proposed {"applications":["code"]}, or null for all apps.
    proposed: V,
    /// Lowercase simulated app IDs, without the .exe suffix on Windows.
    /// Unknown and incognito controls run automatically.
    applications: Vec<String>,
    /// Optional scheme ID for the synthetic probe. Defaults to each application’s effective scheme.
    scheme: Option<String>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
enum Kind {
    #[serde(rename = "plugin")]
    Plugin,
    #[serde(rename = "scheme")]
    Scheme,
    #[serde(rename = "ui")]
    Ui,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Section {
    kind: Kind,
    /// Default overview lists available parts. Request guide, types or a single example by its listed key.
    part: Option<String>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Read {
    kind: Kind,
    /// UI and plugin projects return reusable asset references by default. Set true for inline Base64.
    #[serde(default)]
    include_assets: bool,
    /// Omit to read the active UI.
    id: Option<String>,
    /// Optional work hash from versions. revision always names the current work.
    version: Option<String>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged, deny_unknown_fields)]
pub enum UiAsset {
    Inline(String),
    Object { sha256: String, size: u64 },
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Design {
    /// Update an existing studio-* work in place. Requires its revision.
    theme_id: Option<String>,
    /// Use project read(kind=ui).data.revision for the same theme_id. Omit both fields for a new theme.
    revision: Option<String>,
    manifest: BTreeMap<String, V>,
    /// All UI sources, including manifest.entry (.js, .jsx, .ts or .tsx) and any Rune .wgsl fragment shaders as plain text.
    files: BTreeMap<String, String>,
    /// PNG and font filenames declared in manifest.assets. Base64 or a verified resource import.
    assets: Option<BTreeMap<String, UiAsset>>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    plugin_id: Option<String>,
    enabled: Option<bool>,
    application: String,
    scheme: Option<String>,
    theme_id: Option<String>,
    revision: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    enabled: Option<bool>,
    kind: Kind,
    /// An empty scheme ID selects direct input.
    id: String,
    /// For plugins use project list data.plugins.revision or the last plugin commit data.revision. Use the returned commit revision for the next change. For schemes use project list data.revision. For UI omit or use project read data.revision.
    revision: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Launch {
    id: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
enum RemovalKind {
    #[serde(rename = "preset")]
    Preset,
    #[serde(untagged)]
    Work(Kind),
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Removal {
    #[serde(default)]
    discard_edits:bool,
    kind: RemovalKind,
    id: String,
    /// For plugins use the latest plugin commit data.revision (including disable) or project list data.plugins.revision. For UI use project read data.revision, for schemes project list data.revision.
    revision: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Release {
    /// Stable publisher path without credentials, query parameters or download tokens.
    source: String,
    upstream_id: String,
    version: String,
    tag: String,
    sha256: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Package {
    release: Option<Release>,
    /// Existing local ID. Required to replace an installed release.
    update: Option<String>,
    #[serde(default)]
    replace_modified: bool,
    /// build, inspect, import, export for plugins. Prefix with scheme- or ui- for other works. Presets support preset-build, preset-inspect, preset-import. Build takes source.
    operation: String,
    path: String,
    /// SHA-256 objects intentionally distributed separately.
    #[serde(default)]
    external: Vec<String>,
    source: Option<std::path::PathBuf>,
    id: Option<String>,
    revision: Option<String>,
    #[serde(default)]
    activate: bool,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// A self-contained static preset. Exclusive with individual projects.
    preset: Option<V>,
    /// Plugin IDs must match ^[a-z0-9_]{1,48}$ (no hyphens).
    /// One or more complete plugin projects. With activate=true enable all. To pin a provider in this batch, put it first and set imports.<name>.version to "batch".
    plugins: Option<Vec<BTreeMap<String, V>>>,
    scheme: Option<BTreeMap<String, V>>,
    /// Optional Rune source to publish and select in the same transaction.
    ui: Option<Design>,
    /// Optional sparse shortcut patch, using config describe names.
    /// An empty string unbinds. Null removes an extension override.
    shortcuts: Option<BTreeMap<String, Option<String>>>,
    /// Required with scheme or plugins. Current revision of the corresponding catalog.
    revision: Option<String>,
    /// Activate a new work. For a standalone UI update omit activate, revision and shortcuts at the top level. Use project select separately.
    #[serde(default)]
    activate: bool,
}

pub struct Operations(pub Store, pub(crate) bool);
impl Operations {
    pub fn open() -> anyhow::Result<Self> {
        let store = Store::open()?;
        #[cfg(windows)]
        anyhow::ensure!(store.installed(), "请使用完整的 InkFlow 程序目录");
        #[cfg(not(windows))]
        anyhow::ensure!(
            store.installed() && store.base.canonicalize()? == store.root,
            "请使用已安装的 InkFlow"
        );
        Ok(Self(store, false))
    }
    fn run(&self, op: impl FnOnce(Store) -> Reply) -> Reply {
        op(self.0.clone())
    }
    fn config_describe(&self) -> Reply {
        let frontend = self.0.frontend();
        let mut spec = crate::REG.clone();
        for group in ["settings", "shortcuts"] {
            spec[group]
                .as_object_mut()
                .unwrap()
                .retain(|k, _| frontend.supports(group, k));
        }
        spec["applications"] = json!({"modes":["default","remember","process","passthrough"],"native_suffix":frontend.rune_panel(),"window":frontend==crate::Frontend::Tsf});
        spec["frontend"] = json!(frontend.name());
        spec["routing"]=json!({"priority":["explicit","scheme","plugin","engine"],"disable":"","reset":null,
            "modifiers":["Control","Alt","Super","Shift"],"composition_keys":crate::routes::EDITING_KEYS,
            "delegate":["syllable_left","syllable_right","left","right","home","end","erase_syllable"],"action_repeat":false,
            "composition_actions":crate::DEFAULT["shortcuts"].as_object().unwrap().keys().filter(|k|frontend.supports("shortcuts",k) && crate::routes::composition_action(k)).collect::<Vec<_>>()});
        spec["shortcut_defaults"] = crate::DEFAULT["shortcuts"].clone();
        spec["shortcut_defaults"].as_object_mut().unwrap().retain(|k,_|frontend.supports("shortcuts",k));
        spec["page_limit"] = json!(frontend.page_limit());
        Ok(spec)
    }
    fn config_export(&self) -> Reply {
        self.0.profile()
    }
    pub fn config_apply(&self, mut args: Edit) -> Reply {
        args.preview = self.1;
        self.run(move|s|{
            let mut patch=json!({"settings":args.settings,"shortcuts":args.shortcuts,"applications":args.applications,"packs":args.packs,"pack_scopes":args.pack_scopes,"phrases":args.phrases});
            patch.as_object_mut().unwrap().retain(|_,v|!v.is_null());
            if let Some(options)=args.scheme {
                anyhow::ensure!(patch==json!({}) && args.plugin.is_none(),"请单独提交方案选项");
                return s.configure_scheme(args.revision.as_deref().unwrap_or_default(),&json!(options),args.preview,true);
            }
            if let Some(options)=args.plugin {
                anyhow::ensure!(patch==json!({}),"请单独提交插件选项");
                return s.configure_plugin(args.revision.as_deref().unwrap_or_default(),&json!(options),args.preview,true);
            }
            s.change(patch,true,args.preview,args.revision.as_deref())
        })
    }
    pub fn project_sdk(&self, section: Section) -> Reply {
        let part = section.part.as_deref().unwrap_or("overview");
        if matches!(section.kind, Kind::Plugin) {
            return self.run(|s| s.plugin_sdk(part));
        }
        if matches!(section.kind, Kind::Ui) {
            return self.ui_sdk(part);
        }
        if part == "types" {
            return Ok(
                json!({"events":["key","action","caret","select","delete","recode","feedback"],"input":{"action":"local action name","breaks":"number[]","confirmed":"number[]","segments":"[rawStart,rawEnd,textStart,textEnd,grapheme][][]","raw":"string","caret":"UTF-8 byte offset","items":"string[] or receipt segments","graph":"{id,start,end,text,source,reading,weight,match,boundaries}[]","graph_id":"string; round-scoped","graph_status":"ok | truncated | unavailable"},"output":{"order":"number[] relative to current items","delegate":"native for key, or a registered movement for action","tokens":"{start,end,reading,cost}[]","token_mode":"replace (default) or augment with tokens, explicit mode requires spelling-v1","edges":"{start,end,text,score}[]","weights":"Record<string,number>","paths":"number[][]; return with graph_id only","transitions":"[leftId,rightId,delta][]; return with graph_id only","accept":"boolean[] (feedback only)"},"limits":{"packet_bytes":65536,"reply_bytes":24576,"transitions":64,"max_abs_delta":100,"paths":64,"edges_per_path":32,"input_bytes":512,"state_bytes":4096}}),
            );
        }
        if part == "guide" {
            return Ok(json!({"guide":include_str!("../../../sdk/scheme/README.md")}));
        }
        if part == "example" {
            return Ok(
                json!({"api":2,"kind":"scheme","id":"own","name":"自有读音","base":"inline","parser":"exact","search":"sentence","scoring":"frequency","layout":{"a":"one","b":"two"},"readings":[["one","甲",4],["two","乙",4],["one two","组合",14]],"personal":true,"preference":{"scope":"application","threshold":3,"boost":4},"license":"CC0-1.0"}),
            );
        }
        if part == "spelling" {
            return Ok(json!({"api":2,"kind":"scheme","id":"own_abbrev","name":"自有缩写","base":"inline","parser":"tolerant","search":"sentence","scoring":"frequency","requires":["spelling-v1"],"layout":{"ba":"ba","bei":"bei","ji":"ji","jing":"jing","li":"li","ni":"ni"},"readings":[["ba","巴",4],["bei","北",4],["ji","机",4],["jing","京",4],["li","李",4],["ni","你",4],["bei jing","北京",14]],"options":{"fuzzy_nl":{"title":"n/l 模糊音","type":"boolean","default":false}},"spelling":{"completion":true,"rules":[{"code":"b","kind":"abbreviation","readings":["ba","bei"],"cost":1},{"code":"j","kind":"abbreviation","readings":["ji","jing"],"cost":1},{"code":"be","kind":"alias","readings":["bei"],"cost":0},{"code":"li","kind":"fuzzy","readings":["ni"],"cost":2,"option":"fuzzy_nl"}]},"personal":true,"license":"CC0-1.0"}),
            );
        }
        anyhow::ensure!(part == "overview", "unknown_part");
        self.run(|_|Ok(json!({"templates":crate::schemes::CATALOG.profiles,
            "parts":["overview","guide","types","example","spelling"],"layouts":inkflow_project_data::schemes::DISTRIBUTION["layouts"],"base":["table","raw","inline"],"parser":["exact","tolerant","raw"],"search":["direct","sentence"],"scoring":["length","frequency"],"budget_ms":6,
            "requires":["text","preedit","selection","module-v1","lexicon-v3","spelling-v1","sentence-v1","position","repeat","reselect"],
            "token_mode":["replace","augment"],
            "preference_policy":{"span_weighted":"boolean (true), phonetic only, reduce partial-match bonuses","cap":"1..255 (5), maximum count used for score","threshold":"1..255 (1)","boost":"0..20 (3)","scope":["scheme","application"]},
            "sentence":{"requires":"sentence-v1","search":"sentence","beam":"1..64 (24)","nbest":"1..beam (min(beam,8))","recall":"1..64 (16) per internal span and match type","prune_gap":"0..100 (unset), intermediate score gap outside reserved histories","word_bias":"-16..16 (0) per additional word","exact_bias":"-16..16 (word_bias) for additional exact phonetic words and aliases","char_weight":"0..4 (0) packaged character transitions, phonetic only","gain":"signed (default) | pairs (positive non-initial), bigram only","scale":"0..4 (1), bigram only","reserve":"0..beam, default ceil(beam/4), distinct histories","trigram_scale":"0..4 (1), trigram only","trigram":{"source":"data/trigram.tsv or data/<sha256>.msng","format":"MSNG v1","tsv":"before TAB previous TAB next TAB gain","metadata":["source","license","redistribute"]},"bigram":{"source":"data/bigram.tsv or data/<sha256>.msng","format":"MSNG v1","tsv":"previous TAB next TAB gain; empty previous starts sentence","metadata":["source","license","redistribute"]},"errors":["missing_required_component","invalid_sentence","invalid_scheme_algorithm"]},
            "spelling":{"requires":"spelling-v1","fields":["rules","completion","correction","neighbors"],"rule":{"code":"string","kind":"alias | abbreviation | fuzzy | correction","readings":["syllable"],"cost":"0..=100","option":"boolean option name"},"kinds":["alias","abbreviation","fuzzy","correction"],"limits":{"rules":inkflow_project_data::schemes::MAX_SPELLING_RULES,"readings_per_rule":inkflow_project_data::schemes::MAX_RULE_READINGS,"total_readings":inkflow_project_data::schemes::MAX_TOTAL_READINGS,"code_bytes":64,"body_bytes":inkflow_project_data::schemes::MAX_SPELLING_BYTES,"neighbor_pairs":inkflow_project_data::schemes::MAX_NEIGHBOR_PAIRS}}})))
    }
    pub fn project_list(&self) -> Reply {
        self.run(|s| {
            let mut result = s.programs()?;
            result["origins"]=s.origins()?;
            result["presets"] = s.preset_list()?;
            result["plugins"] = s.plugins()?;
            result["plugins"]
                .as_object_mut()
                .unwrap()
                .remove("bindings");
            for item in result["plugins"]["items"].as_array_mut().unwrap() {
                item.as_object_mut().unwrap().retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "id" | "name"
                            | "version"
                            | "enabled"
                            | "error"
                            | "blocked"
                            | "logicVersion"
                    )
                });
            }
            for item in result["items"]
                .as_object_mut()
                .into_iter()
                .flatten()
                .map(|(_, v)| v)
            {
                item.as_object_mut().unwrap().retain(|k, _| {
                    matches!(
                        k.as_str(),
                        "id" | "name"
                            | "version"
                            | "base"
                            | "language"
                            | "capabilities"
                            | "executable"
                            | "work_version"
                    )
                });
            }
            let mut groups = BTreeMap::<String, Vec<String>>::new();
            for (id, entry) in result["sharing"].as_object().into_iter().flatten() {
                groups
                    .entry(entry["group"].to_string())
                    .or_default()
                    .push(id.to_owned());
            }
            result["sharing"] = json!(groups.into_values().collect::<Vec<_>>());
            result.as_object_mut().unwrap().remove("installs");
            result.as_object_mut().unwrap().remove("actions");

            {
                let _guard = s.lock()?;
                let list = s
                    .theme_list()
                    .into_iter()
                    .map(|(id, name)| json!({"id":id,"name":name}))
                    .collect::<Vec<_>>();
                result["ui"] = json!({"active":s.current()?,"items":list});
            }
            Ok(result)
        })
    }
    pub fn project_read(&self, arg: Read) -> Reply {
        if matches!(arg.kind, Kind::Plugin) {
            return self.run(move |s| {
                anyhow::ensure!(
                    arg.version.is_none(),
                    Issue::new(
                        "invalid_parameter_combination",
                        "version",
                        "Omit version for plugins. Only the current source is available."
                    )
                );
                s.plugin_read(arg.id.as_deref(), arg.include_assets)
            });
        }
        if matches!(arg.kind, Kind::Ui) {
            return self.read_ui(arg);
        }
        self.run(move |s| {
            let id = arg.id.ok_or_else(|| {
                Issue::new("missing_field", "id", "Choose a scheme from project list.")
            })?;
            s.program_read(&id, arg.version.as_deref())
        })
    }
    fn lexicon_compile(&self, req: inkflow_lexicon::compiler::Request)->Reply {
        inkflow_lexicon::compiler::compile(req)
    }
    fn lexicon_inspect(&self, req: InspectLexicon)->Reply {
        inkflow_lexicon::compiler::local(&req.path,false)?;
        Ok(inkflow_lexicon::inspect(std::fs::File::open(req.path)?)?)
    }
    fn voice_install(&self, arg: crate::voice::VoiceInstall) -> Reply {
        self.0.voice_change(Some(arg), self.1)
    }
    fn voice_remove(&self) -> Reply {
        self.0.voice_change(None, self.1)
    }
    fn project_package(&self, p: Package) -> Reply {
        self.package(p)
    }
    pub fn project_apply(&self, arg: Project) -> Reply {
        use anyhow::ensure;
        if let Some(p) = arg.preset {
            ensure!(
                arg.scheme.is_none()
                    && arg.plugins.is_none()
                    && arg.ui.is_none()
                    && arg.shortcuts.is_none(),
                Issue::new(
                    "exclusive_preset",
                    "preset",
                    "Submit the preset separately from scheme, plugins, ui and shortcuts."
                )
            );
            return self
                .0
                .preset(p, arg.activate, arg.revision.as_deref(), self.1);
        }
        let s = &self.0;
        if let Some(batch) = arg.plugins {
            ensure!(
                arg.ui.is_none() && arg.scheme.is_none() && !batch.is_empty(),
                Issue::new(
                    "invalid_batch",
                    "plugins",
                    "Submit a non-empty plugins array separately from scheme and ui."
                )
            );
            let rev = arg.revision.as_deref().ok_or_else(|| {
                Issue::new(
                    "missing_field",
                    "revision",
                    "Use project list → data.plugins.revision.",
                )
            })?;
            let sources: Vec<V> = batch
                .into_iter()
                .map(|p| V::Object(p.into_iter().collect()))
                .collect();
            let keys = arg.shortcuts.map(|v| json!(v));
            return if self.1 {
                for (i, source) in sources.iter().enumerate() {
                    crate::packages::validate(&s.home,source).map_err(|_|Issue::new("invalid_resource",format!("plugins[{i}].resources"),"Verify each resource declaration and install referenced objects with resource import."))?;
                }
                s.preview_batch(sources, arg.activate, rev, keys)
            } else {
                s.change_plugins(sources, arg.activate, None, rev, keys)
            };
        }
        ensure!(
            arg.scheme.is_some() || arg.ui.is_some(),
            Issue::new(
                "empty_project",
                "$",
                "Supply scheme, ui, plugins or preset."
            )
        );
        let mut changes = vec![];
        let mut linked = json!({});
        if let Some(ui) = arg.ui {
            let paired = ui.theme_id.is_some() == ui.revision.is_some();
            ensure!(
                paired,
                Issue::new(
                    "missing_field",
                    if ui.theme_id.is_some() {
                        "ui.revision"
                    } else {
                        "ui.theme_id"
                    },
                    "Pass ui.theme_id and ui.revision together from project read, or omit both to create."
                )
            );
            if arg.scheme.is_none() {
                ensure!(
                    arg.revision.is_none(),
                    Issue::new(
                        "invalid_parameter_combination",
                        "revision",
                        "Remove top-level revision. Use ui.revision with ui.theme_id only for updates."
                    )
                );
                ensure!(
                    arg.shortcuts.is_none(),
                    Issue::new(
                        "invalid_parameter_combination",
                        "shortcuts",
                        "Submit shortcuts separately with config apply."
                    )
                );
                ensure!(
                    !arg.activate || ui.theme_id.is_none(),
                    Issue::new(
                        "invalid_parameter_combination",
                        "activate",
                        "Omit activate or set it to false when updating a theme. Use project select to change the active theme."
                    )
                );
            }
            if let Some(id) = &ui.theme_id {
                s.check_update(id, ui.revision.as_deref().unwrap())?;
            }
            let files = s.expand_ui(themes::unpack(
                &json!(ui.manifest),
                json!(ui.files),
                json!(ui.assets),
            )?)?;
            crate::assets::sources(&files).map_err(anyhow::Error::msg)?;
            if self.1 {
                changes.push(json!({"ui":ui.theme_id,"script":true,"execution":"none"}));
            } else if arg.scheme.is_none() {
                return match (ui.theme_id, ui.revision) {
                    (Some(id), Some(rev)) => s.update_theme(&id, &rev, files),
                    _ if arg.activate => s.switch_theme(None, Some(files), true, false),
                    _ => s.install_ui(files),
                };
            } else {
                s.check_theme(&files)?;
                linked["theme"] = json!({"id":ui.theme_id,"revision":ui.revision,"files":files});
            }
        }
        if let Some(source) = arg.scheme {
            let rev = arg.revision.as_deref().ok_or_else(|| {
                Issue::new(
                    "missing_field",
                    "revision",
                    "Use project list → data.revision for schemes.",
                )
            })?;
            let mut p = json!(source);
            if let Some(keys) = arg.shortcuts {
                linked["patch"] = json!({"shortcuts":keys});
            }
            if !self.1 {
                return s.apply_program(p, arg.activate, rev, &linked);
            }
            ensure!(s.programs()?["revision"] == rev, Failure("conflict"));
            let book = s.book()?;
            let id = p["id"].as_str().unwrap_or_default().to_owned();
            s.prepare_scheme(&mut p, &book["items"][&id])?;
            s.validate_scheme_runtime(&p, true)?;
            let mut report = risk(&p);
            report["routing"] = s.preview_scheme(p, arg.activate, &linked["patch"]["shortcuts"])?;
            changes.insert(0, report);
        }
        Ok(json!({"changes":changes,"activate":arg.activate}))
    }
    pub fn project_bind(&self, arg: Binding) -> Reply {
        let result = if let Some(id) = &arg.plugin_id {
            anyhow::ensure!(
                arg.scheme.is_none() && arg.theme_id.is_none(),
                Issue::new(
                    "invalid_parameter_combination",
                    "plugin_id",
                    "Bind the plugin separately from scheme and theme_id."
                )
            );
            self.0.set_plugin(
                id,
                arg.enabled,
                Some(&arg.application),
                &arg.revision,
                self.1,
            )?
        } else {
            anyhow::ensure!(
                arg.enabled.is_none(),
                Issue::new(
                    "invalid_parameter_combination",
                    "enabled",
                    "Supply plugin_id with enabled, or remove enabled."
                )
            );
            self.0.bind_program(
                &arg.application,
                arg.scheme.as_deref(),
                arg.theme_id.as_deref(),
                &arg.revision,
                self.1,
            )?
        };
        if !self.1 {
            return Ok(result);
        }
        Ok(
            json!({"routing":result,"application":arg.application,"plugin":arg.plugin_id,"enabled":arg.enabled,"scheme":arg.scheme,"theme_id":arg.theme_id}),
        )
    }
    pub fn project_select(&self, arg: Selection) -> Reply {
        anyhow::ensure!(
            matches!(arg.kind, Kind::Plugin) == arg.enabled.is_some(),
            Issue::new(
                "invalid_parameter_combination",
                "enabled",
                "Set enabled to true or false for plugins only."
            )
        );
        anyhow::ensure!(
            matches!(arg.kind, Kind::Ui) || arg.revision.is_some(),
            Issue::new(
                "missing_field",
                "revision",
                "Use project list: data.plugins.revision for plugins, data.revision for schemes."
            )
        );
        let mut summary = self.target(&arg.kind, &arg.id, arg.revision.as_deref(), false)?;
        let rev = arg.revision.as_deref().unwrap_or_default();
        let routing = match arg.kind {
            Kind::Plugin => self.0.set_plugin(&arg.id, arg.enabled, None, rev, self.1)?,
            Kind::Scheme => self.0.select_program(&arg.id, rev, false, self.1)?,
            Kind::Ui if self.1 => return Ok(summary),
            Kind::Ui => return self.0.switch_theme(Some(&arg.id), None, true, false),
        };
        if !self.1 {
            return Ok(routing);
        }
        summary["routing"] = routing;
        Ok(summary)
    }
    pub fn project_launch(&self, arg: Launch) -> Reply {
        self.run(move |s| s.launch_ui(&arg.id))
    }
    pub fn project_remove(&self, arg: Removal) -> Reply {
        let kind = match &arg.kind {
            RemovalKind::Preset => "preset",
            RemovalKind::Work(Kind::Plugin) => "plugin",
            RemovalKind::Work(Kind::Scheme) => "scheme",
            RemovalKind::Work(Kind::Ui) => "ui",
        };
        anyhow::ensure!(
            arg.discard_edits
                || self.0.origins()?[format!("{kind}/{}", arg.id)]["modified"] != true,
            Failure("local_edits")
        );
        let RemovalKind::Work(kind) = arg.kind else {
            return self.0.remove_preset(&arg.id, &arg.revision, self.1);
        };
        let summary = self.target(&kind, &arg.id, Some(&arg.revision), true)?;
        if self.1 {
            match kind {
                Kind::Ui => {
                    self.0.removable_ui(None, &arg.id, &arg.revision)?;
                }
                Kind::Scheme => {
                    self.0.select_program(&arg.id, &arg.revision, true, true)?;
                }
                Kind::Plugin => {
                    let before = self.0.plugin_book()?;
                    let mut after = before.clone();
                    Store::drop_plugin(&mut after, &arg.id)?;
                    self.0.validate_catalog(&before, &after)?;
                    self.0.preview_selection(&self.0.book()?, &after)?;
                }
            }
            return Ok(summary);
        }
        match kind {
            Kind::Plugin => {
                self.0
                    .change_plugins(vec![], false, Some(&arg.id), &arg.revision, None)
            }
            Kind::Scheme => self.0.select_program(&arg.id, &arg.revision, true, false),
            Kind::Ui => self.0.remove_ui(&arg.id, &arg.revision),
        }
    }
    pub fn config_scope_test(&self, args: ScopeTest) -> Reply {
        self.run(move |s| {
            s.test_pack_scope(
                &args.name,
                args.proposed,
                &args.applications,
                args.scheme.as_deref(),
            )
        })
    }
    pub fn history_undo(&self) -> Reply {
        if self.1 {
            let v = self.history_list()?;
            anyhow::ensure!(v["entries"][0].is_object(), "no_history");
            self.0.undo(true, true)?;
            return Ok(json!({"undo":v["entries"][0]}));
        }
        self.run(|s| s.undo(true, false))
    }
    fn diagnostics_application(&self, request: ApplicationQuery) -> Reply {
        anyhow::ensure!(
            request.delay_ms <= 30000,
            Issue::new("invalid_request", "delay_ms", "Use 0 to 30000 milliseconds.")
        );
        std::thread::sleep(std::time::Duration::from_millis(request.delay_ms.into()));
        let frontend = self.0.frontend();
        let (app, source) = health::application(frontend)
            .unwrap_or_else(|_| (String::new(), "unavailable".into()));
        let recognized = crate::valid_app(&app)
            && matches!(source.as_str(), "client" | "gnome" | "kwin" | "x11" | "process");
        let source = if recognized || matches!(source.as_str(), "unavailable" | "inactive" | "private") {
            source.as_str()
        } else {
            "unknown"
        };
        Ok(json!({"frontend":frontend.name(), "application":recognized.then_some(app), "source":source}))
    }
    pub fn diagnostics_read(&self) -> Reply {
        self.run(|s| {
            let mut report =
                health::summary().unwrap_or_else(|_| json!({"hostError":"host_unavailable"}));
            report["panelMemorySample"] = inkflow_services::memory_sample(&s.home, "panel");
            report["plugin"] = s
                .plugin_diagnostics()
                .unwrap_or_else(|_| json!({"error":"catalog_invalid"}));
            Ok(report)
        })
    }
}
impl Operations {
    fn ui_sdk(&self, part: &str) -> Reply {
        self.run(|s| {
            let file = match part {
                "overview" => None,
                "fonts" => return Ok(json!({"families":rune::text::installed_families().iter()
                    .map(|f|json!({"name":f.name(),"weights":f.weights(),"mono":f.monospace()})).collect::<Vec<_>>()})),
                "guide" => {
                    let guide = read(&s.root.join("sdk/ui/README.md"), 256000)?;
                    return Ok(json!({"README.md": guide}));
                }
                "types" => Some("types.d.ts"),
                "sdk" => Some("sdk.tsx"),
                "graphics" => Some("graphics.ts"),
                "example" => Some("example.tsx.txt"),
                "native" => return Ok(themes::native_example()),
                "shader" => return Ok(json!({
                    "shader_example":serde_json::from_str::<V>(include_str!("../../../sdk/shader.json"))?,
                    "shader_prelude":rune::ELEMENT_SHADER_PRELUDE_WGSL})),
                _ => anyhow::bail!("unknown_part"),
            };
            if let Some(name) = file {
                return Ok(json!({(name):read(&s.root.join("sdk").join(name),256000)?}));
            }
            let mut v = json!({"parts":["guide","types","sdk","graphics","example","native","shader","fonts"]});
            v["api"]=json!(themes::panel::THEME_API);
            v["capabilities"]=json!({"runtime":"Rune + PsychoScript","components":"types.d.ts",
                "typography":{"node":"imeText","parts":["preedit","candidate","number","comment"],
                    "styles":["preeditStyle","manifest","numberStyle","commentStyle"],
                    "system":"project sdk with kind=ui, part=fonts","formats":["ttf","otf","ttc","woff2"],
                    "upload":"resource import then ui.assets[filename]={sha256,size}, manifest.assets and fontFamily=asset:filename"},
                "element_shader":{"node":"imeShader","language":"WGSL","stage":"fragment",
                    "source":"ui.files[filename.wgsl]","entry_point":"fs_main","textures":"ui.assets",
                    "prelude":"shader_prelude is injected by Rune. Do not copy into source.",
                    "surfaces":["panel","native windows"],"cpu":"unshaded",
                    "project preview":"WGSL validation and CPU thumbnail without GPU effects"},
                "pointer":["press","hover","drag","scroll","secondary","middle"],
                "ime":["select","commit","page","cancel","dispatch"],"services":"services.call(id, body)",
                "surface":"candidate panel and native windows","nativeWindows":themes::window_capabilities(),"events":["frame","input","close","key","windowEvent"],"candidate_panel":"Fcitx5 with GNOME or Windows TSF","launch":"project launch"});
            v["limits"]=json!({"manifest_bytes":crate::assets::MANIFEST_BYTES,
                "total_source_bytes":crate::assets::TOTAL_BYTES,
                "shader_uniform_floats":rune::MAX_SHADER_UNIFORM_FLOATS,
                "shader_textures":rune::MAX_SHADER_TEXTURES,
                "width":themes::panel::W,"height":themes::panel::H,
                "hit_bands":themes::panel::BANDS,"keyboard_shortcuts":themes::panel::MAX_SHORTCUTS,
                "asset_bytes":crate::assets::MAX_BYTES,"font_bytes":crate::assets::FONT_BYTES,"max_fps":themes::panel::MAX_FPS,
                "max_font_size":themes::panel::FONT_MAX,"service_bytes":themes::panel::SERVICE_BYTES,
                "package_bytes":crate::assets::PACKAGE_LIMIT,
                "page_size":themes::panel::MAX_CANDIDATES,"command_bytes":themes::panel::COMMAND_BYTES});
            Ok(v)
        })
    }
    fn read_ui(&self, arg: Read) -> Reply {
        self.run(move |s| {
            let _guard = s.lock()?;
            let id = match arg.id {
                Some(id) => id,
                None => s.current()?,
            };
            let current = s.files(&id)?;
            let current_revision = themes::revision(&id, &current)["revision"].clone();
            let mut versions = vec![current_revision.clone()];
            let mut selected = current;
            if let Some(wanted) = &arg.version
                && current_revision != *wanted
            {
                selected = V::Null;
            }
            for entry in s.history()?.iter().rev() {
                let previous = if entry["theme_edit"] == true && entry["after"]["id"] == id {
                    &entry["before"]["files"]
                } else if entry["linked"]["theme"]["after"]["id"] == id {
                    &entry["linked"]["theme"]["previous"]
                } else {
                    continue;
                };
                if !previous.is_object() {
                    continue;
                }
                let stamp = themes::snapshot_revision(previous);
                if arg.version.as_ref().is_some_and(|v| stamp == *v) {
                    selected = previous.clone();
                }
                if !versions.contains(&stamp) {
                    versions.push(stamp);
                }
            }
            anyhow::ensure!(selected.is_object(), "找不到主题版本");
            if arg.include_assets {
                selected = s.expand_ui(selected)?;
            } else {
                selected.as_object_mut().unwrap().remove("$revision");
                s.compact_ui(&mut selected)?;
            }
            let mut result = themes::bundle(selected);
            result["theme_id"] = json!(id);
            result["version"] = arg
                .version
                .map(V::String)
                .unwrap_or_else(|| current_revision.clone());
            result["versions"] = json!(versions);
            result["revision"] = current_revision;
            Ok(result)
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplicationQuery {
    /// Wait before sampling the focused input context once.
    #[serde(default)]
    #[schemars(range(max = 30000))]
    delay_ms: u32,
}
macro_rules! operations {
    ($($name:ident $($arg:ty)? => $description:literal),* $(,)?) => {
        pub const NAMES:&[&str]=&[$(stringify!($name)),*];
        pub fn purpose(name:&str)->&'static str {
            match name {$(stringify!($name)=> $description,)* _=>""}
        }
        impl Operations {
            fn request_schema(name:&str)->Reply{
                match name {
                    $(stringify!($name)=> Ok(json!(schemars::schema_for!(operations!(@ty $($arg)?)))),)*
                    _=>anyhow::bail!("unknown_operation")
                }
            }
            fn dispatch(&self,name:&str,args:V)->Reply {
                match name {
                    $(stringify!($name)=>operations!(@go self,$name,args $(,$arg)?),)*
                    _=>anyhow::bail!("unknown_operation")
                }
            }
        }
    };
    (@ty $arg:ty)=>{$arg};
    (@ty)=>{Empty};
    (@go $s:ident,$method:ident,$v:ident,$arg:ty)=>{$s.$method(diagnostics::decode::<$arg>(stringify!($method), &$v)?)};
    (@go $s:ident,$method:ident,$v:ident)=>{{diagnostics::decode::<Empty>(stringify!($method), &$v)?; $s.$method()}};
}
#[derive(Deserialize,JsonSchema)]
#[serde(deny_unknown_fields)]
struct InspectLexicon {path:std::path::PathBuf}
operations! {
    lexicon_compile inkflow_lexicon::compiler::Request => "Compile local sources to a new immutable lexicon without installing it",
    lexicon_inspect InspectLexicon => "Validate a lexicon file without installing it",
    config_describe => "Discover settings, actions and platform restrictions",
    config_read Query => "Read one configuration group",
    config_dictionary Dictionary => "Import entries into a named dictionary",
    config_import Backup => "Replace all six configuration groups",
    config_resolve Application => "Resolve application and field routing",
    config_data => "Inspect private state availability without its contents",
    config_clear Clear => "Erase idle learning, plugin state or remembered modes",
    project_check Source => "Check project source and obtain its digest without execution",
    project_preview Preview => "Render one UI input (id or path) and return PNG bytes in data.png_base64",
    project_order => "Inspect input rule order",
    project_priority Priority => "Change plugin input priority",
    project_share Sharing => "Join or leave a shared learning domain",
    input_simulate Simulation => "Run synthetic input or a single targeted event, with optional service execution",
    resource_list => "List registered resources",
    resource_inspect Digest => "Inspect resource references",
    resource_verify Object => "Check local content by digest and length",
    resource_import Import => "Register a local file by digest and length",
    resource_fetch Fetch => "Download and verify a resource",
    resource_remove Digest => "Delete an unreferenced registered object",
    connection_list => "List endpoint binding status",
    connection_describe Endpoint => "Inspect a service without revealing credentials",
    connection_check Endpoint => "Check local binding only, no remote requests",
    connection_apply Credentials => "Bind headers from stdin or a private backup",
    connection_remove Endpoint => "Revoke a service binding",
    draft_open Launch => "Read a draft and revision",
    draft_save Save => "Save draft text against a revision",
    draft_suggest Suggest => "Run a draft transformation or synthetic editing trial",
    draft_accept Decision => "Apply an existing draft proposal",
    draft_reject Decision => "Discard a draft proposal",
    voice_install crate::voice::VoiceInstall => "Install a trusted local platform voice ZIP. Windows requires elevation.",
    voice_remove => "Remove only managed voice files after disabling dependent works",
    updates_status => "Read local policy, task and candidate state",
    updates_check => "Check the installed channel without downloading an installer",
    updates_policy crate::updates::Policy => "Preview or commit off, notify, download or auto for this installation",
    updates_install => "Preview the target before committing the same preview_id to install",
    runtime_status => "Inspect installation, capabilities and observed state",
    runtime_reload => "Reload the Fcitx5 display",
    runtime_restart => "Restart the Fcitx5 panel",
    runtime_retry => "Retry local plugin activation",
    history_list => "List undo entries, newest first",
    config_export => "Export the six private configuration groups",
    config_apply Edit => "Patch settings, shortcuts, application rules or vocabulary",
    project_sdk Section => "Read SDK guides, types and examples",
    project_list => "List works, revisions and current choices",
    project_read Read => "Read one project source",
    project_package Package => "Build, inspect, export or import a package",
    project_apply Project => "Publish source or a static preset",
    project_bind Binding => "Bind projects to an application",
    project_select Selection => "Select a scheme or interface, or toggle a plugin. Plugin commits return the new catalog revision in data.revision",
    project_launch Launch => "Launch an independent Rune window",
    project_remove Removal => "Remove a project or preset",
    config_scope_test ScopeTest => "Probe dictionary scope with synthetic entries",
    history_undo => "Undo the most recent managed change",
    diagnostics_application ApplicationQuery => "Identify the focused application once, without window titles or input",
    diagnostics_read => "Read redacted runtime diagnostics",
}
