use std::fs;

/// Reuse the service client's TLS/redirect policy. The caller verifies the
/// expected digest before publishing the temporary file into the object store.
pub fn fetch(url: &str, size: u64, out: &mut fs::File) -> Result<(), &'static str> {
    use std::{io::Write, time::Duration};
    let url = reqwest::Url::parse(url).map_err(|_| "invalid_url")?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err("invalid_url");
    }
    let client = super::CLIENT.as_ref().ok_or("http_unavailable")?;
    super::POOL
        .as_ref()
        .ok_or("runtime_unavailable")?
        .block_on(async {
            let mut res = client
                .get(url)
                .timeout(Duration::from_secs(300))
                .send()
                .await
                .map_err(|_| "resource_download")?;
            if !res.status().is_success() {
                return Err("resource_status");
            }
            let mut left = size;
            while let Some(data) = res.chunk().await.map_err(|_| "resource_download")? {
                left = left.checked_sub(data.len() as u64).ok_or("resource_size")?;
                out.write_all(&data).map_err(|_| "resource_write")?;
            }
            if left != 0 {
                return Err("resource_size");
            }
            Ok(())
        })
}
