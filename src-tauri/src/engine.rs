use crate::{
    catalog::Item,
    storage::{self, Drive, Storage},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    pub id: u64,
    pub filename: String,
    pub root: String,
    pub destination: String,
    pub status: String,
    pub bytes: u64,
    pub total: u64,
    pub error: Option<String>,
    pub sha256: Option<String>,
    pub cancelled: bool,
    pub item_id: String,
}

#[derive(Clone, Default, Serialize)]
pub struct SourceState {
    pub status: String,
    pub count: usize,
    pub error: Option<String>,
}
#[derive(Clone, Serialize)]
pub struct Internet {
    pub status: String,
    pub message: String,
}
impl Default for Internet {
    fn default() -> Self {
        Self {
            status: "checking".into(),
            message: "Checking this computer’s internet connection…".into(),
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    catalog: Vec<Item>,
    jobs: Vec<Job>,
    next_id: u64,
}

#[derive(Default)]
struct Inner {
    drive: Option<Drive>,
    catalog: Vec<Item>,
    jobs: Vec<Job>,
    busy: bool,
    refreshing: bool,
    catalog_error: Option<String>,
    warnings: Vec<String>,
    next_id: u64,
    sources: std::collections::BTreeMap<String, SourceState>,
    revision: u64,
    clone_active: bool,
    internet: Internet,
}

#[derive(Clone, Default)]
pub struct Engine(Arc<Mutex<Inner>>);

#[derive(Serialize)]
pub struct Snapshot {
    pub storage: Storage,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog: Option<Vec<Item>>,
    pub jobs: Vec<Job>,
    pub busy: bool,
    pub refreshing: bool,
    pub catalog_error: Option<String>,
    pub warnings: Vec<String>,
    pub installed: Vec<String>,
    pub sources: std::collections::BTreeMap<String, SourceState>,
    pub catalog_revision: u64,
    pub routing: crate::routing::Status,
    pub clone: crate::cloning::Progress,
    pub internet: Internet,
}

enum Input {
    Download(Box<Item>),
    Import(PathBuf),
}
struct Work {
    id: u64,
    input: Input,
    relative: String,
    size: u64,
}

impl Engine {
    pub fn busy(&self) -> bool {
        let inner = self.0.lock().unwrap();
        inner.busy || inner.clone_active
    }
    pub fn begin_clone(&self) -> Result<Option<String>, String> {
        {
            let mut inner = self.0.lock().unwrap();
            if inner.busy || inner.clone_active {
                return Err("Finish all transfers before cloning".into());
            }
            inner.clone_active = true;
        }
        self.save();
        let mut inner = self.0.lock().unwrap();
        let root = inner.drive.take().map(|d| d.root.display().to_string());
        Ok(root)
    }
    pub fn end_clone(&self) {
        self.0.lock().unwrap().clone_active = false;
    }

    pub fn snapshot(&self) -> Snapshot {
        let inner = self.0.lock().unwrap();
        let drive = inner.drive.clone();
        let mut snapshot = Snapshot {
            storage: Storage::default(),
            catalog: Some(inner.catalog.clone()),
            jobs: inner.jobs.clone(),
            busy: inner.busy || inner.clone_active,
            refreshing: inner.refreshing,
            catalog_error: inner.catalog_error.clone(),
            warnings: inner.warnings.clone(),
            installed: vec![],
            sources: inner.sources.clone(),
            catalog_revision: inner.revision,
            routing: crate::routing::Status::default(),
            clone: crate::cloning::Progress::default(),
            internet: inner.internet.clone(),
        };
        drop(inner);
        if let Some(drive) = drive {
            snapshot.storage = drive.snapshot();
            if snapshot.storage.ready {
                let mut present = std::collections::HashSet::new();
                for folder in ["maps/pmtiles", "maps/osm", "wiki", "library"] {
                    if let Ok(path) = drive.target(folder) {
                        if let Ok(entries) = fs::read_dir(path) {
                            for entry in entries.flatten() {
                                if entry.file_type().is_ok_and(|t| !t.is_symlink()) {
                                    present.insert(format!(
                                        "{folder}/{}",
                                        entry.file_name().to_string_lossy()
                                    ));
                                }
                            }
                        }
                    }
                }
                snapshot.installed = snapshot
                    .catalog
                    .as_ref()
                    .unwrap()
                    .iter()
                    .filter(|row| present.contains(&row.destination))
                    .map(|r| r.id.clone())
                    .collect();
                snapshot.routing = crate::routing::status(&drive);
            }
        }
        snapshot
    }

    pub fn select_drive(&self, path: PathBuf) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap();
        if inner.busy || inner.clone_active {
            return Err("Finish or cancel transfers before changing drives.".into());
        }
        if let Some(drive) = &inner.drive {
            if fs::canonicalize(&path).ok().as_ref() == Some(&drive.root) && drive.check().is_ok() {
                return Ok(());
            }
        }
        // Release our old lock, including when reselecting a reconnected USB.
        inner.drive = None;
        let drive = Drive::open(&path)?;
        if let Ok(mut saved) = crate::state::read::<Saved>(&drive, ".library-downloader/state.json")
        {
            saved
                .catalog
                .retain(|row| crate::sources::validate(row).is_ok());
            let current: std::collections::HashSet<_> =
                inner.catalog.iter().map(|r| r.id.clone()).collect();
            inner.catalog.extend(
                saved
                    .catalog
                    .into_iter()
                    .filter(|r| !current.contains(&r.id)),
            );
            for job in &mut saved.jobs {
                job.root = drive.root.display().to_string();
                if [
                    "queued",
                    "resolving",
                    "downloading",
                    "copying",
                    "verifying",
                    "extracting",
                ]
                .contains(&job.status.as_str())
                {
                    job.status = "interrupted".into();
                    job.cancelled = false;
                    job.error =
                        Some("Interrupted transfer; retry to resume supported downloads".into());
                }
            }
            inner.jobs = saved.jobs.into_iter().rev().take(200).collect();
            inner.jobs.reverse();
            inner.next_id = inner
                .jobs
                .iter()
                .map(|j| j.id)
                .max()
                .unwrap_or(saved.next_id)
                .max(saved.next_id);
        } else {
            inner.jobs.clear();
        }
        inner.revision += 1;
        inner.drive = Some(drive);
        Ok(())
    }

    fn save(&self) {
        let inner = self.0.lock().unwrap();
        let Some(drive) = inner.drive.clone() else {
            return;
        };
        let saved = Saved {
            catalog: inner.catalog.clone(),
            jobs: inner.jobs.clone(),
            next_id: inner.next_id,
        };
        drop(inner);
        if let Err(error) = crate::state::write(&drive, ".library-downloader/state.json", &saved) {
            let mut inner = self.0.lock().unwrap();
            let warning = format!("Could not save history: {error}");
            if !inner.warnings.contains(&warning) {
                inner.warnings.push(warning);
            }
        }
    }
    pub fn connectivity(&self) {
        let online = crate::catalog::client().is_ok_and(|client| {
            [
                "https://github.com/",
                "https://library.kiwix.org/",
                "https://download.geofabrik.de/",
            ]
            .iter()
            .any(|url| {
                client
                    .head(*url)
                    .timeout(std::time::Duration::from_secs(5))
                    .send()
                    .is_ok()
            })
        });
        let reconnect = {
            let mut inner = self.0.lock().unwrap();
            let reconnect = inner.internet.status == "offline"
                && online
                && !inner.refreshing
                && !inner.clone_active;
            inner.internet=Internet{status:if online{"online"}else{"offline"}.into(),message:if online{"Internet available"}else{"No internet connection. Local imports and cloning work offline. Checking again in 30 seconds."}.into()};
            reconnect
        };
        if reconnect {
            let _ = self.refresh();
        }
    }

    pub fn refresh(&self) -> Result<(), String> {
        {
            let mut inner = self.0.lock().unwrap();
            if inner.refreshing {
                return Err("Catalog refresh is already running.".into());
            }
            inner.refreshing = true;
        }
        std::thread::scope(|scope| {
            for source in crate::sources::SOURCES {
                scope.spawn(move || {
                    {
                        let mut inner = self.0.lock().unwrap();
                        inner.sources.insert(
                            source.into(),
                            SourceState {
                                status: "checking".into(),
                                ..SourceState::default()
                            },
                        );
                    }
                    let mut found = std::collections::HashSet::new();
                    let result = crate::sources::discover(source, |rows| {
                        for row in &rows {
                            found.insert(row.id.clone());
                        }
                        let ids: std::collections::HashSet<_> =
                            rows.iter().map(|r| r.id.clone()).collect();
                        let mut inner = self.0.lock().unwrap();
                        inner.catalog.retain(|r| !ids.contains(&r.id));
                        inner.catalog.extend(rows);
                        inner.revision += 1;
                    });
                    let mut inner = self.0.lock().unwrap();
                    let error = match result {
                        Ok(warnings) => {
                            if warnings.is_empty() && !found.is_empty() {
                                inner
                                    .catalog
                                    .retain(|r| r.source != source || found.contains(&r.id));
                            }
                            if warnings.is_empty() {
                                None
                            } else {
                                Some(warnings.join("; "))
                            }
                        }
                        Err(error) => Some(error),
                    };
                    let count = inner.catalog.iter().filter(|r| r.source == source).count();
                    let error = if found.is_empty() && error.is_none() {
                        Some("No files found in source catalog".into())
                    } else {
                        error
                    };
                    inner.sources.insert(
                        source.into(),
                        SourceState {
                            status: if error.is_some() {
                                if count > 0 {
                                    "cached"
                                } else {
                                    "unavailable"
                                }
                            } else {
                                "available"
                            }
                            .into(),
                            count,
                            error,
                        },
                    );
                    inner.revision += 1;
                });
            }
        });
        {
            let mut inner = self.0.lock().unwrap();
            inner.refreshing = false;
            inner
                .catalog
                .sort_by_cached_key(|row| row.title.to_lowercase());
        }
        self.save();
        Ok(())
    }

    pub fn download(&self, ids: Vec<String>) -> Result<(), String> {
        let inner = self.0.lock().unwrap();
        let mut work = Vec::new();
        let mut unique = std::collections::HashSet::new();
        for id in ids {
            if !unique.insert(id.clone()) {
                continue;
            }
            let item = inner
                .catalog
                .iter()
                .find(|i| i.id == id)
                .ok_or("Unknown catalog item. Refresh sources.")?
                .clone();
            work.push((
                Input::Download(Box::new(item.clone())),
                item.destination,
                item.size,
            ));
        }
        drop(inner);
        self.enqueue(work)
    }

    // Paths originate from the native file picker, never from web content.
    pub fn import(&self, paths: Vec<PathBuf>, category: &str) -> Result<(), String> {
        let folder = match category {
            "music" => "music",
            "data" => "library",
            "ebooks" => "calibre/put_new_books_here",
            _ => return Err("Unknown import category.".into()),
        };
        let mut work = Vec::new();
        for path in paths {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Unsupported filename encoding.")?;
            storage::safe_import_name(name)?;
            let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err("Select regular files to import.".into());
            }
            let relative = format!("{folder}/{name}");
            work.push((Input::Import(path), relative, meta.len()));
        }
        self.enqueue(work)
    }

