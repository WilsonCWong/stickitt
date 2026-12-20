//! Where Stick-itt keeps its files.

use std::path::{Path, PathBuf};

/// Next to the program, makes the copy portable.
const MARKER: &str = "portable.txt";

/// The program's folder, if this is a portable copy.
pub fn portable() -> Option<PathBuf> {
    // Inside a signed bundle on macOS.
    if cfg!(target_os = "macos") {
        return None;
    }
    portable_in(std::env::current_exe().ok()?.parent()?)
}

fn portable_in(app: &Path) -> Option<PathBuf> {
    app.join(MARKER).is_file().then(|| app.to_path_buf())
}

/// Where notes and settings live. Builds before the rename used a "Stick-it" folder: it is
/// moved on first launch, or kept in use if it can't be moved (e.g. the old copy is running).
pub fn data_dir() -> PathBuf {
    if let Some(app) = portable() {
        return app.join("data");
    }
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    let (dir, old) = (base.join("Stick-itt"), base.join("Stick-it"));
    if !dir.exists() && old.is_dir() && std::fs::rename(&old, &dir).is_err() {
        return old;
    }
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_makes_a_copy_portable() {
        let dir = std::env::temp_dir().join(format!("stickit-portable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(portable_in(&dir), None);
        std::fs::write(dir.join(MARKER), "").unwrap();
        assert_eq!(portable_in(&dir), Some(dir.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
