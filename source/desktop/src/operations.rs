//! Typed local CLI operations. The invoking host restricts account access.

use crate::{Store, authoring::Simulation, health, read, themes};
#[path = "management.rs"]
mod management;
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
    /// Required for scheme and plugin. Use the respective catalog revision.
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
    /// Select immediately after deployment. An update to the active ID always takes effect.
    #[serde(default)]
    activate: bool,
}

pub struct Operations(pub Store, bool);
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
            "preference_policy":{"cap":"1..255 (5), maximum count used for score","threshold":"1..255 (1)","boost":"0..20 (3)","scope":["scheme","application"]},
            "sentence":{"requires":"sentence-v1","search":"sentence","beam":"1..64 (24)","nbest":"1..beam (min(beam,8))","recall":"1..64 (16) per internal span and match type","prune_gap":"0..100 (unset), intermediate score gap outside reserved histories","word_bias":"-16..16 (0) per additional word","gain":"signed (default) | pairs (positive non-initial), bigram only","scale":"0..4 (1), bigram only","reserve":"0..beam, default ceil(beam/4), distinct histories","trigram_scale":"0..4 (1), trigram only","trigram":{"source":"data/trigram.tsv or data/<sha256>.msng","format":"MSNG v1","tsv":"before TAB previous TAB next TAB gain","metadata":["source","license","redistribute"]},"bigram":{"source":"data/bigram.tsv or data/<sha256>.msng","format":"MSNG v1","tsv":"previous TAB next TAB gain; empty previous starts sentence","metadata":["source","license","redistribute"]},"errors":["missing_required_component","invalid_sentence","invalid_scheme_algorithm"]},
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
                anyhow::ensure!(arg.version.is_none(), "插件只提供当前源码");
                s.plugin_read(arg.id.as_deref(), arg.include_assets)
            });
        }
        if matches!(arg.kind, Kind::Ui) {
            return self.read_ui(arg);
        }
        self.run(move |s| {
            let id = arg.id.ok_or_else(|| anyhow::anyhow!("缺少方案 ID"))?;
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
        if let Some(p) = arg.preset {
            anyhow::ensure!(
                arg.scheme.is_none()
                    && arg.plugins.is_none()
                    && arg.ui.is_none()
                    && arg.shortcuts.is_none(),
                "exclusive_preset"
            );
            return self
                .0
                .preset(p, arg.activate, arg.revision.as_deref(), self.1);
        }
        if self.1 {
            let mut changes = vec![];
            if let Some(plugins) = arg.plugins {
                anyhow::ensure!(
                    arg.scheme.is_none() && arg.ui.is_none() && !plugins.is_empty(),
                    "invalid_batch"
                );
                return self.0.preview_batch(
                    plugins.into_iter().map(|p| json!(p)).collect(),
                    arg.activate,
                    arg.revision.as_deref().unwrap_or_default(),
                );
            } else {
                if let Some(source) = arg.scheme {
                    let p = json!(source);
                    self.0.validate_manifest(&p)?;
                    anyhow::ensure!(
                        p["license"].is_string()
                            && crate::schemes::find(p["id"].as_str().unwrap_or_default()).is_none(),
                        "invalid_scheme"
                    );
                    anyhow::ensure!(
                        self.0.programs()?["revision"] == json!(arg.revision),
                        Failure("conflict")
                    );
                    for k in inkflow_project_data::schemes::TABLES {
                        if let Some(meta) = p.get(k) {
                            inkflow_project_data::resources::verify(&self.0.home, meta)
                                .map_err(|_| Failure("resource_error"))?;
                        }
                    }
                    let mut report=risk(&p);
                    report["routing"]=self.0.preview_scheme(p,arg.activate,&json!(arg.shortcuts))?;
                    changes.push(report);
                }
                if let Some(ui) = arg.ui {
                    anyhow::ensure!(
                        ui.theme_id.is_some() == ui.revision.is_some(),
                        Failure("invalid_request")
                    );
                    if let Some(id) = &ui.theme_id {
                        self.target(&Kind::Ui, id, ui.revision.as_deref(), false)?;
                    }
                    let files = self.0.expand_ui(themes::unpack(
                        &json!(ui.manifest),
                        json!(ui.files),
                        json!(ui.assets),
                    )?)?;
                    crate::assets::sources(&files).map_err(anyhow::Error::msg)?;
                    changes.push(json!({"ui":ui.theme_id,"script":true,"execution":"none"}));
                }
            }
            anyhow::ensure!(!changes.is_empty(), "empty_project");
            return Ok(json!({"changes":changes,"activate":arg.activate}));
        }
        self.run(move |s| {
            if let Some(plugins) = arg.plugins {
                anyhow::ensure!(arg.ui.is_none() && arg.scheme.is_none(), "插件独立发布");
                return s.change_plugins(
                    plugins
                        .into_iter()
                        .map(|p| V::Object(p.into_iter().collect()))
                        .collect(),
                    arg.activate,
                    None,
                    arg.revision.as_deref().unwrap_or_default(),
                    arg.shortcuts.map(|v| json!(v)),
                );
            }
            let mut linked = json!({});
            if let Some(d) = arg.ui {
                let files = themes::unpack(
                    &V::Object(d.manifest.into_iter().collect()),
                    serde_json::to_value(d.files)?,
                    serde_json::to_value(d.assets)?,
                )?;
                let files = s.expand_ui(files)?;
                if arg.scheme.is_none() {
                    anyhow::ensure!(
                        arg.shortcuts.is_none()
                            && arg.revision.is_none()
                            && (!arg.activate || d.theme_id.is_none()),
                        "单独发布界面请只传 ui"
                    );
                    return match (d.theme_id, d.revision) {
                        (Some(id), Some(rev)) => s.update_theme(&id, &rev, files),
                        (None, None) if !arg.activate => s.install_ui(files),
                        (None, None) => s.switch_theme(None, Some(files), true, false),
                        _ => anyhow::bail!("定向修改需要 theme_id 和 revision"),
                    };
                }
                anyhow::ensure!(
                    d.theme_id.is_some() == d.revision.is_some(),
                    "联合发布需要完整界面和匹配的版本参数"
                );
                s.check_theme(&files)?;
                linked["theme"] = json!({"id":d.theme_id,"revision":d.revision});
                linked["theme"]["files"] = files;
            }
            if let Some(keys) = arg.shortcuts {
                linked["patch"] = json!({"shortcuts":keys});
            }
            let source = arg
                .scheme
                .ok_or_else(|| anyhow::anyhow!("请提供 scheme 或 ui"))?;
            let rev = arg
                .revision
                .ok_or_else(|| anyhow::anyhow!("缺少方案目录版本"))?;
            s.apply_program(json!(source), arg.activate, &rev, &linked)
        })
    }
    pub fn project_bind(&self, arg: Binding) -> Reply {
        if self.1 {
            anyhow::ensure!(
                crate::collections::valid_app(&arg.application),
                Failure("invalid_request")
            );
            if let Some(id) = &arg.plugin_id {
                anyhow::ensure!(
                    arg.scheme.is_none() && arg.theme_id.is_none(),
                    Failure("invalid_request")
                );
                self.target(&Kind::Plugin, id, Some(&arg.revision), false)?;
            } else {
                anyhow::ensure!(arg.enabled.is_none(), Failure("invalid_request"));
                self.target(
                    &Kind::Scheme,
                    arg.scheme.as_deref().unwrap_or(""),
                    Some(&arg.revision),
                    false,
                )?;
                if let Some(id) = &arg.theme_id {
                    self.target(&Kind::Ui, id, None, false)?;
                }
            }
            let mut schemes=self.0.book()?;
            let mut plugins=self.0.plugin_book()?;
            if let Some(id)=&arg.plugin_id {
                if let Some(enabled)=arg.enabled{plugins["bindings"][&arg.application][id]=json!(enabled)}
                else if let Some(map)=plugins["bindings"][&arg.application].as_object_mut(){map.remove(id);}
            } else if arg.scheme.is_none() && arg.theme_id.is_none(){
                schemes["bindings"].as_object_mut().unwrap().remove(&arg.application);
            } else {
                let entry=&mut schemes["bindings"][&arg.application];
                if entry["scheme"]!=json!(arg.scheme){*entry=json!({"scheme":arg.scheme})}
                entry["theme"]=json!(arg.theme_id);
            }
            let routing=self.0.preview_selection(&schemes,&plugins)?;
            return Ok(
                json!({"routing":routing,"application":arg.application,"plugin":arg.plugin_id,"enabled":arg.enabled,"scheme":arg.scheme,"theme_id":arg.theme_id}),
            );
        }
        self.run(move |s| {
            if let Some(id) = arg.plugin_id {
                anyhow::ensure!(
                    arg.scheme.is_none() && arg.theme_id.is_none(),
                    "请单独绑定插件"
                );
                return s.set_plugin(
                    &id,
                    arg.enabled,
                    Some(&arg.application),
                    &arg.revision,
                    true,
                );
            }
            anyhow::ensure!(arg.enabled.is_none(), "请指定 plugin_id");
            s.bind_program(
                &arg.application,
                arg.scheme.as_deref(),
                arg.theme_id.as_deref(),
                &arg.revision,
            )
        })
    }
    pub fn project_select(&self, arg: Selection) -> Reply {
        anyhow::ensure!(
            matches!(arg.kind, Kind::Plugin) == arg.enabled.is_some(),
            Failure("invalid_request")
        );
        if self.1 {
            let mut summary=self.target(&arg.kind,&arg.id,arg.revision.as_deref(),false)?;
            if !matches!(arg.kind,Kind::Ui){
                let mut schemes=self.0.book()?;
                let mut plugins=self.0.plugin_book()?;
                if matches!(arg.kind,Kind::Scheme){schemes["selected"]=json!(arg.id)}
                else {plugins["enabled"][&arg.id]=json!(arg.enabled)}
                summary["routing"]=self.0.preview_selection(&schemes,&plugins)?;
            }
            return Ok(summary);
        }
        self.run(move |s| match arg.kind {
            Kind::Plugin => s.set_plugin(
                &arg.id,
                arg.enabled,
                None,
                arg.revision.as_deref().unwrap_or_default(),
                true,
            ),
            Kind::Ui => s.switch_theme(Some(&arg.id), None, true, false),
            Kind::Scheme => s.select_program(
                &arg.id,
                arg.revision.as_deref().unwrap_or_default(),
                false,
                true,
            ),
        })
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
        if self.1 {
            return self.target(&kind, &arg.id, Some(&arg.revision), true);
        }
        self.run(move |s| match kind {
            Kind::Plugin => s.change_plugins(vec![], false, Some(&arg.id), &arg.revision, None),
            Kind::Scheme => s.select_program(&arg.id, &arg.revision, true, true),
            Kind::Ui => s.remove_ui(&arg.id, &arg.revision),
        })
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
            return Ok(json!({"undo":v["entries"][0]}));
        }
        self.run(|s| s.undo(true))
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
    (@go $s:ident,$method:ident,$v:ident,$arg:ty)=>{$s.$method(serde_json::from_value::<$arg>($v)?)};
    (@go $s:ident,$method:ident,$v:ident)=>{{serde_json::from_value::<Empty>($v)?; $s.$method()}};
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
    project_preview Source => "Render a synthetic Rune sample",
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
    project_select Selection => "Select a scheme or interface",
    project_launch Launch => "Launch an independent Rune window",
    project_remove Removal => "Remove a project or preset",
    config_scope_test ScopeTest => "Probe dictionary scope with synthetic entries",
    history_undo => "Undo the most recent managed change",
    diagnostics_read => "Read redacted runtime diagnostics",
}
