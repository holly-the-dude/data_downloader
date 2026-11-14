//! The desktop uses the same upstream catalogs and USB layout as the Pi app.
use crate::{
    catalog::{self, Item},
    storage::safe_filename,
};
use percent_encoding::percent_decode_str;
use reqwest::{blocking::Client, Url};
use roxmltree::{Document, Node};
use scraper::{Html, Selector};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const SOURCES: [&str; 5] = ["maps", "streetzim", "routing", "wiki", "survivor"];
const KIWIX: &str = "https://library.kiwix.org/catalog/v2/entries";
const ROUTING: &str = "https://download.geofabrik.de/north-america/us.html";
const SURVIVOR: &str = "https://www.survivorlibrary.com/index.php/main-category-index/";
fn text(node: Node<'_, '_>, tag: &str) -> String {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
        .and_then(|n| n.text())
        .unwrap_or("")
        .trim()
        .to_owned()
}
fn clean(text: &str) -> String {
    Html::parse_fragment(text)
        .root_element()
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn checksum(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn folder(source: &str) -> Result<&'static str, String> {
    match source {
        "maps" => Ok("maps/pmtiles"),
        "wiki" | "streetzim" => Ok("wiki"),
        "routing" => Ok("maps/osm"),
        "survivor" => Ok("library"),
        _ => Err("Unknown content source".into()),
    }
}
fn filename(url: &Url) -> Result<String, String> {
    let name = percent_decode_str(url.path().rsplit('/').next().unwrap_or(""))
        .decode_utf8()
        .map_err(|e| e.to_string())?
        .into_owned();
    safe_filename(&name)?;
    Ok(name)
}
pub fn item(source: &str, url: &str, title: &str) -> Result<Item, String> {
    let parsed = Url::parse(url).map_err(|e| e.to_string())?;
    let filename = filename(&parsed)?;
    let suffix = if source == "survivor" {
        filename
            .get(..filename.len().saturating_sub(4))
            .ok_or("Invalid ZIP name")?
    } else {
        &filename
    };
    let row = Item {
        id: format!("{:x}", Sha256::digest(url.as_bytes())),
        source: source.into(),
        destination: format!("{}/{suffix}", folder(source)?),
        title: if title.is_empty() {
            filename.clone()
        } else {
            clean(title)
        },
        filename,
        url: url.into(),
        ..Item::default()
    };
    validate(&row)?;
    Ok(row)
}
pub fn validate(row: &Item) -> Result<(), String> {
    let url = Url::parse(&row.url).map_err(|e| e.to_string())?;
    if url.scheme() != "https"
        || url.username() != ""
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Unsafe content URL".into());
    }
    let host = url.host_str().unwrap_or("");
    let accepted = match row.source.as_str() {
        "maps" => {
            host == "media.githubusercontent.com"
                && url
                    .path()
                    .starts_with("/media/Pendia/Project-N.O.M.A.D-Maps/")
                && url.path().ends_with(".pmtiles")
        }
        "wiki" => {
            [
                "download.kiwix.org",
                "lb.download.kiwix.org",
                "lbo.download.kiwix.org",
            ]
            .contains(&host)
                && url.path().starts_with("/zim/")
                && url.path().ends_with(".zim")
                && url.path().split('/').count() == 4
        }
        "streetzim" => {
            host == "archive.org"
                && url.path().starts_with("/download/streetzim-")
                && url.path().ends_with(".zim")
                && url.path().split('/').count() == 4
        }
        "routing" => {
            host == "download.geofabrik.de"
                && url.path().starts_with("/north-america/us/")
                && url.path().ends_with("-latest.osm.pbf")
                && url.path().split('/').count() == 4
        }
        "survivor" => {
            ["www.survivorlibrary.com", "survivorlibrary.com"].contains(&host)
                && url.path().to_ascii_lowercase().ends_with(".zip")
        }
        _ => false,
    };
    if !accepted || filename(&url)? != row.filename {
        return Err("Content URL does not match a supported source".into());
    }
    let name = if row.source == "survivor" {
        row.filename
            .get(..row.filename.len().saturating_sub(4))
            .ok_or("Invalid ZIP name")?
    } else {
        &row.filename
    };
    safe_filename(name)?;
    if row.destination != format!("{}/{name}", folder(&row.source)?)
        || row.id != format!("{:x}", Sha256::digest(row.url.as_bytes()))
    {
        return Err("Invalid content destination or ID".into());
    }
    Ok(())
}
fn links(html: &str, base: &str) -> Vec<(String, String)> {
    let Ok(base) = Url::parse(base) else {
        return vec![];
    };
    Html::parse_document(html)
        .select(&Selector::parse("a[href]").unwrap())
        .filter_map(|a| {
            let mut url = base.join(a.value().attr("href")?).ok()?;
            if ["www.survivorlibrary.com", "survivorlibrary.com"]
                .contains(&url.host_str().unwrap_or(""))
            {
                url.set_scheme("https").ok()?;
            }
            Some((url.to_string(), a.text().collect::<Vec<_>>().join(" ")))
        })
        .collect()
}
pub fn parse_zims(xml: &str) -> Result<(Vec<Item>, usize, usize, usize), String> {
    let doc = Document::parse(xml).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "feed"
        || root.tag_name().namespace() != Some("http://www.w3.org/2005/Atom")
    {
        return Err("Expected Kiwix OPDS feed".into());
    }
    let entries: Vec<_> = root
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "entry")
        .collect();
    let mut rows = Vec::new();
    for entry in &entries {
        for link in entry.children().filter(|n| {
            n.is_element()
                && n.tag_name().name() == "link"
                && n.attribute("type") == Some("application/x-zim")
        }) {
            let href = link
                .attribute("href")
                .unwrap_or("")
                .trim_end_matches(".meta4");
            let Ok(mut row) = item("wiki", href, &text(*entry, "title")) else {
                continue;
            };
            row.size = link.attribute("length").unwrap_or("").parse().unwrap_or(0);
            row.size_is_approximate = true;
            row.description = clean(&text(*entry, "summary"));
            row.languages = text(*entry, "language")
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            row.category = text(*entry, "category").to_lowercase();
            if row.category.is_empty() {
                row.category = text(*entry, "tags")
                    .split(';')
                    .find_map(|tag| tag.strip_prefix("_category:"))
                    .unwrap_or("")
                    .to_owned();
            }
            let directory = Url::parse(href)
                .unwrap()
                .path()
                .split('/')
                .nth(2)
                .unwrap_or("other")
                .to_owned();
            if row.category.is_empty() || directory == "maps" {
                row.category = directory;
            }
            row.date = text(*entry, "updated").chars().take(10).collect();
            row.flavour = text(*entry, "flavour");
            rows.push(row);
            break;
        }
    }
    Ok((
        rows,
        entries.len(),
        text(root, "totalResults")
            .parse()
            .map_err(|_| "Missing Kiwix totalResults")?,
        text(root, "startIndex")
            .parse()
            .map_err(|_| "Missing Kiwix startIndex")?,
    ))
}
pub fn parse_street(html: &str) -> Result<Vec<Item>, String> {
    let doc = Html::parse_document(html);
    let mut rows = BTreeMap::new();
    for card in doc.select(&Selector::parse(".map-card").unwrap()) {
        let field = |class: &str| {
            card.select(&Selector::parse(class).unwrap())
                .flat_map(|n| n.text())
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_owned()
        };
        for a in card.select(&Selector::parse("a[href]").unwrap()) {
            if let Ok(mut row) = item(
                "streetzim",
                a.value().attr("href").unwrap_or(""),
                &field(".map-card-title"),
            ) {
                row.description = format!("{} {}", field(".map-card-desc"), field(".map-badge"));
                row.category = "maps".into();
                row.size_is_approximate = true;
                let size = field(".map-card-size");
                let parts: Vec<_> = size.split_whitespace().collect();
                if parts.len() == 2 {
                    if let (Ok(n), Some(power)) = (
                        parts[0].parse::<f64>(),
                        ["KB", "MB", "GB", "TB"]
                            .iter()
                            .position(|unit| *unit == parts[1]),
                    ) {
                        row.size = (n * 1024f64.powi(power as i32 + 1)) as u64;
                    }
                }
                rows.insert(row.id.clone(), row);
            }
        }
    }
    Ok(rows.into_values().collect())
}
pub fn discover(source: &str, mut publish: impl FnMut(Vec<Item>)) -> Result<Vec<String>, String> {
    let client = catalog::client_for(if source == "survivor" { SURVIVOR } else { "" })?;
    let fetch = |url: &str| catalog::metadata(&client, url, 8 * 1024 * 1024);
    let mut warnings = Vec::new();
    match source {
        "maps" => {
            let (rows, errors) = catalog::discover()?;
            publish(rows);
            warnings = errors;
        }
        "wiki" => {
            let mut start = 0;
            for _ in 0..100 {
                let (rows, count, total, offset) =
                    parse_zims(&fetch(&format!("{KIWIX}?count=500&start={start}"))?)?;
                if offset != start || (count == 0 && start < total) {
                    return Err("Kiwix catalog pagination did not advance".into());
                }
                publish(rows);
                start += count;
                if start >= total {
                    return Ok(warnings);
                }
            }
            return Err("Kiwix catalog exceeded the page limit".into());
        }
        "streetzim" => publish(parse_street(&fetch("https://streetzim.web.app/")?)?),
        "routing" => {
            let mut rows = BTreeMap::new();
            for (url, _) in links(&fetch(ROUTING)?, ROUTING) {
                if let Ok(mut row) = item("routing", &url, "") {
                    row.title = row
                        .filename
                        .trim_end_matches("-latest.osm.pbf")
                        .replace('-', " ");
                    rows.insert(row.id.clone(), row);
                }
            }
            publish(rows.into_values().collect());
        }
        "survivor" => {
            let mut categories = BTreeMap::new();
            for (url, title) in links(&fetch(SURVIVOR)?, SURVIVOR) {
                let parsed = Url::parse(&url).map_err(|e| e.to_string())?;
                if ["www.survivorlibrary.com", "survivorlibrary.com"]
                    .contains(&parsed.host_str().unwrap_or(""))
                    && parsed.path().starts_with("/index.php/library-")
                    && parsed.query().is_none()
                    && parsed.fragment().is_none()
                {
                    categories.insert(url, title);
                }
            }
            if categories.is_empty() {
                return Err("No Survivor Library category pages found".into());
            }
            let pending = std::sync::Mutex::new(
                categories
                    .into_iter()
                    .collect::<std::collections::VecDeque<_>>(),
            );
            let (sender, receiver) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    let pending = &pending;
                    let sender = sender.clone();
                    let client = client.clone();
                    scope.spawn(move || loop {
                        let next = pending.lock().unwrap().pop_front();
                        let Some((url, title)) = next else {
                            break;
                        };
                        let result =
                            catalog::metadata(&client, &url, 8 * 1024 * 1024).map(|html| {
                                links(&html, &url)
                                    .into_iter()
                                    .filter_map(|(url, _)| item("survivor", &url, &title).ok())
                                    .collect::<Vec<_>>()
                            });
                        if sender.send((title, result)).is_err() {
                            break;
                        }
                    });
                }
                drop(sender);
                for (title, result) in receiver {
                    match result {
                        Ok(rows) => publish(rows),
                        Err(error) => warnings.push(format!("{title}: {error}")),
                    }
                }
            });
        }
        _ => return Err("Unknown content source".into()),
    }
    Ok(warnings)
}
fn exact_size(client: &Client, url: &str) -> Result<u64, String> {
    if let Ok(response) = client.head(url).send().and_then(|r| r.error_for_status()) {
        if let Some(size) = response.content_length().filter(|size| *size > 0) {
            return Ok(size);
        }
    }
    let response = client
        .get(url)
        .header("Range", "bytes=0-0")
        .send()
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?;
    response
        .headers()
        .get("Content-Range")
        .and_then(|s| s.to_str().ok())
        .and_then(|s| s.rsplit('/').next())
        .and_then(|s| s.parse().ok())
        .or_else(|| response.content_length())
        .filter(|n| *n > 0)
        .ok_or("The source did not advertise an exact file size".into())
}
pub fn resolve(row: &mut Item) -> Result<(), String> {
    validate(row)?;
    let client = catalog::client_for(&row.url)?;
    match row.source.as_str() {
        "wiki" => {
            let xml = catalog::metadata(&client, &format!("{}.meta4", row.url), 1024 * 1024)?;
            let doc = Document::parse(&xml).map_err(|e| e.to_string())?;
            if doc.root_element().tag_name().namespace() != Some("urn:ietf:params:xml:ns:metalink")
            {
                return Err("Expected Kiwix Metalink metadata".into());
            }
            let files: Vec<_> = doc
                .descendants()
                .filter(|n| {
                    n.is_element()
                        && n.tag_name().name() == "file"
                        && n.attribute("name") == Some(&row.filename)
                })
                .collect();
            if files.len() != 1 {
                return Err("Kiwix metadata does not identify this file".into());
            }
            row.size = text(files[0], "size")
                .parse()
                .map_err(|_| "Invalid ZIM size")?;
            row.sha256 = files[0]
                .children()
                .find(|n| {
                    n.is_element()
                        && n.tag_name().name() == "hash"
                        && n.attribute("type") == Some("sha-256")
                })
                .and_then(|n| n.text())
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if !checksum(&row.sha256, 64) {
                return Err("ZIM metadata has no valid SHA-256".into());
            }
        }
        "streetzim" => {
            let url = Url::parse(&row.url).unwrap();
            let identifier = url.path().split('/').nth(2).unwrap();
            let metadata: serde_json::Value = serde_json::from_str(&catalog::metadata(
                &client,
                &format!("https://archive.org/metadata/{identifier}"),
                8 * 1024 * 1024,
            )?)
            .map_err(|e| e.to_string())?;
            let matches: Vec<_> = metadata["files"]
                .as_array()
                .ok_or("Archive metadata has no files")?
                .iter()
                .filter(|f| f["name"].as_str() == Some(&row.filename))
                .collect();
            if matches.len() != 1 {
                return Err("Archive metadata does not identify this file".into());
            }
            row.size = matches[0]["size"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .or_else(|| matches[0]["size"].as_u64())
                .ok_or("Invalid StreetZim size")?;
            row.md5 = matches[0]["md5"].as_str().unwrap_or("").to_lowercase();
            if !checksum(&row.md5, 32) {
                return Err("StreetZim metadata has no valid MD5".into());
            }
        }
        "routing" => {
            row.size = exact_size(&client, &row.url)?;
            row.md5 = catalog::metadata(&client, &format!("{}.md5", row.url), 1024)?
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_lowercase();
            if !checksum(&row.md5, 32) {
                return Err("Routing metadata has no valid MD5".into());
            }
        }
        "survivor" => row.size = exact_size(&client, &row.url)?,
        "maps" => {
            if !checksum(&row.sha256, 64) {
                return Err("Map has no valid SHA-256".into());
            }
        }
        _ => return Err("Unknown source".into()),
    }
    if row.size == 0 {
        return Err("Invalid zero-length download".into());
    }
    row.size_is_approximate = false;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsafe_metadata_cannot_choose_destinations() {
        assert!(item("wiki", "https://evil.test/zim/wiki/a.zim", "").is_err());
        assert!(item(
            "wiki",
            "https://download.kiwix.org/zim/wiki/%2fescape.zim",
            ""
        )
        .is_err());
        let mut row = item("wiki", "https://download.kiwix.org/zim/wiki/a.zim", "").unwrap();
        row.destination = "../outside".into();
        assert!(validate(&row).is_err());
    }
    #[test]
    fn opds_preserves_filters_and_pagination() {
        let xml = r#"<feed xmlns="http://www.w3.org/2005/Atom"><totalResults>1</totalResults><startIndex>0</startIndex><entry><title>Test ZIM</title><language>eng,fra</language><summary>Books</summary><link type="application/x-zim" length="1024" href="https://download.kiwix.org/zim/maps/test.zim.meta4"/></entry></feed>"#;
        let (rows, count, total, start) = parse_zims(xml).unwrap();
        assert_eq!((count, total, start), (1, 1, 0));
        assert_eq!(rows[0].category, "maps");
        assert_eq!(rows[0].languages, vec!["eng", "fra"]);
    }
}
