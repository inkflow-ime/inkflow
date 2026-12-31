pub use inkflow_engine::config::{Options, PREPARING};
use inkflow_engine::routing;
use std::{cell::RefCell, path::PathBuf, sync::Arc};
type Result<T> = std::result::Result<T, i32>;
// Settings are atomically renamed by the desktop. Share a parsed vocabulary
// across contexts and never cache text from a composition in the runtime.
#[derive(PartialEq)]
struct FileStamp {
    modified: std::time::SystemTime,
    size: u64,
    #[cfg(unix)]
    inode: u64,
}
impl FileStamp {
    fn read(path: &std::path::Path) -> Result<Option<Self>> {
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(2),
        };
        if !meta.is_file() || meta.len() > inkflow_project_data::PROJECT_LIMIT {
            return Err(2);
        }
        Ok(Some(Self {
            modified: meta.modified().map_err(|_| 2)?,
            size: meta.len(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(&meta),
        }))
    }
}
/// Base-only and preview sessions never open the personal journal.
pub struct Runtime {
    pub(crate) modes: routing::Shared,
    pub(crate) work: PathBuf,
    personal: Option<PathBuf>,
    pub(crate) published: bool,
    trial: Option<Options>,
    pub(crate) candidate_tasks: bool,
    pub(crate) simulated: RefCell<
        std::collections::HashMap<String, Arc<std::collections::BTreeMap<(String, String), i32>>>,
    >,
    settings: RefCell<Option<(FileStamp, Options)>>,
    events: Option<std::sync::Arc<crate::events::Events>>,
    pub(crate) resources: inkflow_engine::resources::Resources,
    pub(crate) learning: std::cell::OnceCell<crate::learning::Learning>,
}
impl Runtime {
    #[cfg(windows)]
    pub fn notify_routes(&self, word: &'static std::sync::atomic::AtomicU32) {
        self.modes.lock().unwrap().notification = Some(word);
    }

