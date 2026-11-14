//! Publish without replacing existing files, including on macOS exFAT volumes
//! that support neither exclusive rename nor hard links.
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};
use tempfile::{NamedTempFile, PersistError};

pub fn no_clobber(
    temporary: NamedTempFile,
    target: &Path,
    check: impl FnMut(u64) -> io::Result<()>,
) -> io::Result<File> {
    publish_with(temporary, target, check, |file, path| {
        file.persist_noclobber(path)
    })
}

fn publish_with(
    temporary: NamedTempFile,
    target: &Path,
    mut check: impl FnMut(u64) -> io::Result<()>,
    persist: impl FnOnce(NamedTempFile, &Path) -> Result<File, PersistError>,
) -> io::Result<File> {
    let mut temporary = match persist(temporary, target) {
        Ok(file) => return Ok(file),
        Err(error) if error.error.kind() == io::ErrorKind::Unsupported => error.file,
        Err(error) => return Err(error.error),
    };
    // Copying is the portable no-overwrite fallback. Never use plain rename:
    // it could overwrite a file created between the existence check and rename.
    check(temporary.as_file().metadata()?.len())?;
    let mut destination = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(target)?;
    let result = (|| {
        temporary.seek(SeekFrom::Start(0))?;
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut source_hash = Sha256::new();
        loop {
            check(0)?;
            let count = temporary.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            check(count as u64)?;
            destination.write_all(&buffer[..count])?;
            source_hash.update(&buffer[..count]);
        }
        destination.sync_all()?;
        destination.seek(SeekFrom::Start(0))?;
        let mut written_hash = Sha256::new();
        loop {
            check(0)?;
            let count = destination.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            written_hash.update(&buffer[..count]);
        }
        if source_hash.finalize() != written_hash.finalize() {
            return Err(io::Error::other(
                "Published USB file failed checksum verification",
            ));
        }
        check(0)?;
        Ok(())
    })();
    if let Err(error) = result {
        // Close first for Windows, where open files cannot normally be removed.
        drop(destination);
        fs::remove_file(target).map_err(|cleanup| {
            io::Error::other(format!(
                "{error}; could not remove incomplete file {}: {cleanup}",
                target.display()
            ))
        })?;
        return Err(error);
    }
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn unsupported(file: NamedTempFile, _: &Path) -> Result<File, PersistError> {
        Err(PersistError {
            error: io::ErrorKind::Unsupported.into(),
            file,
        })
    }
    fn temporary(folder: &Path) -> NamedTempFile {
        let mut file = NamedTempFile::new_in(folder).unwrap();
        file.write_all(b"verified content").unwrap();
        file
    }
    #[test]
    fn unsupported_rename_copies_from_start_and_keeps_existing_files() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("map.pmtiles");
        let mut required = 0;
        publish_with(
            temporary(folder.path()),
            &target,
            |size| {
                required = required.max(size);
                Ok(())
            },
            unsupported,
        )
        .unwrap();
        assert_eq!(required, 16);
        assert_eq!(fs::read(&target).unwrap(), b"verified content");
        assert_eq!(
            publish_with(temporary(folder.path()), &target, |_| Ok(()), unsupported)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&target).unwrap(), b"verified content");
    }
    #[test]
    fn cancelled_fallback_removes_incomplete_destination() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("map.pmtiles");
        let mut calls = 0;
        let error = publish_with(
            temporary(folder.path()),
            &target,
            |_| {
                calls += 1;
                if calls >= 4 {
                    Err(io::Error::other("cancelled"))
                } else {
                    Ok(())
                }
            },
            unsupported,
        )
        .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert!(!target.exists());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }
    #[test]
    fn capacity_failure_does_not_create_destination() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("map.pmtiles");
        assert!(publish_with(
            temporary(folder.path()),
            &target,
            |_| Err(io::Error::other("Not enough space")),
            unsupported
        )
        .is_err());
        assert!(!target.exists());
    }
}
