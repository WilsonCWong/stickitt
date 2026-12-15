//! Notes as Markdown files: one note, or every note into a dated folder.

use std::io;
use std::path::{Path, PathBuf};

/// The folder exports go to: the configured one, or Documents/Stick-itt (`exports` beside a
/// portable copy, which also resolves relative paths).
pub fn folder(configured: &str) -> PathBuf {
    folder_of(configured, crate::paths::portable().as_deref())
}

fn folder_of(configured: &str, portable: Option<&Path>) -> PathBuf {
    let configured = configured.trim();
    if let Some(app) = portable {
        return app.join(if configured.is_empty() { "exports" } else { configured });
    }
    if !configured.is_empty() {
        return PathBuf::from(configured);
    }
    dirs::document_dir().or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from(".")).join("Stick-itt")
}

/// A file name for a note titled `title`: no characters a file system rejects, no reserved
/// Windows names, and not too long.
pub fn file_name(title: &str) -> String {
    let mut name: String =
        title
            .chars()
            .map(|c| {
                if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                    ' '
                } else {
                    c
                }
            })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    name = name.chars().take(80).collect::<String>().trim_end_matches(['.', ' ']).to_string();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    if name.is_empty() || reserved {
        name = format!("Note {name}").trim().to_string();
    }
    name
}

/// `dir/name.md`, or `dir/name (2).md` and so on when taken.
fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(format!("{name}.md"));
    if !first.exists() {
        return first;
    }
    (2..).map(|n| dir.join(format!("{name} ({n}).md"))).find(|p| !p.exists()).unwrap_or(first)
}

/// Writes one note into `dir` and returns the file.
pub fn write_note(dir: &Path, title: &str, body: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = free_path(dir, &file_name(title));
    std::fs::write(&path, body)?;
    Ok(path)
}

/// Writes every note, as (title, body), into a new dated folder inside `dir`; returns the folder.
pub fn write_all(dir: &Path, notes: &[(String, String)]) -> io::Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M");
    let mut folder = dir.join(format!("Stick-itt {stamp}"));
    let mut n = 2;
    while folder.exists() {
        folder = dir.join(format!("Stick-itt {stamp} ({n})"));
        n += 1;
    }
    std::fs::create_dir_all(&folder)?;
    for (title, body) in notes {
        std::fs::write(free_path(&folder, &file_name(title)), body)?;
    }
    Ok(folder)
}

/// Shows `path` in Explorer or Finder, selected; a folder opens.
pub fn reveal(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let arg =
            if path.is_dir() { format!("\"{}\"", path.display()) } else { format!("/select,\"{}\"", path.display()) };
        let _ = std::process::Command::new("explorer").raw_arg(arg).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if !path.is_dir() {
            cmd.arg("-R");
        }
        let _ = cmd.arg(path).spawn();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_portable_copy_exports_into_its_own_folder() {
        let app = Path::new("app");
        assert_eq!(folder_of("", Some(app)), app.join("exports"));
        assert_eq!(folder_of("my notes", Some(app)), app.join("my notes"));
        let elsewhere = std::env::temp_dir();
        assert_eq!(folder_of(&elsewhere.to_string_lossy(), Some(app)), elsewhere);
        assert_eq!(folder_of("my notes", None), Path::new("my notes"));
        assert!(folder_of("", None).ends_with("Stick-itt"));
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_name("Release v2.4"), "Release v2.4");
        assert_eq!(file_name("Q3: pipeline / plan?"), "Q3 pipeline plan");
        assert_eq!(file_name("  ...  "), "Note");
        assert_eq!(file_name("con"), "Note con");
        assert_eq!(file_name("COM1.txt"), "Note COM1.txt");
        assert_eq!(file_name("Compiler notes"), "Compiler notes");
        assert!(file_name(&"x".repeat(200)).chars().count() <= 80);
    }

    #[test]
    fn exports_write_files_without_clobbering() {
        let dir = std::env::temp_dir().join(format!("stickitt-export-test-{}", std::process::id()));
        let a = write_note(&dir, "Plan", "# Plan\n- one").unwrap();
        let b = write_note(&dir, "Plan", "# Plan\n- two").unwrap();
        assert_ne!(a, b);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "# Plan\n- one");
        assert!(b.file_name().unwrap().to_string_lossy().ends_with("(2).md"));
        let all = write_all(&dir, &[("A".into(), "a".into()), ("A".into(), "b".into())]).unwrap();
        assert_eq!(std::fs::read_dir(&all).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
