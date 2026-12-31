//! Host build adapter for the same requests accepted by the CLI.
use inkflow_lexicon::compiler::{Request, compile};
fn main() -> anyhow::Result<()> {
    let requests: Vec<Request> = serde_json::from_reader(std::io::stdin().lock())?;
    let results = requests
        .into_iter()
        .map(compile)
        .collect::<anyhow::Result<Vec<_>>>()?;
    serde_json::to_writer(std::io::stdout().lock(), &results)?;
    Ok(())
}