    pub fn new(resources: PathBuf, work: PathBuf, personal: Option<PathBuf>) -> Result<Self> {
        Ok(Self {
            modes: Default::default(),
            events: personal
                .as_ref()
                .and_then(|_| crate::events::Events::start(resources.clone(), work.clone()))
                .map(std::sync::Arc::new),

            work,
            published: personal.is_some(),
            personal,
            candidate_tasks: false,
            trial: None,
            simulated: Default::default(),
            settings: Default::default(),
            learning: Default::default(),
            resources: inkflow_engine::resources::Resources::new(&resources),
        })
    }
    // A default profile switch takes effect after the current composition.
    // Removing the package or revoking its data must instead invalidate it now.
    pub(crate) fn still_authorized(
        &self,
        active: &Options,
        app: &str,
        private: bool,
    ) -> Result<bool> {
        self.with_options(|latest| {
            if private {
                return true;
            }
            // A default change alone must not discard the current composition.
            // Per-app routing and the active project's permissions still apply.
            if latest.routes["bindings"][app]["scheme"] != active.routes["bindings"][app]["scheme"]
            {
                return false;
            }
            let rules = latest.scopes.get(app).or_else(|| latest.scopes.get(""));
            if rules.map_or(!active.original.is_empty(), |current| {
                !Arc::ptr_eq(current, &active.original)
                    && !active.original.iter().all(|r| r.permitted_by(current))
            }) {
                return false;
            }
            if active.use_entries
                && ((!Arc::ptr_eq(&latest.packs, &active.packs) && latest.packs != active.packs)
                    || (!Arc::ptr_eq(&latest.vocabulary, &active.vocabulary)
                        && latest.vocabulary != active.vocabulary))
            {
                return false;
            }
            if (active.learning || active.plugin_learning) && !latest.learning {
                return false;
            }
            if !active.project.is_empty() && !Arc::ptr_eq(&active.routes, &latest.routes) {
                if latest.routes["sharing"][&active.project]
                    != active.routes["sharing"][&active.project]
                {
                    return false;
                }
                if inkflow_project_data::schemes::CATALOG
                    .profiles
                    .contains_key(&active.project)
                {
                    return true;
                }
                let previous = &active.routes["items"][&active.project];
                let current = &latest.routes["items"][&active.project];
                // Pin ordinary upgrades until completion. Removal, permission changes
                // and revoked access must invalidate a live session immediately.
                if let Ok(values) = inkflow_project_data::schemes::effective_values(
                    current,
                    &latest.routes["bindings"][app]["values"],
                ) {
                    for (key, spec) in current["options"].as_object().into_iter().flatten() {
                        if active.values[key] == true
                            && values[key] == false
                            && matches!(spec["target"].as_str(), Some("preferences" | "creation"))
                        {
                            return false;
                        }
                    }
                }
                if latest.routes["installs"][&active.project]
                    != active.routes["installs"][&active.project]
                    || current.is_null()
                    || previous["learning_version"] != current["learning_version"]
                    || previous["preference"]["scope"] != current["preference"]["scope"]
                    || previous["allow_temporary"] == true && current["allow_temporary"] != true
                    || previous["executable"] == true && current["executable"] != true
                    || previous["create_words"] == true && current["create_words"] != true
                    || previous["use_entries"] != false && current["use_entries"] == false
                    || active.learning && current["personal"] == false
                {
                    return false;
                }
            }
            true
        })
    }
    pub(crate) fn permits_algorithm(&self) -> bool {
        self.live() || self.trial.is_some()
    }
    pub(crate) fn live(&self) -> bool {
        self.personal.is_some()
    }
    pub fn trial(resources: PathBuf, work: PathBuf, input: &str, tasks: bool) -> Result<Self> {
        let mut rt = Self::new(resources, work, None)?;
        let opt = Options::parse(input, false).ok_or(2)?;
        rt.candidate_tasks = tasks;
        if !tasks
            && opt
                .scopes
                .values()
                .any(|rules| rules.iter().any(|r| r.scripted()))
            || !opt.vocabulary.is_empty()
        {
            return Err(2);
        }
        rt.trial = Some(opt);
        Ok(rt)
    }
    pub fn options(&self) -> Result<Options> {
        self.with_options(Clone::clone)
    }
    pub(crate) fn with_options<T>(&self, read: impl FnOnce(&Options) -> T) -> Result<T> {
        if let Some(opt) = &self.trial {
            return Ok(read(opt));
        }
        let preview = !self.published;
        let home = inkflow_project_data::resources::home(&self.work);
        let path = if preview {
            self.work.join("input.conf")
        } else {
            home.join(inkflow_project_data::CATALOG)
        };
        let mut cache = self.settings.borrow_mut();
        let Some(stamp) = FileStamp::read(&path)? else {
            cache.take();
            return Ok(read(&Options::initial_defaults()));
        };
        if let Some((previous, value)) = cache.as_ref()
            && *previous == stamp
        {
            return Ok(read(value));
        }
        let text = std::fs::read_to_string(&path).map_err(|_| 2)?;
        let mut revision = String::new();
        let text = if preview {
            text
        } else {
            let (rev, _, body) =
                inkflow_project_data::parse_snapshot(&text, None).map_err(|_| 2)?;
            revision = rev;

            let mut input =
                inkflow_project_data::pipeline::read_input(&home, &body).map_err(|_| 2)?;
            for line in body
                .lines()
                .filter(|s| s.starts_with("pipeline=") || s.starts_with("extensions="))
            {
                input.push_str(line);
                input.push('\n');
            }
            input
        };
        let mut options = Options::parse(&text, preview).ok_or(2)?;
        options.revision = Arc::new(revision);
        let next = read(&options);
        *cache = Some((stamp, options));
        Ok(next)
    }
    pub fn plugin_client(&self) -> Option<std::sync::Arc<crate::events::Events>> {
        self.events.clone()
    }
    #[cfg(not(windows))]
    pub(crate) fn begin_edit(&self, source: u64, spec: &str) -> Option<crate::events::Edit> {
        self.events.as_ref()?.begin_edit(source, spec)
    }
    pub fn plugin_route(&self, source: u64, route: &str, invoke: bool) -> bool {
        self.events
            .as_ref()
            .is_some_and(|e| e.route(source, route, invoke))
    }
    pub fn focus_events(&self, source: u64, app: &str) {
        // The same effective scheme used by the editor drives prefetch.
        if self.live() {
            let _ = self.with_options(|o| o.prefetch(app, self));
        }
        if let Some(bus) = &self.events {
            bus.focus(source, app);
        }
    }
    pub fn blur_events(&self, source: u64) {
        if let Some(bus) = &self.events {
            bus.blur(source);
        }
    }
    pub fn publish(&self, source: u64, event: crate::events::Event) {
        if let Some(bus) = &self.events {
            bus.publish(source, event);
        }
    }

    pub(crate) fn input_options(&self, personal_allowed: bool, app: &str) -> Result<Options> {
        self.options()?
            .effective(personal_allowed, app, self.live() || self.trial.is_some())
    }
    pub(crate) fn read_preferences(
        &self,
        domain: &str,
        consistent: bool,
    ) -> Result<Arc<std::collections::BTreeMap<(String, String), i32>>> {
        if self.trial.is_some() {
            return Ok(self
                .simulated
                .borrow()
                .get(domain)
                .cloned()
                .unwrap_or_default());
        }
        let Some(root) = &self.personal else {
            return Ok(Default::default());
        };
        self.learning
            .get_or_init(|| crate::learning::Learning::start(root.join("input-v1")))
            .read(domain, consistent)
            .ok_or(PREPARING)
    }
}
