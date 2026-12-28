//! Place files fetched through RDP in the folder chosen by the user.
use std::path::{Path, PathBuf};

pub fn bring_in(from: &Path, into: &Path) -> std::io::Result<Vec<PathBuf>> {
    fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
        if from.is_dir() {
            std::fs::create_dir_all(to)?;
            for e in std::fs::read_dir(from)? {
                let e = e?;
                copy_all(&e.path(), &to.join(e.file_name()))?;
            }
            Ok(())
        } else {
            std::fs::copy(from, to).map(|_| ())
        }
    }
    std::fs::create_dir_all(into)?;
    let mut placed = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(from)?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        let mut to = into.join(&name);
        let mut k = 2;
        while to.exists() {
            to = into.join(super::clip::numbered(&name, k));
            k += 1;
        }
        // Moved where it can be (the same disk), else copied.
        if std::fs::rename(e.path(), &to).is_err() {
            copy_all(&e.path(), &to)?;
            if e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            } else {
                let _ = std::fs::remove_file(e.path());
            }
        }
        placed.push(to);
    }
    Ok(placed)
}
