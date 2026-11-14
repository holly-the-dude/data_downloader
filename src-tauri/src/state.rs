use crate::storage::Drive;
use serde::{de::DeserializeOwned, Serialize};
use std::{fs, io::Write};

pub fn read<T: DeserializeOwned>(drive: &Drive, relative: &str) -> Result<T, String> {
    let path = drive.target(relative)?;
    if fs::metadata(&path).map_err(|e| e.to_string())?.len() > 64 * 1024 * 1024 {
        return Err("Saved metadata is too large".into());
    }
    serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
pub fn write<T: Serialize>(drive: &Drive, relative: &str, value: &T) -> Result<(), String> {
    let path = drive.target(relative)?;
    fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    drive.target(relative)?;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    file.write_all(&serde_json::to_vec(value).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    drive.target(relative)?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
pub fn relative(name: &str) -> Result<String, String> {
    if name.is_empty() || name.contains('\\') || name.starts_with('/') {
        return Err("Unsafe relative path".into());
    }
    for component in name.split('/') {
        crate::storage::safe_import_name(component)?;
    }
    Ok(name.to_owned())
}
pub fn ignored(name: &str) -> bool {
    name == ".DS_Store"
        || name == "__MACOSX"
        || name.starts_with("._")
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}
