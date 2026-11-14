use crate::{
    catalog::{self, Item},
    sources, state,
    storage::{self, Drive},
};
use md5::Md5;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Default, Serialize, Deserialize)]
struct Partial {
    url: String,
    size: u64,
    sha256: String,
    md5: String,
    etag: String,
    modified: String,
}
pub struct Verified {
    pub file: tempfile::NamedTempFile,
    pub item: Item,
    pub sha256: String,
}
pub fn signature(file: &mut File, source: &str) -> Result<(), String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut header = [0u8; 8];
    file.read_exact(&mut header).map_err(|e| e.to_string())?;
    match source {
        "maps" if &header != b"PMTiles\x03" => {
            return Err("Downloaded file is not PMTiles version 3".into())
        }
        "wiki" | "streetzim" if &header[..4] != b"ZIM\x04" => {
            return Err("Downloaded file is not a ZIM archive".into())
        }
        "routing" => {
            let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
            if size == 0 || size > 65536 {
                return Err("Invalid OSM PBF header length".into());
            }
            file.seek(SeekFrom::Start(4)).map_err(|e| e.to_string())?;
            let mut block = vec![0; size];
            file.read_exact(&mut block).map_err(|e| e.to_string())?;
            if !block.windows(11).any(|w| w == b"\x0a\x09OSMHeader") {
                return Err("Downloaded file is not an OSM PBF extract".into());
            }
        }
        _ => {}
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn valid_range(value: &str, start: u64, size: u64) -> bool {
    let Some(value) = value.strip_prefix("bytes ") else {
        return false;
    };
    let Some((range, total)) = value.split_once('/') else {
        return false;
    };
    let Some((first, last)) = range.split_once('-') else {
        return false;
    };
    first.parse::<u64>().ok() == Some(start)
        && last.parse::<u64>().ok() == size.checked_sub(1)
        && total.parse::<u64>().ok() == Some(size)
}
pub fn fetch(
    drive: &Drive,
    mut row: Item,
    mut check: impl FnMut() -> Result<(), String>,
    mut progress: impl FnMut(u64, u64, &str),
) -> Result<Verified, String> {
    check()?;
    progress(0, row.size, "resolving");
    sources::resolve(&mut row)?;
    check()?;
    let relative = format!(".library-downloader/partials/{}.part", row.id);
    let metadata = format!(".library-downloader/partials/{}.json", row.id);
    let path = drive.target(&relative)?;
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    drive.target(&relative)?;
    let previous = state::read::<Partial>(drive, &metadata).unwrap_or_default();
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let mut offset = file.metadata().map_err(|e| e.to_string())?.len();
    let same = previous.url == row.url
        && previous.size == row.size
        && previous.sha256 == row.sha256
        && previous.md5 == row.md5;
    let validator = if !previous.etag.is_empty() && !previous.etag.starts_with("W/") {
        &previous.etag
    } else {
        &previous.modified
    };
    if !same
        || offset > row.size
        || (offset > 0 && row.sha256.is_empty() && row.md5.is_empty() && validator.is_empty())
    {
        file.set_len(0).map_err(|e| e.to_string())?;
        offset = 0;
    }
    if row.size - offset > drive.snapshot().available {
        return Err("Not enough free USB space to finish this download".into());
    }
    if offset < row.size {
        let client = catalog::client_for(&row.url)?;
        let mut request = client.get(&row.url).header("Accept-Encoding", "identity");
        if offset > 0 {
            request = request.header("Range", format!("bytes={offset}-"));
            if !validator.is_empty() {
                request = request.header("If-Range", validator);
            }
        }
        let mut response = request
            .send()
            .map_err(|e| e.to_string())?
            .error_for_status()
            .map_err(|e| e.to_string())?;
        if response.status() == reqwest::StatusCode::PARTIAL_CONTENT {
            if !response
                .headers()
                .get("Content-Range")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| valid_range(v, offset, row.size))
            {
                return Err("Source returned an invalid resume range; partial file kept".into());
            }
        } else if response.status() == reqwest::StatusCode::OK {
            if offset > 0 {
                file.set_len(0).map_err(|e| e.to_string())?;
                offset = 0;
            }
        } else {
            return Err("Unexpected download HTTP status".into());
        }
        if response
            .content_length()
            .is_some_and(|n| n != row.size - offset)
        {
            return Err("Source size changed; refresh sources before retrying".into());
        }
        let partial = Partial {
            url: row.url.clone(),
            size: row.size,
            sha256: row.sha256.clone(),
            md5: row.md5.clone(),
            etag: response
                .headers()
                .get("ETag")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .into(),
            modified: response
                .headers()
                .get("Last-Modified")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .into(),
        };
        state::write(drive, &metadata, &partial)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|e| e.to_string())?;
        let mut buffer = vec![0u8; 1024 * 1024];
        progress(offset, row.size, "downloading");
        loop {
            check()?;
            let n = response.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            check()?;
            if offset + n as u64 > row.size {
                return Err("Source exceeded its advertised file size".into());
            }
            if fs2::available_space(&drive.root).map_err(|e| e.to_string())?
                < storage::RESERVE + n as u64
            {
                return Err("USB free space exhausted; partial download kept".into());
            }
            file.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
            offset += n as u64;
            progress(offset, row.size, "downloading");
        }
        file.sync_all().map_err(|e| e.to_string())?;
        if offset != row.size {
            return Err(
                "Connection ended before the full file arrived; partial download kept".into(),
            );
        }
    }
    progress(offset, row.size, "verifying");
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let (sha, md5) = hashes(&mut file, &mut check)?;
    let verified =
        (row.sha256.is_empty() || row.sha256 == sha) && (row.md5.is_empty() || row.md5 == md5);
    let header = signature(&mut file, &row.source);
    if !verified || header.is_err() {
        drop(file);
        fs::remove_file(&path).map_err(|e| e.to_string())?;
        return Err(header
            .err()
            .unwrap_or("Checksum mismatch; corrupt partial removed".into()));
    }
    let temporary = tempfile::NamedTempFile::from_parts(
        file,
        tempfile::TempPath::try_from_path(path).map_err(|e| e.to_string())?,
    );
    Ok(Verified {
        file: temporary,
        item: row,
        sha256: sha,
    })
}
pub fn hashes(
    file: &mut File,
    mut check: impl FnMut() -> Result<(), String>,
) -> Result<(String, String), String> {
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut sha = Sha256::new();
    let mut md5 = Md5::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        check()?;
        let n = file.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buffer[..n]);
        md5.update(&buffer[..n]);
    }
    Ok((
        format!("{:x}", sha.finalize()),
        format!("{:x}", md5.finalize()),
    ))
}
pub fn clear_metadata(drive: &Drive, id: &str) {
    if let Ok(path) = drive.target(&format!(".library-downloader/partials/{id}.json")) {
        let _ = fs::remove_file(path);
    }
}
pub fn named_file(path: &Path) -> Result<tempfile::NamedTempFile, String> {
    Ok(tempfile::NamedTempFile::from_parts(
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| e.to_string())?,
        tempfile::TempPath::try_from_path(path).map_err(|e| e.to_string())?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_partial_is_verified_offline_and_corrupt_partial_is_removed() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("wiki")).unwrap();
        fs::create_dir(root.path().join("maps")).unwrap();
        let drive = Drive::open(root.path()).unwrap();
        let mut row=sources::item("maps","https://media.githubusercontent.com/media/Pendia/Project-N.O.M.A.D-Maps/main/pmtiles/test.pmtiles","").unwrap();
        let contents = b"PMTiles\x03complete fixture";
        row.size = contents.len() as u64;
        row.sha256 = format!("{:x}", Sha256::digest(contents));
        let path = drive
            .target(&format!(".library-downloader/partials/{}.part", row.id))
            .unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let metadata = format!(".library-downloader/partials/{}.json", row.id);
        state::write(
            &drive,
            &metadata,
            &Partial {
                url: row.url.clone(),
                size: row.size,
                sha256: row.sha256.clone(),
                ..Partial::default()
            },
        )
        .unwrap();
        fs::write(&path, contents).unwrap();
        let verified = fetch(&drive, row.clone(), || Ok(()), |_, _, _| {}).unwrap();
        assert_eq!(verified.sha256, row.sha256);
        drop(verified);
        let mut corrupt = contents.to_vec();
        corrupt[10] ^= 1;
        fs::write(&path, corrupt).unwrap();
        assert!(fetch(&drive, row, || Ok(()), |_, _, _| {}).is_err());
        assert!(!path.exists());
    }
    #[test]
    fn resume_ranges_must_match_exact_offset_and_total() {
        assert!(valid_range("bytes 100-199/200", 100, 200));
        for value in [
            "bytes 0-199/200",
            "bytes 100-198/200",
            "bytes 100-199/201",
            "garbage",
        ] {
            assert!(!valid_range(value, 100, 200));
        }
    }
    #[test]
    fn detects_html_instead_of_zim() {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"<html>error</html>").unwrap();
        assert!(signature(&mut file, "wiki").is_err());
    }
}
