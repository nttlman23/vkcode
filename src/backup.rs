//! Резервные копии: файл, каким он был до первой записи за сеанс. Лежат в
//! каталоге состояния программы, чтобы не попадать в дерево исходных текстов.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::file;
use crate::recovery::fingerprint;

/// Копии, оставшиеся после сбоев, хранятся столько.
const KEPT: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Сколько байт пути попадает в имя копии: имя файла не длиннее 255.
const MAX_NAME: usize = 200;

/// Копия файла `real` в каталоге `dir`. В имени путь, по нему её находит
/// человек, и отпечаток: похожие пути не должны совпасть.
pub fn file(dir: &Path, real: &Path) -> PathBuf {
    let text = real.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let mut name = text.trim_start_matches('/').to_owned();
    name = name.replace(['/', '\\', ':', '?', '*', '"', '<', '>', '|'], "%");
    let mut from = name.len().saturating_sub(MAX_NAME);
    while !name.is_char_boundary(from) {
        from += 1;
    }
    let sum = fingerprint(real.as_os_str().as_encoded_bytes());
    dir.join(format!("{}.{sum:016x}.bak", &name[from..]))
}

/// Записывает копию. Она доступна только владельцу.
pub fn store(copy: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = copy.parent() {
        fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
    }
    file::write_exact(copy, bytes)
}

/// Удаляет старые копии.
pub fn clean(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let modified = entry.metadata().and_then(|m| m.modified());
        let age = modified.ok().and_then(|m| now.duration_since(m).ok());
        if path.extension().is_some_and(|e| e == "bak") && age.is_some_and(|a| a > KEPT) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_readable_short_and_different() {
        let name = |path: &str| {
            let copy = file(Path::new("d"), Path::new(path));
            copy.file_name().unwrap().to_str().unwrap().to_owned()
        };
        assert!(name("/home/я/a.rs").starts_with("home%я%a.rs."));
        assert!(name(r"\\?\C:\код\a.rs").starts_with("C%%код%a.rs."));
        assert_ne!(name("/a/b"), name("/a%b"));
        let long = name(&format!("/{}/main.rs", "ы".repeat(300)));
        assert!(long.len() <= 255 && long.contains("%main.rs."));
    }

    #[test]
    fn only_old_copies_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let place = dir.path().join("backups");
        let copy = file(&place, Path::new("/a"));
        store(&copy, b"text").unwrap();
        clean(&place, SystemTime::now());
        assert_eq!(fs::read(&copy).unwrap(), b"text");
        clean(&place, SystemTime::now() + KEPT + Duration::from_secs(60));
        assert!(!copy.exists());
    }
}
