use crate::{
    state,
    storage::{self, Drive},
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn directory(drive: &Drive, relative: &str, created: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut current = String::new();
    for name in relative.split('/') {
        if !current.is_empty() {
            current.push('/');
        }
        current.push_str(name);
        let path = drive.target(&current)?;
        if !path.exists() {
            fs::create_dir(&path).map_err(|e| e.to_string())?;
            created.push(path);
        } else if !path.is_dir() {
            return Err("Archive destination parent is not a folder".into());
        }
    }
    Ok(())
}
/// Validate all entries and CRCs in private staging before publishing any files.
/// Only files/directories created by this operation are rolled back on failure.
pub fn extract(
    drive: &Drive,
    path: &Path,
    base: &str,
    pdf_only: bool,
    mut check: impl FnMut() -> Result<(), String>,
) -> Result<usize, String> {
    state::relative(base)?;
    let mut zip = zip::ZipArchive::new(File::open(path).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    if zip.is_empty() || zip.len() > 100_000 {
        return Err("ZIP must contain 1–100000 entries".into());
    }
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    let mut expanded = 0u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i).map_err(|e| e.to_string())?;
        let name = file.name().trim_end_matches('/');
        if name.split('/').any(state::ignored) {
            continue;
        }
        state::relative(name)?;
        let mode = file.unix_mode().unwrap_or(0) & 0o170000;
        if ![0, 0o100000, 0o040000].contains(&mode) {
            return Err("ZIP contains a symlink or special file".into());
        }
        if !seen.insert(name.to_lowercase()) {
            return Err("ZIP contains duplicate paths".into());
        }
        if file.is_dir() || (pdf_only && !name.to_lowercase().ends_with(".pdf")) {
            continue;
        }
        let relative = format!("{base}/{name}");
        if drive.target(&relative)?.exists() {
            return Err(format!("Existing file kept: {relative}"));
        }
        expanded = expanded
            .checked_add(file.size())
            .ok_or("ZIP expansion exceeds supported size")?;
        entries.push((i, name.to_owned(), relative, file.size()));
    }
    if entries.is_empty() {
        return Err("Archive contains no eligible files".into());
    }
    if expanded > drive.snapshot().available {
        return Err("Not enough USB space for ZIP extraction".into());
    }
    let staging_root = drive.target(".library-downloader/staging")?;
    fs::create_dir_all(&staging_root).map_err(|e| e.to_string())?;
    drive.target(".library-downloader/staging")?;
    let staging = tempfile::tempdir_in(staging_root).map_err(|e| e.to_string())?;
    let mut buffer = vec![0u8; 1024 * 1024];
    for (i, name, _, size) in &entries {
        check()?;
        let mut input = zip.by_index(*i).map_err(|e| e.to_string())?;
        let target = staging.path().join(name);
        fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .map_err(|e| e.to_string())?;
        let mut written = 0;
        loop {
            check()?;
            drive.check()?;
            let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            written += n as u64;
            if written > *size {
                return Err("ZIP entry exceeds its declared size".into());
            }
            if fs2::available_space(&drive.root).map_err(|e| e.to_string())?
                < storage::RESERVE + n as u64
            {
                return Err("USB space exhausted during extraction".into());
            }
            output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        }
        if written != *size {
            return Err("Truncated ZIP entry".into());
        }
        output.sync_all().map_err(|e| e.to_string())?;
    }
    let mut files = Vec::new();
    let mut directories = Vec::new();
    let result = (|| {
        for (_, name, relative, _) in &entries {
            check()?;
            drive.check()?;
            let parent = relative.rsplit_once('/').unwrap().0;
            directory(drive, parent, &mut directories)?;
            let target = drive.target(relative)?;
            let staged = staging.path().join(name);
            let temp = tempfile::NamedTempFile::from_parts(
                fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&staged)
                    .map_err(|e| e.to_string())?,
                tempfile::TempPath::try_from_path(staged).map_err(|e| e.to_string())?,
            );
            crate::publish::no_clobber(temp, &target, |additional| {
                check().map_err(std::io::Error::other)?;
                drive.check().map_err(std::io::Error::other)?;
                if drive.snapshot().available < additional {
                    return Err(std::io::Error::other(
                        "Not enough space to publish extracted file",
                    ));
                }
                Ok(())
            })
            .map_err(|e| e.to_string())?;
            files.push(target);
        }
        Ok(files.len())
    })();
    if let Err(error) = &result {
        let mut cleanup = Vec::new();
        for file in files.iter().rev() {
            if let Err(e) = fs::remove_file(file) {
                cleanup.push(e.to_string());
            }
        }
        for dir in directories.iter().rev() {
            if let Err(e) = fs::remove_dir(dir) {
                cleanup.push(e.to_string());
            }
        }
        if !cleanup.is_empty() {
            return Err(format!("{}; cleanup failed: {}", error, cleanup.join("; ")));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_rolls_back_only_files_published_by_this_archive() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("wiki")).unwrap();
        fs::create_dir(root.path().join("maps")).unwrap();
        let drive = Drive::open(root.path()).unwrap();
        let input = tempfile::tempdir().unwrap();
        let path = input.path().join("batch.zip");
        zip(&path, &[("a.txt", b"one"), ("b.txt", b"two")]);
        let result = extract(&drive, &path, "library/Batch", false, || {
            if root.path().join("library/Batch/a.txt").exists() {
                Err("cancelled".into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert!(!root.path().join("library/Batch").exists());
    }
    fn zip(path: &Path, names: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, data) in names {
            z.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
    }
    #[test]
    fn archive_paths_collisions_and_pdf_filtering() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("wiki")).unwrap();
        fs::create_dir(root.path().join("maps")).unwrap();
        let drive = Drive::open(root.path()).unwrap();
        let source = tempfile::tempdir().unwrap();
        let path = source.path().join("test.zip");
        zip(&path, &[("../escape.pdf", b"bad")]);
        assert!(extract(&drive, &path, "library/Test", true, || Ok(())).is_err());
        zip(&path, &[("book.pdf", b"pdf"), ("readme.txt", b"skip")]);
        assert_eq!(
            extract(&drive, &path, "library/Test", true, || Ok(())).unwrap(),
            1
        );
        assert_eq!(
            fs::read(root.path().join("library/Test/book.pdf")).unwrap(),
            b"pdf"
        );
        assert!(!root.path().join("library/Test/readme.txt").exists());
        assert!(extract(&drive, &path, "library/Test", true, || Ok(())).is_err());
    }
}
