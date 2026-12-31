use super::*;
use std::process::{Command, Stdio};

pub fn words(v: &V) -> String {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| format!("{key} {}\n", value.as_str().unwrap_or_default()))
        .collect()
}

fn vocabulary(text: &str) -> Result<V> {
    let mut out = serde_json::Map::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let err = locale::message("请检查词表第 {} 行", &[&(i + 1)]);
        let (k, v) = line
            .trim()
            .split_once(char::is_whitespace)
            .context(err.clone())?;
        let v = v.trim();
        ensure!(
            collections::valid_phrase(k, v)
                && !out.contains_key(k)
                && out.len() < collections::MAX_PHRASES,
            "{err}"
        );
        out.insert(k.to_owned(), json!(v));
    }
    Ok(V::Object(out))
}
fn kind(v: &V) -> &str {
    v["kind"].as_str().unwrap_or("")
}
fn parse_row(line: &str) -> V {
    let cells: Vec<_> = line.split('\t').map(str::trim).collect();
    if !(2..=3).contains(&cells.len()) {
        return V::Null;
    }
    if cells.len() == 3 && matches!(cells[0], "pinyin" | "english") {
        return json!({"kind":cells[0],"key":cells[1],"value":cells[2]});
    }
    // Accept numeric dictionary weights without treating other three-column
    // records as direct-output entries. Ranking belongs to the active engine.
    if cells.len() == 3 {
        let weight = cells[2].strip_suffix('%').unwrap_or(cells[2]);
        if cells[0] == "quick" || !weight.parse::<f64>().is_ok_and(|n| n.is_finite() && n >= 0.) {
            return V::Null;
        }
    }
    let (mut word, mut code) = (cells[0], cells[1]);
    if code.chars().all(|c| ('㐀'..='鿿').contains(&c)) {
        std::mem::swap(&mut code, &mut word);
    }
    if cells.len()==2 && inkflow_project_data::pack::valid_entry(code,word)
        && code.chars().any(|c|!c.is_ascii_alphabetic() && !"üÜ'".contains(c)) {
        return json!({"kind":"pack","key":code,"value":word});
    }
    if !code
        .chars()
        .all(|c| c.is_ascii_alphabetic() || "üÜ' ".contains(c))
    {
        return V::Null;
    }
    let key = code
        .to_lowercase()
        .replace('ü', "v")
        .replace('\'', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    // An explicit direct-output pack stores code and text only.
    json!({"kind":"pinyin","key":key,"value":word})
}
pub(super) fn import_rows(path: &Path) -> Result<Vec<V>> {
    let raw = read(path, 8 * 1024 * 1024)?;
    let mut text = raw.trim_start_matches('\u{feff}').trim_start();
    let rows: Vec<V> = if text.starts_with('[') {
        serde_json::from_str(text)?
    } else {
        if text.starts_with("---") || path.to_string_lossy().ends_with(".dict.yaml") {
            let (_, body) = text.split_once("\n...").context("缺少词表头结束行")?;
            text = body.trim_start();
        }
        text.lines()
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .map(parse_row)
            .collect()
    };
    ensure!(
        rows.len() <= collections::MAX_ENTRIES,
        "每次最多导入 10000 条"
    );
    Ok(rows)
}

pub(super) fn supported(row: &V) -> bool {
    matches!(kind(row), "pinyin" | "english")
}

impl Store {
    pub(super) fn vocabulary(&self) -> Result<V> {
        let path = self.home.join("vocabulary.txt");
        if !path.try_exists()? {
            return Ok(json!({}));
        }
        vocabulary(&read(&path, 256_000).context("无法读取 vocabulary.txt")?).context("vocabulary.txt 格式无效")
    }

    pub(super) fn run_dictionary(&self, request: V, profile: &Path) -> Result<V> {
        let root = self.active_root();
        #[cfg(windows)]
        let mut command = {
            use std::os::windows::process::CommandExt;
            let mut cmd = Command::new(root.join("InkFlow-Dict.exe"));
            cmd.creation_flags(0x08000000)
                .arg(root.join("resources"))
                .arg(profile);
            cmd
        };
        #[cfg(not(windows))]
        let mut command = {
            let mut cmd = Command::new("/usr/bin/timeout");
            cmd.arg("30")
                .arg(root.join("lib/inkflow-dict"))
                .arg(root.join("resources"))
                .arg(profile);
            cmd
        };
        let mut proc = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        serde_json::to_writer(proc.stdin.take().unwrap(), &request)?;
        let out = proc.wait_with_output()?;
        ensure!(
            out.status.success(),
            locale::message(
                "词库操作失败 {}",
                &[&String::from_utf8_lossy(&out.stderr).trim()]
            )
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    }
}
