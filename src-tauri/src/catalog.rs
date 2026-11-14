use crate::storage::safe_filename;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, time::Duration};

const MAPS_API: &str =
    "https://api.github.com/repos/Pendia/Project-N.O.M.A.D-Maps/contents/pmtiles";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub filename: String,
    pub title: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub destination: String,
    pub source: String,
    pub md5: String,
    pub description: String,
    pub languages: Vec<String>,
    pub category: String,
    pub date: String,
    pub flavour: String,
    pub size_is_approximate: bool,
}

pub fn client() -> Result<Client, String> {
    client_for("")
}
pub fn client_for(url: &str) -> Result<Client, String> {
    // Blocking ClientBuilder applies this timeout to each blocking operation;
    // unlike RequestBuilder::timeout it does not set a total transfer deadline.
    let builder = Client::builder()
        .https_only(true)
        .user_agent("Library-USB-Downloader/0.1")
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60));
    let survivor = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|host| {
            ["www.survivorlibrary.com", "survivorlibrary.com"].contains(&host.as_str())
        });
    // This IIS endpoint resets rustls handshakes; use the OS TLS backend for
    // this host only. Certificate/hostname validation remains enabled.
    let builder = if survivor {
        builder.use_native_tls()
    } else {
        builder
    };
    builder.build().map_err(|e| e.to_string())
}
pub fn request_error(error: reqwest::Error) -> String {
    use std::error::Error;
    let mut messages = vec![error.to_string()];
    let mut cause = error.source();
    for _ in 0..8 {
        let Some(error) = cause else {
            break;
        };
        messages.push(error.to_string());
        cause = error.source();
    }
    messages.join(": ")
}

pub fn metadata(client: &Client, url: &str, limit: u64) -> Result<String, String> {
    let mut text = String::new();
    client
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .map_err(request_error)?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .take(limit + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() as u64 > limit {
        return Err("Source metadata exceeds the size limit.".into());
    }
    Ok(text)
}

pub fn parse_pointer(pointer: &str) -> Result<(u64, String), String> {
    if !pointer.starts_with("version https://git-lfs.github.com/spec/v1\n") {
        return Err("Expected Git LFS checksum metadata.".into());
    }
    let digest = pointer
        .lines()
        .find_map(|l| l.strip_prefix("oid sha256:"))
        .unwrap_or("");
    let size = pointer
        .lines()
        .find_map(|l| l.strip_prefix("size "))
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|s| *s > 0)
        .ok_or("Invalid map size.")?;
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid map SHA-256 metadata.".into());
    }
    Ok((size, digest.to_ascii_lowercase()))
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    download_url: Option<String>,
}

// Only expose entries with upstream SHA-256, so every offered map can be verified.
pub fn discover() -> Result<(Vec<Item>, Vec<String>), String> {
    let client = client()?;
    let entries: Vec<Entry> = serde_json::from_str(&metadata(&client, MAPS_API, 8 * 1024 * 1024)?)
        .map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    for entry in entries
        .into_iter()
        .filter(|e| e.kind == "file" && e.name.ends_with(".pmtiles"))
    {
        let result = (|| {
            safe_filename(&entry.name)?;
            let url = entry.download_url.ok_or("Map has no download URL.")?;
            if !url.starts_with("https://raw.githubusercontent.com/Pendia/Project-N.O.M.A.D-Maps/")
            {
                return Err("Unexpected map metadata host.".into());
            }
            let (size, sha256) = parse_pointer(&metadata(&client, &url, 2048)?)?;
            let url = url.replacen(
                "https://raw.githubusercontent.com/",
                "https://media.githubusercontent.com/media/",
                1,
            );
            Ok::<_, String>(Item {
                id: format!("{:x}", Sha256::digest(url.as_bytes())),
                title: entry
                    .name
                    .trim_end_matches(".pmtiles")
                    .replace(['_', '-'], " "),
                destination: format!("maps/pmtiles/{}", entry.name),
                filename: entry.name.clone(),
                url,
                size,
                sha256,
                source: "maps".into(),
                ..Item::default()
            })
        })();
        match result {
            Ok(item) => items.push(item),
            Err(e) => warnings.push(format!("{}: {e}", entry.name)),
        }
    }
    items.sort_by(|a, b| a.filename.cmp(&b.filename));
    if items.is_empty() {
        return Err(format!(
            "No checksum-backed maps found. {}",
            warnings.join("; ")
        ));
    }
    Ok((items, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_lfs_metadata() {
        let digest = "a".repeat(64);
        assert_eq!(
            parse_pointer(&format!(
                "version https://git-lfs.github.com/spec/v1\noid sha256:{digest}\nsize 12345\n"
            ))
            .unwrap(),
            (12345, digest)
        );
        for pointer in [
            "<html>error</html>",
            "version https://git-lfs.github.com/spec/v1\noid sha256:no\nsize 1\n",
        ] {
            assert!(parse_pointer(pointer).is_err());
        }
    }
}