    pub fn import_folder(&self, path: PathBuf, category: &str) -> Result<(), String> {
        let folder = match category {
            "music" => "music",
            "data" => "library",
            "ebooks" => "calibre/put_new_books_here",
            _ => return Err("Unknown import category".into()),
        };
        if fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("Choose a real folder, not a symlink".into());
        }
        let root = fs::canonicalize(&path).map_err(|e| e.to_string())?;
        let inner = self.0.lock().unwrap();
        if inner
            .drive
            .as_ref()
            .is_some_and(|d| root == d.root || d.root.starts_with(&root))
        {
            return Err("The source folder must not contain the destination USB root".into());
        }
        drop(inner);
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Invalid folder name")?;
        storage::safe_import_name(name)?;
        let mut pending = vec![root.clone()];
        let mut work = Vec::new();
        let mut scanned = 0usize;
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                scanned += 1;
                if scanned > 100_000 {
                    return Err("Folder import exceeds 100000 entries".into());
                }
                if crate::state::ignored(&entry.file_name().to_string_lossy()) {
                    continue;
                }
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_symlink() {
                    return Err("Folder imports do not follow symlinks".into());
                }
                let path = entry.path();
                let relative = path
                    .strip_prefix(&root)
                    .unwrap()
                    .components()
                    .map(|p| p.as_os_str().to_str().ok_or("Unsupported path encoding"))
                    .collect::<Result<Vec<_>, _>>()?
                    .join("/");
                crate::state::relative(&relative)?;
                if kind.is_dir() {
                    pending.push(path);
                } else if kind.is_file() {
                    let size = entry.metadata().map_err(|e| e.to_string())?.len();
                    work.push((
                        Input::Import(path),
                        format!("{folder}/{name}/{relative}"),
                        size,
                    ));
                } else {
                    return Err("Folder contains a special file".into());
                }
                if work.len() + pending.len() > 100_000 {
                    return Err("Folder import exceeds 100000 entries".into());
                }
            }
        }
        self.enqueue(work)
    }
    pub fn retry(&self, id: u64) -> Result<(), String> {
        let inner = self.0.lock().unwrap();
        let job = inner
            .jobs
            .iter()
            .find(|j| j.id == id)
            .ok_or("Unknown transfer")?;
        if job.item_id.is_empty() {
            return Err("Choose local files again to retry an import".into());
        }
        let item_id = job.item_id.clone();
        drop(inner);
        self.download(vec![item_id])
    }
    pub fn select_routing(&self, filename: Option<String>) -> Result<(), String> {
        let inner = self.0.lock().unwrap();
        if inner.busy || inner.clone_active {
            return Err("Finish transfers before choosing routing".into());
        }
        let drive = inner.drive.clone().ok_or("Select a Library drive")?;
        drop(inner);
        crate::routing::select(&drive, filename)
    }

    fn enqueue(&self, requests: Vec<(Input, String, u64)>) -> Result<(), String> {
        if requests.is_empty() {
            return Err("Select at least one file.".into());
        }
        let mut inner = self.0.lock().unwrap();
        if inner.busy || inner.clone_active {
            return Err("A transfer batch is already running.".into());
        }
        let drive = inner
            .drive
            .clone()
            .ok_or("Select a Library USB drive first.")?;
        let storage = drive.snapshot();
        if !storage.ready {
            return Err(storage.error.unwrap_or("Drive unavailable".into()));
        }
        let mut total = 0u64;
        let mut destinations = std::collections::HashSet::new();
        for (_, relative, size) in &requests {
            let target = drive.target(relative)?;
            if target.exists() {
                return Err(format!(
                    "Already present: {relative}. Existing files are kept."
                ));
            }
            if !destinations.insert(relative.to_lowercase()) {
                return Err("Two selected files have the same destination name.".into());
            }
            total = total
                .checked_add(*size)
                .ok_or("Selected files are too large.")?;
        }
        if total > storage.available {
            return Err("Not enough free USB space (64 MiB is reserved).".into());
        }
        // Bound memory while preserving active and recent results for the UI.
        if inner.jobs.len() > 200 {
            let count = inner.jobs.len() - 200;
            inner.jobs.drain(..count);
        }
        let mut work = Vec::new();
        for (input, relative, size) in requests {
            inner.next_id += 1;
            let id = inner.next_id;
            inner.jobs.push(Job {
                id,
                filename: relative.rsplit('/').next().unwrap().into(),
                root: drive.root.display().to_string(),
                destination: relative.clone(),
                status: "queued".into(),
                bytes: 0,
                total: size,
                error: None,
                sha256: None,
                cancelled: false,
                item_id: match &input {
                    Input::Download(row) => row.id.clone(),
                    _ => String::new(),
                },
            });
            work.push(Work {
                id,
                input,
                relative,
                size,
            });
        }
        inner.busy = true;
        drop(inner);
        self.save();
        let engine = self.clone();
        std::thread::spawn(move || {
            for work in work {
                let result = engine.transfer(&drive, &work);
                engine.update(work.id, |job| match result {
                    Ok(sha) => {
                        job.status = "complete".into();
                        job.sha256 = Some(sha);
                    }
                    Err(error) => {
                        job.status = if job.cancelled { "cancelled" } else { "failed" }.into();
                        job.error = Some(error);
                    }
                });
                engine.save();
            }
            engine.0.lock().unwrap().busy = false;
        });
        Ok(())
    }

    pub fn cancel(&self, id: u64) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap();
        let job = inner
            .jobs
            .iter_mut()
            .find(|j| j.id == id)
            .ok_or("Unknown transfer.")?;
        if [
            "queued",
            "resolving",
            "downloading",
            "copying",
            "verifying",
            "extracting",
        ]
        .contains(&job.status.as_str())
        {
            job.cancelled = true;
        }
        Ok(())
    }

    fn update(&self, id: u64, action: impl FnOnce(&mut Job)) {
        if let Some(job) = self.0.lock().unwrap().jobs.iter_mut().find(|j| j.id == id) {
            action(job);
        }
    }

    fn check(&self, drive: &Drive, id: u64) -> Result<(), String> {
        if self
            .0
            .lock()
            .unwrap()
            .jobs
            .iter()
            .any(|j| j.id == id && j.cancelled)
        {
            return Err(
                "Transfer cancelled. Supported downloads retain resumable partial data.".into(),
            );
        }
        drive.check()
    }

    fn transfer(&self, drive: &Drive, work: &Work) -> Result<String, String> {
        self.check(drive, work.id)?;
        if let Input::Download(row) = &work.input {
            let verified = crate::downloads::fetch(
                drive,
                row.as_ref().clone(),
                || self.check(drive, work.id),
                |bytes, total, status| {
                    self.update(work.id, |job| {
                        job.bytes = bytes;
                        job.total = total;
                        job.status = status.into();
                    })
                },
            )?;
            let row = verified.item;
            let digest = verified.sha256;
            {
                let mut inner = self.0.lock().unwrap();
                if let Some(cached) = inner.catalog.iter_mut().find(|r| r.id == row.id) {
                    *cached = row.clone();
                }
                inner.revision += 1;
            }
            if row.source == "survivor" {
                self.update(work.id, |job| job.status = "extracting".into());
                crate::archive::extract(
                    drive,
                    verified.file.path(),
                    &row.destination,
                    true,
                    || self.check(drive, work.id),
                )?;
            } else {
                let target = drive.target(&row.destination)?;
                fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
                drive.target(&row.destination)?;
                crate::publish::no_clobber(verified.file, &target, |additional| {
                    self.check(drive, work.id).map_err(std::io::Error::other)?;
                    if drive.snapshot().available < additional {
                        return Err(std::io::Error::other(
                            "Not enough space to publish verified download",
                        ));
                    }
                    Ok(())
                })
                .map_err(|e| e.to_string())?;
                if row.source == "routing" {
                    crate::routing::record(
                        drive,
                        &crate::routing::Receipt {
                            filename: row.filename,
                            title: row.title,
                            size: row.size,
                            sha256: digest.clone(),
                        },
                    )?;
                }
            }
            crate::downloads::clear_metadata(drive, &row.id);
            return Ok(digest);
        }
        let Input::Import(path) = &work.input else {
            return Err("Invalid transfer state".into());
        };
        self.update(work.id, |job| job.status = "copying".into());
        let file = File::open(path).map_err(|e| e.to_string())?;
        self.receive(drive, work, Box::new(file), None, false)
    }

    fn receive(
        &self,
        drive: &Drive,
        work: &Work,
        mut reader: Box<dyn Read>,
        expected: Option<String>,
        map: bool,
    ) -> Result<String, String> {
        self.check(drive, work.id)?;
        let target = drive.target(&work.relative)?;
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        drive.target(&work.relative)?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(target.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        let mut bytes = 0u64;
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            self.check(drive, work.id)?;
            let count = reader.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            // Recheck after blocking reads, before touching a possibly removed USB.
            self.check(drive, work.id)?;
            bytes += count as u64;
            if bytes > work.size {
                return Err("File exceeds its expected size.".into());
            }
            if fs2::available_space(&drive.root).map_err(|e| e.to_string())?
                < storage::RESERVE + count as u64
            {
                return Err("USB free space is too low.".into());
            }
            temporary
                .write_all(&buffer[..count])
                .map_err(|e| e.to_string())?;
            hasher.update(&buffer[..count]);
            self.update(work.id, |j| j.bytes = bytes);
        }
        let digest = format!("{:x}", hasher.finalize());
        if bytes != work.size {
            return Err("File was truncated; expected length was not received.".into());
        }
        if expected.as_ref().is_some_and(|sha| sha != &digest) {
            return Err("SHA-256 mismatch. File was not published.".into());
        }
        self.update(work.id, |j| j.status = "verifying".into());
        temporary.as_file().sync_all().map_err(|e| e.to_string())?;
        temporary
            .seek(SeekFrom::Start(0))
            .map_err(|e| e.to_string())?;
        if map {
            let mut header = [0u8; 8];
            temporary
                .read_exact(&mut header)
                .map_err(|e| e.to_string())?;
            if &header != b"PMTiles\x03" {
                return Err("Downloaded file is not PMTiles version 3.".into());
            }
            temporary
                .seek(SeekFrom::Start(0))
                .map_err(|e| e.to_string())?;
        }
        let mut verify = Sha256::new();
        loop {
            self.check(drive, work.id)?;
            let count = temporary.read(&mut buffer).map_err(|e| e.to_string())?;
            if count == 0 {
                break;
            }
            verify.update(&buffer[..count]);
        }
        if format!("{:x}", verify.finalize()) != digest {
            return Err("USB file verification failed.".into());
        }
        self.check(drive, work.id)?;
        if work.relative.to_lowercase().ends_with(".zip") {
            self.update(work.id, |job| job.status = "extracting".into());
            crate::archive::extract(
                drive,
                temporary.path(),
                work.relative.rsplit_once('/').unwrap().0,
                false,
                || self.check(drive, work.id),
            )?;
            return Ok(digest);
        }
        drive.target(&work.relative)?;
        crate::publish::no_clobber(temporary, &target, |additional| {
            self.check(drive, work.id).map_err(std::io::Error::other)?;
            let available = fs2::available_space(&drive.root)?;
            if available.saturating_sub(storage::RESERVE) < additional {
                return Err(std::io::Error::other("This USB filesystem needs an additional verified copy to finish saving. Not enough free space."));
            }
            Ok(())
        }).map_err(|e| e.to_string())?;
        Ok(digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_imports_and_history_survive_drive_reselection() {
        let (usb, engine) = setup();
        let source = tempfile::tempdir().unwrap();
        let folder = source.path().join("Albums");
        fs::create_dir_all(folder.join("Artist")).unwrap();
        fs::write(folder.join("Artist/song.mp3"), b"music").unwrap();
        engine.import_folder(folder, "music").unwrap();
        wait(&engine);
        assert_eq!(
            fs::read(usb.path().join("music/Albums/Artist/song.mp3")).unwrap(),
            b"music"
        );
        let saved: Saved = crate::state::read(
            engine.0.lock().unwrap().drive.as_ref().unwrap(),
            ".library-downloader/state.json",
        )
        .unwrap();
        assert_eq!(saved.jobs[0].status, "complete");
        engine.0.lock().unwrap().drive = None;
        let next = Engine::default();
        next.select_drive(usb.path().into()).unwrap();
        assert_eq!(next.snapshot().jobs[0].status, "complete");
    }
    #[test]
    fn local_zip_expands_beside_original_path() {
        let (usb, engine) = setup();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("books.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        zip.start_file("Topic/book.pdf", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"book").unwrap();
        zip.finish().unwrap();
        engine.import(vec![path], "data").unwrap();
        wait(&engine);
        assert_eq!(engine.snapshot().jobs[0].status, "complete");
        assert_eq!(
            fs::read(usb.path().join("library/Topic/book.pdf")).unwrap(),
            b"book"
        );
        assert!(!usb.path().join("library/books.zip").exists());
    }
    fn setup() -> (tempfile::TempDir, Engine) {
        let temp = tempfile::tempdir().unwrap();
        fs::create_dir(temp.path().join("wiki")).unwrap();
        fs::create_dir(temp.path().join("maps")).unwrap();
        let engine = Engine::default();
        engine.select_drive(temp.path().into()).unwrap();
        (temp, engine)
    }
    fn wait(engine: &Engine) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while engine.busy() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    #[test]
    fn import_verifies_and_never_overwrites() {
        let (usb, engine) = setup();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("book.pdf");
        fs::write(&path, b"test book contents").unwrap();
        engine.import(vec![path.clone()], "data").unwrap();
        wait(&engine);
        assert_eq!(
            fs::read(usb.path().join("library/book.pdf")).unwrap(),
            b"test book contents"
        );
        let job = &engine.snapshot().jobs[0];
        assert_eq!(job.status, "complete");
        assert_eq!(
            job.sha256.as_ref().unwrap(),
            &format!("{:x}", Sha256::digest(b"test book contents"))
        );
        assert!(engine.import(vec![path], "data").is_err());
        assert!(engine.download(vec!["made-up-url".into()]).is_err());
    }
    #[test]
    fn rejects_duplicate_imports_and_unknown_category() {
        let (_usb, engine) = setup();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("a.txt");
        fs::write(&path, "a").unwrap();
        assert!(engine.import(vec![path.clone()], "../escape").is_err());
        assert!(engine.import(vec![path.clone(), path], "data").is_err());
    }
    #[test]
    fn truncated_and_cancelled_transfers_are_not_published() {
        let (usb, engine) = setup();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("a.txt");
        fs::write(&path, "a").unwrap();
        let drive = engine.0.lock().unwrap().drive.clone().unwrap();
        let work = Work {
            id: 99,
            input: Input::Import(path),
            relative: "library/a.txt".into(),
            size: 10,
        };
        assert!(engine
            .transfer(&drive, &work)
            .unwrap_err()
            .contains("truncated"));
        assert!(!usb.path().join("library/a.txt").exists());
        assert_eq!(fs::read_dir(usb.path().join("library")).unwrap().count(), 0);
        engine.0.lock().unwrap().jobs.push(Job {
            id: 99,
            filename: "a.txt".into(),
            root: drive.root.display().to_string(),
            destination: work.relative.clone(),
            status: "queued".into(),
            bytes: 0,
            total: 10,
            error: None,
            sha256: None,
            cancelled: true,
            item_id: String::new(),
        });
        assert!(engine
            .transfer(&drive, &work)
            .unwrap_err()
            .contains("cancelled"));
    }

    #[test]
    fn maps_require_correct_digest_header_and_length() {
        let (usb, engine) = setup();
        let drive = engine.0.lock().unwrap().drive.clone().unwrap();
        let content = b"PMTiles\x03fixture payload".to_vec();
        let work = Work {
            id: 100,
            input: Input::Import(PathBuf::new()),
            relative: "maps/pmtiles/test.pmtiles".into(),
            size: content.len() as u64,
        };
        let digest = format!("{:x}", Sha256::digest(&content));
        let reader = || Box::new(std::io::Cursor::new(content.clone())) as Box<dyn Read>;
        assert!(engine
            .receive(&drive, &work, reader(), Some("0".repeat(64)), true)
            .unwrap_err()
            .contains("SHA-256 mismatch"));
        assert!(!usb.path().join(&work.relative).exists());
        let mut invalid = content.clone();
        invalid[0] = b'X';
        let invalid_digest = format!("{:x}", Sha256::digest(&invalid));
        assert!(engine
            .receive(
                &drive,
                &work,
                Box::new(std::io::Cursor::new(invalid)),
                Some(invalid_digest),
                true
            )
            .unwrap_err()
            .contains("not PMTiles"));
        assert!(!usb.path().join(&work.relative).exists());
        assert_eq!(
            engine
                .receive(&drive, &work, reader(), Some(digest.clone()), true)
                .unwrap(),
            digest
        );
        assert_eq!(fs::read(usb.path().join(&work.relative)).unwrap(), content);
        // Even a file that appears while a transfer is running is preserved.
        assert!(engine
            .receive(&drive, &work, reader(), Some(digest), true)
            .is_err());
        assert_eq!(fs::read(usb.path().join(&work.relative)).unwrap(), content);
    }
}
