//! Bundled streaming recognizer. Uses the same stdio protocol as third-party workers.
mod decoder;
use decoder::Decoder;
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

fn main() {
    if serve().is_none() {
        std::process::exit(1)
    }
}
fn serve() -> Option<()> {
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let cache = std::cell::OnceCell::new();
    let mut stream = None;
    loop {
        let mut line = String::new();
        if stdin.by_ref().take(1 << 20).read_line(&mut line).ok()? == 0 {
            return Some(());
        }
        let request: Value = serde_json::from_str(&line).ok()?;
        let size = usize::try_from(request["bytes"].as_u64()?).ok()?;
        if size > 48 << 20 || size % 4 != 0 {
            return None;
        }
        let mut bytes = vec![0; size];
        stdin.read_exact(&mut bytes).ok()?;
        let params = &request["params"];
        let result = match request["method"].as_str()? {
            "initialize" => json!({"protocol":1}),
            "feed" | "finish" => {
                let finish = request["method"] == "finish";
                if stream.is_none() {
                    cache.set(decoder::Model::load(&params["model"])?).ok()?;
                    stream = Some(Decoder::open(cache.get()?)?);
                }
                let decoder = stream.as_mut()?;
                let rate = u32::try_from(params["rate"].as_u64()?).ok()?;
                if !(8000..=192000).contains(&rate) {
                    return None;
                }
                let samples = if finish {
                    vec![0.; rate as usize * 12 / 10]
                } else {
                    bytes
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                        .collect()
                };
                decoder.feed(rate, &samples, finish)?;
                json!(decoder.text)
            }
            _ => return None,
        };
        writeln!(
            stdout,
            "{}",
            json!({"jsonrpc":"2.0","id":request["id"],"result":result})
        )
        .ok()?;
        stdout.flush().ok()?;
    }
}
