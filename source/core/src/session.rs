//! Bind the portable session to local storage and asynchronous services.
use crate::config::{Options, Runtime};
pub use crate::events::Edit;
#[cfg(windows)]
pub use crate::events::Events;
pub use inkflow_engine::session::*;
use inkflow_project_data::pipeline::Rule;
pub type Session = inkflow_engine::session::Session<Runtime>;

pub struct Pending(inkflow_services::Pending);
impl Job for Pending {
    fn take(&self) -> Option<Result<String, &'static str>> {
        self.0.take()
    }
}
impl Host for Runtime {
    type Workers = inkflow_services::native::CandidateWorkers;
    type Pending = Pending;
    type Edit = Edit;
    fn learning_warning(&self) -> bool {
        self.learning.get().is_some_and(|db| db.warning())
    }
    fn feedback(&self, domain: String, rows: Vec<(String, String, i32)>) {
        if !self.live() && self.permits_algorithm() {
            let mut domains = self.simulated.borrow_mut();
            crate::learning::update(
                std::sync::Arc::make_mut(domains.entry(domain).or_default()),
                rows,
            );
        } else if let Some(db) = self.learning.get() {
            db.record(domain, rows)
        }
    }
    fn resources(&self) -> &inkflow_engine::resources::Resources {
        &self.resources
    }
    fn open_object(&self, entry: &serde_json::Value) -> Result<std::fs::File, i32> {
        let home = inkflow_project_data::resources::home(&self.work);
        let path = inkflow_project_data::resources::locate(&home, entry).map_err(|_| 2)?;
        std::fs::File::open(path).map_err(|_| 2)
    }
    fn modes(&self) -> &inkflow_engine::routing::Shared {
        &self.modes
    }
    fn permits_algorithm(&self) -> bool {
        self.permits_algorithm()
    }
    fn permits_candidates(&self) -> bool {
        self.live() || self.candidate_tasks
    }
    fn live(&self) -> bool {
        self.live()
    }
    fn with_options<T>(&self, read: impl FnOnce(&Options) -> T) -> Result<T, i32> {
        self.with_options(read)
    }
    fn input_options(&self, personal: bool, app: &str) -> Result<Options, i32> {
        self.input_options(personal, app)
    }
    fn still_authorized(&self, active: &Options, app: &str, private: bool) -> Result<bool, i32> {
        self.still_authorized(active, app, private)
    }
    fn preferences(
        &self,
        domain: &str,
        consistent: bool,
    ) -> std::result::Result<std::sync::Arc<std::collections::BTreeMap<(String, String), i32>>, i32>
    {
        self.read_preferences(domain, consistent)
    }
    fn bind_routes(
        &self,
        source: u64,
        stamp: u64,
        rev: &str,
        bindings: impl FnOnce() -> Vec<String>,
    ) {
        if let Some(events) = self.plugin_client() {
            events.bind_routes(source, stamp, rev, bindings)
        }
    }
    fn candidate(&self, rule: &Rule, request: String, workers: &mut Self::Workers) -> Pending {
        Pending(inkflow_services::Pending::candidate(
            self.work.clone(),
            rule,
            request,
            workers,
        ))
    }
    fn suggestion(&self, rule: &Rule, request: String) -> Pending {
        Pending(inkflow_services::Pending::suggestion(
            self.work.clone(),
            rule.owner.clone(),
            rule.source.clone(),
            request,
        ))
    }
    #[cfg(not(windows))]
    fn begin_edit(&self, source: u64, spec: &str) -> Option<Edit> {
        self.begin_edit(source, spec)
    }
    fn plugin_route(&self, source: u64, route: &str, invoke: bool) -> bool {
        self.plugin_route(source, route, invoke)
    }
    fn focus_events(&self, source: u64, app: &str) {
        self.focus_events(source, app)
    }
    fn blur_events(&self, source: u64) {
        self.blur_events(source)
    }
    fn publish(&self, source: u64, event: Event) {
        self.publish(source, event)
    }
}
