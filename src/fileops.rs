//! Создание, переименование и удаление файлов и каталогов из панели файлов.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Что не так с именем, введённым пользователем.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadName {
    Empty,
    /// Внутри имени разделитель каталогов: создаётся и переименовывается только
    /// то, что лежит прямо в каталоге.
    Separator,
    /// `.` и `..`.
    Dots,
    Exists,
}

/// Новое имя: что создать.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    /// Имя кончалось разделителем: нужен каталог.
    pub dir: bool,
}

fn is_separator(c: char) -> bool {
    c == '/' || (cfg!(windows) && c == '\\')
}

/// Разбирает имя. Разделитель в конце означает каталог.
pub fn parse_name(text: &str) -> Result<Name, BadName> {
    let text = text.trim();
    let name = text.trim_end_matches(is_separator);
    let dir = name.len() != text.len();
    if name.is_empty() {
        return Err(BadName::Empty);
    }
    if name.contains(is_separator) {
        return Err(BadName::Separator);
    }
    if name == "." || name == ".." {
        return Err(BadName::Dots);
    }
    Ok(Name {
        name: name.to_owned(),
        dir,
    })
}

#[derive(Debug)]
pub enum Failure {
    Name(BadName),
    Io(io::Error),
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::AlreadyExists {
            Self::Name(BadName::Exists)
        } else {
            Self::Io(e)
        }
    }
}

/// Создаёт пустой файл или каталог в `dir`. Существующее не трогается.
pub fn create(dir: &Path, text: &str) -> Result<(PathBuf, bool), Failure> {
    let name = parse_name(text).map_err(Failure::Name)?;
    let path = dir.join(&name.name);
    if name.dir {
        fs::create_dir(&path)?;
    } else {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
    }
    Ok((path, name.dir))
}

/// Есть ли в каталоге запись точно с этим именем, с учётом регистра. Если
/// каталог не читается, считается, что есть.
fn is_listed(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return true;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    fs::read_dir(dir).map_or(true, |mut entries| {
        entries.any(|e| e.map_or(true, |e| e.file_name() == name))
    })
}

/// Переименовывает в том же каталоге. Чужой файл под новым именем не
/// затирается; смена только регистра букв разрешена.
pub fn rename(old: &Path, text: &str) -> Result<PathBuf, Failure> {
    let name = parse_name(text).map_err(Failure::Name)?;
    let new = old.with_file_name(&name.name);
    if new == old {
        return Ok(new);
    }
    let same_letters = old
        .file_name()
        .is_some_and(|o| o.to_string_lossy().to_lowercase() == name.name.to_lowercase());
    // Без учёта регистра (Windows, macOS) под новым именем виден сам файл, но в
    // каталоге он записан под старым. С учётом (Linux) это может быть другой.
    if fs::symlink_metadata(&new).is_ok() && (!same_letters || is_listed(&new)) {
        return Err(Failure::Name(BadName::Exists));
    }
    fs::rename(old, &new)?;
    Ok(new)
}

/// Переносит в корзину системы.
pub fn to_trash(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut context = trash::TrashContext::default();
    // Через Finder macOS спросил бы разрешение управлять им, а без экрана
    // ждал бы ответа вечно.
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        context.set_delete_method(DeleteMethod::NsFileManager);
    }
    context.delete(path).map_err(|e| e.to_string())
}

