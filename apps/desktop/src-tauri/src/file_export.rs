use std::{
    io::{self, Write},
    path::Path,
};

pub fn write_atomic(path: &Path, bytes: &[u8], extension: &str) -> Result<(), String> {
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
    {
        return Err(format!("Choose a filename ending in .{extension}."));
    }
    write_atomic_with(path, |file| file.write_all(bytes)).map_err(|error| {
        match error {
            AtomicWriteError::Create => "Could not create an export file in that folder.",
            AtomicWriteError::Write(_) | AtomicWriteError::Sync => {
                "Could not write the export file. The existing destination was preserved."
            }
            AtomicWriteError::Replace => {
                "Could not replace the destination. The existing destination was preserved."
            }
            AtomicWriteError::SyncDirectory => {
                "The export file was saved, but its folder could not be synced."
            }
        }
        .into()
    })
}

pub enum AtomicWriteError<E> {
    Create,
    Write(E),
    Sync,
    Replace,
    SyncDirectory,
}

pub fn write_atomic_with<E>(
    path: &Path,
    write: impl FnOnce(&mut tempfile::NamedTempFile) -> Result<(), E>,
) -> Result<(), AtomicWriteError<E>> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| AtomicWriteError::Create)?;
    write(&mut file).map_err(AtomicWriteError::Write)?;
    file.as_file()
        .sync_all()
        .map_err(|_| AtomicWriteError::Sync)?;
    file.persist(path).map_err(|_| AtomicWriteError::Replace)?;
    sync_directory(parent).map_err(|_| AtomicWriteError::SyncDirectory)
}

pub(crate) fn sync_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_output_is_exact_and_failed_replacement_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics.json");
        let preview = br#"{"schemaVersion":1,"errorCategories":[]}"#;
        write_atomic(&path, preview, "json").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), preview);
        assert!(write_atomic(&path, b"changed", "fit").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), preview);
        assert!(
            write_atomic(
                &dir.path().join("missing/diagnostics.json"),
                preview,
                "json"
            )
            .is_err()
        );
    }
}
