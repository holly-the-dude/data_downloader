use crate::{state, storage::Drive};
use serde::{Deserialize, Serialize};
use std::fs;
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Receipt {
    pub filename: String,
    pub title: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Default, Serialize)]
pub struct Status {
    pub downloads: Vec<Receipt>,
    pub pending: Option<Receipt>,
    pub active: Option<Receipt>,
    pub error: String,
}
fn valid(record: &Receipt) -> bool {
    record.filename.ends_with("-latest.osm.pbf")
        && crate::storage::safe_filename(&record.filename).is_ok()
        && crate::sources::checksum(&record.sha256, 64)
        && record.size > 0
}
pub fn status(drive: &Drive) -> Status {
    let mut result = Status::default();
    if let Ok(path) = drive.target("maps/osm") {
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.ends_with("-latest.osm.pbf.json") {
                    if let Ok(record) = state::read::<Receipt>(drive, &format!("maps/osm/{name}")) {
                        if valid(&record)
                            && drive
                                .target(&format!("maps/osm/{}", record.filename))
                                .ok()
                                .and_then(|p| fs::metadata(p).ok())
                                .is_some_and(|m| m.is_file() && m.len() == record.size)
                        {
                            result.downloads.push(record);
                        }
                    }
                }
            }
        }
    }
    result.downloads.sort_by(|a, b| a.filename.cmp(&b.filename));
    result.pending = state::read::<Receipt>(drive, "maps/osm/routing-pending.json")
        .ok()
        .filter(valid);
    result.active = state::read::<Receipt>(drive, "maps/osm/routing-active.json")
        .ok()
        .filter(valid);
    result.error = drive
        .target("maps/osm/routing-error.txt")
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default()
        .chars()
        .take(4096)
        .collect();
    result
}
pub fn record(drive: &Drive, receipt: &Receipt) -> Result<(), String> {
    if !valid(receipt) {
        return Err("Invalid routing receipt".into());
    }
    state::write(
        drive,
        &format!("maps/osm/{}.json", receipt.filename),
        receipt,
    )
}
pub fn select(drive: &Drive, filename: Option<String>) -> Result<(), String> {
    let root = drive.target("maps/osm")?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let lock = drive.target("maps/osm/.routing.lock")?;
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock)
        .map_err(|e| e.to_string())?;
    fs2::FileExt::try_lock_exclusive(&file).map_err(|e| e.to_string())?;
    if let Some(filename) = filename {
        let receipt = status(drive)
            .downloads
            .into_iter()
            .find(|r| r.filename == filename)
            .ok_or("Choose a verified downloaded routing region")?;
        if drive.snapshot().available < receipt.size {
            return Err("Keep space for the active routing copy on the Library".into());
        }
        state::write(drive, "maps/osm/routing-pending.json", &receipt)?;
    } else {
        let path = drive.target("maps/osm/routing-pending.json")?;
        if path.exists() {
            fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    let path = drive.target("maps/osm/routing-error.txt")?;
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatible_pending_receipt_and_missing_file_protection() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("wiki")).unwrap();
        fs::create_dir(root.path().join("maps")).unwrap();
        let drive = Drive::open(root.path()).unwrap();
        let receipt = Receipt {
            filename: "colorado-latest.osm.pbf".into(),
            title: "Colorado".into(),
            size: 4,
            sha256: "a".repeat(64),
        };
        record(&drive, &receipt).unwrap();
        assert!(select(&drive, Some(receipt.filename.clone())).is_err());
        fs::write(
            drive.target("maps/osm/colorado-latest.osm.pbf").unwrap(),
            b"test",
        )
        .unwrap();
        select(&drive, Some(receipt.filename.clone())).unwrap();
        assert_eq!(status(&drive).pending.unwrap().filename, receipt.filename);
        select(&drive, None).unwrap();
        assert!(status(&drive).pending.is_none());
    }
}
