pub use inkflow_project_data::schemes::CATALOG;
pub fn find(id: &str) -> Option<&'static serde_json::Value> {
    CATALOG.profiles.get(id)
}
