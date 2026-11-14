use fs2::FileExt;
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

pub const RESERVE: u64 = 64 * 1024 * 1024;
const MARKER: &str = ".library-downloader-drive";

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    identity: String,
    _lock: Arc<File>,
}

#[derive(Clone, Serialize, Default)]
pub struct Storage {
    pub root: Option<String>,
    pub ready: bool,
    pub total: u64,
    pub free: u64,
    pub available: u64,
    pub reserve: u64,
    pub error: Option<String>,
}

pub fn looks_like_library(path: &Path) -> bool {
    path.is_dir()
        && ((path.join("wiki").is_dir() && path.join("maps").is_dir())
            || (path.join("library").is_dir() && path.join("music").is_dir()))
}

fn ordinary_file(path: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.is_file() || meta.file_type().is_symlink() {
            return Err(format!("Not a regular file: {}", path.display()));
        }
    }
    Ok(())
}

impl Drive {
    pub fn open(path: &Path) -> Result<Self, String> {
        let root = fs::canonicalize(path).map_err(|e| e.to_string())?;
        if !looks_like_library(&root) {
            return Err("Choose the Library USB root containing wiki and maps, or library and music folders.".into());
        }
        let lock_path = root.join(".library-downloader.lock");
        ordinary_file(&lock_path)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|e| e.to_string())?;
        lock.try_lock_exclusive()
            .map_err(|_| "This Library drive is already open in another downloader.".to_string())?;
        let marker = root.join(MARKER);
        ordinary_file(&marker)?;
        if !marker.exists() {
            use std::io::Write;
            let mut file = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
            let identity = format!(
                "library-usb-{}-{:?}",
                std::process::id(),
                std::time::SystemTime::now()
            );
            file.write_all(identity.as_bytes())
                .map_err(|e| e.to_string())?;
            file.as_file().sync_all().map_err(|e| e.to_string())?;
            crate::publish::no_clobber(file, &marker, |_| Ok(()))
                .map_err(|e| format!("Could not create Library drive marker: {e}"))?;
        }
        let identity = fs::read_to_string(&marker).map_err(|e| e.to_string())?;
        if identity.is_empty() || identity.len() > 256 {
            return Err("Invalid Library drive identity marker.".into());
        }
        let drive = Self {
            root,
            identity,
            _lock: Arc::new(lock),
        };
        drive.check()?;
        Ok(drive)
    }

    pub fn check(&self) -> Result<(), String> {
        ordinary_file(&self.root.join(MARKER))?;
        let current = fs::read_to_string(self.root.join(MARKER)).map_err(|_| {
            "Library USB disconnected. Reconnect and select the drive again.".to_string()
        })?;
        if current != self.identity
            || fs::canonicalize(&self.root).map_err(|e| e.to_string())? != self.root
        {
            return Err("The Library drive changed. Select the correct USB again.".into());
        }
        Ok(())
    }

    // Reject symlinks at every destination component, including existing files.
    pub fn target(&self, relative: &str) -> Result<PathBuf, String> {
        self.check()?;
        let mut path = self.root.clone();
        let components: Vec<_> = Path::new(relative).components().collect();
        if components.is_empty() {
            return Err("Empty destination".into());
        }
        for (index, component) in components.iter().enumerate() {
            let Component::Normal(name) = component else {
                return Err("Unsafe destination".into());
            };
            path.push(name);
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.file_type().is_symlink() {
                    return Err("Destination contains a symbolic link.".into());
                }
                if index + 1 < components.len() && !meta.is_dir() {
                    return Err("Destination parent is not a folder.".into());
                }
            }
        }
        Ok(path)
    }

    pub fn snapshot(&self) -> Storage {
        let result = (|| {
            self.check()?;
            let total = fs2::total_space(&self.root).map_err(|e| e.to_string())?;
            let free = fs2::available_space(&self.root).map_err(|e| e.to_string())?;
            Ok::<_, String>((total, free))
        })();
        match result {
            Ok((total, free)) => Storage {
                root: Some(self.root.display().to_string()),
                ready: true,
                total,
                free,
                available: free.saturating_sub(RESERVE),
                reserve: RESERVE,
                error: None,
            },
            Err(error) => Storage {
                root: Some(self.root.display().to_string()),
                error: Some(error),
                ..Storage::default()
            },
        }
    }
}

pub fn safe_filename(name: &str) -> Result<(), String> {
    safe_component(name, false)
}
pub fn safe_import_name(name: &str) -> Result<(), String> {
    safe_component(name, true)
}
fn safe_component(name: &str, allow_hidden: bool) -> Result<(), String> {
    if name.is_empty()
        || (!allow_hidden && name.starts_with('.'))
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
        || name.len() > 240
    {
        return Err("Unsafe or unsupported filename.".into());
    }
    let stem = name.split('.').next().unwrap().to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    {
        return Err("Filename is reserved by Windows.".into());
    }
    Ok(())
}

pub fn candidates() -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        paths.extend(exe.ancestors().skip(1).take(7).map(Path::to_path_buf));
    }
    #[cfg(target_os = "windows")]
    for letter in b'C'..=b'Z' {
        paths.push(PathBuf::from(format!("{}:\\", letter as char)));
    }
    #[cfg(not(target_os = "windows"))]
    for base in ["/Volumes", "/media", "/run/media", "/mnt", "/Library"] {
        let base = PathBuf::from(base);
        paths.push(base.clone());
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten().take(128) {
                paths.push(entry.path());
                if let Ok(children) = fs::read_dir(entry.path()) {
                    paths.extend(children.flatten().take(128).map(|e| e.path()));
                }
            }
        }
    }
    let mut found: Vec<_> = paths
        .into_iter()
        .filter(|p| looks_like_library(p))
        .filter_map(|p| fs::canonicalize(p).ok())
        .map(|p| p.display().to_string())
        .collect();
    found.sort();
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_names() {
        for name in [
            "../file", "CON.txt", "a:b", "hidden.", ".secret", "a\\b", "LPT1.zim",
        ] {
            assert!(safe_filename(name).is_err(), "{name}");
        }
        assert!(safe_filename("Colorado-west.pmtiles").is_ok());
    }
    #[test]
    fn detects_replacement_and_rejects_escape() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("wiki")).unwrap();
        fs::create_dir(temp.path().join("maps")).unwrap();
        let drive = Drive::open(temp.path()).unwrap();
        assert!(drive.target("../outside").is_err());
        assert!(drive.target("/outside").is_err());
        assert!(drive.target("maps/pmtiles/test.pmtiles").is_ok());
        assert!(Drive::open(temp.path()).is_err());
        fs::write(temp.path().join(MARKER), "replacement").unwrap();
        assert!(drive.check().is_err());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_linked_destination() {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("wiki")).unwrap();
        fs::create_dir(temp.path().join("maps")).unwrap();
        let drive = Drive::open(temp.path()).unwrap();
        std::os::unix::fs::symlink("/tmp", temp.path().join("maps/pmtiles")).unwrap();
        assert!(drive.target("maps/pmtiles/file.pmtiles").is_err());
    }
}