/// Удаляет насовсем: файл, ссылку (но не то, на что она ведёт) или каталог со
/// всем содержимым.
pub fn remove(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
    } else if meta.is_symlink() && cfg!(windows) && fs::metadata(path).is_ok_and(|m| m.is_dir()) {
        // Ссылка на каталог в Windows удаляется как каталог.
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

/// Путь `path` после того, как `from` стал `to`: сам переименованный или
/// что-то внутри переименованного каталога.
pub fn moved(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_owned()
    } else {
        to.join(rest)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        let ok = |text: &str, name: &str, dir: bool| {
            let want = Name {
                name: name.into(),
                dir,
            };
            assert_eq!(parse_name(text), Ok(want), "{text}");
        };
        ok("заметка.md", "заметка.md", false);
        ok("  с пробелами.md ", "с пробелами.md", false);
        ok("каталог/", "каталог", true);
        ok("каталог//", "каталог", true);
        ok(".hidden", ".hidden", false);
        for (text, bad) in [
            ("", BadName::Empty),
            ("  ", BadName::Empty),
            ("/", BadName::Empty),
            ("a/b.md", BadName::Separator),
            ("/a", BadName::Separator),
            (".", BadName::Dots),
            ("../", BadName::Dots),
        ] {
            assert_eq!(parse_name(text), Err(bad), "{text}");
        }
        assert_eq!(parse_name("a\\b").is_err(), cfg!(windows));
    }

    fn bad(result: Result<impl std::fmt::Debug, Failure>) -> BadName {
        match result {
            Err(Failure::Name(bad)) => bad,
            other => panic!("expected a bad name, got {other:?}"),
        }
    }

    #[test]
    fn create_rename_and_remove() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let (file, is_dir) = create(dir, "новый.md").unwrap();
        assert!(!is_dir && file.is_file() && fs::read(&file).unwrap().is_empty());
        fs::write(&file, "текст").unwrap();
        assert_eq!(bad(create(dir, "новый.md")), BadName::Exists);
        assert_eq!(fs::read_to_string(&file).unwrap(), "текст", "kept");
        assert_eq!(bad(create(dir, "a/b")), BadName::Separator);

        let (sub, is_dir) = create(dir, "каталог/").unwrap();
        assert!(is_dir && sub.is_dir());
        fs::write(sub.join("внутри.md"), "").unwrap();

        // Переименование не затирает чужое, но меняет регистр букв.
        assert_eq!(bad(rename(&file, "каталог")), BadName::Exists);
        let upper = rename(&file, "Новый.md").unwrap();
        assert_eq!(upper, dir.join("Новый.md"));
        assert_eq!(fs::read_to_string(&upper).unwrap(), "текст");
        assert_eq!(rename(&upper, "Новый.md").unwrap(), upper);
        let renamed = rename(&sub, "другой").unwrap();
        assert!(renamed.join("внутри.md").is_file() && !sub.exists());

        remove(&renamed).unwrap();
        remove(&upper).unwrap();
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
        assert!(remove(&upper).is_err());
    }

    /// Имена различаются только регистром, а файлы разные.
    #[test]
    fn rename_keeps_a_file_that_differs_in_case() {
        let dir = tempfile::tempdir().unwrap();
        let (lower, upper) = (dir.path().join("readme.md"), dir.path().join("README.md"));
        fs::write(&upper, "важное").unwrap();
        if lower.exists() {
            // Файловая система без учёта регистра: двух таких файлов не бывает.
            return;
        }
        fs::write(&lower, "другое").unwrap();
        assert_eq!(bad(rename(&lower, "README.md")), BadName::Exists);
        assert_eq!(fs::read_to_string(&upper).unwrap(), "важное");
        assert_eq!(fs::read_to_string(&lower).unwrap(), "другое");
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_link_keeps_what_it_points_to() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("цель");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("файл"), "").unwrap();
        let link = dir.path().join("ссылка");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        remove(&link).unwrap();
        assert!(target.join("файл").is_file() && fs::symlink_metadata(&link).is_err());
    }

    #[test]
    fn paths_follow_a_rename() {
        let (from, to) = (Path::new("/a/b"), Path::new("/a/c"));
        assert_eq!(moved(Path::new("/a/b"), from, to), Some(to.to_owned()));
        let inside = moved(Path::new("/a/b/d/e.md"), from, to);
        assert_eq!(inside, Some(PathBuf::from("/a/c/d/e.md")));
        assert_eq!(moved(Path::new("/a/bb"), from, to), None);
    }
}
