//! Открытые вкладки каталога между запусками: пути и места в них, без текста.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::settings;

/// Больше вкладок не запоминается: все они читаются при запуске.
const MAX_TABS: usize = 100;
/// Столько хранятся сведения о каталоге, в который не возвращаются.
const KEPT: Duration = Duration::from_secs(180 * 24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub path: PathBuf,
    /// Курсор, номер символа.
    pub cursor: usize,
    /// Первая показанная строка.
    pub top: usize,
    /// Просмотр, а не правка.
    pub view: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Group {
    pub tabs: Vec<Tab>,
    pub active: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    pub groups: Vec<Group>,
    pub focus: usize,
    /// Доля левой половины, проценты.
    pub ratio: u16,
}

/// Файл сеанса каталога `root` в каталоге `dir`.
pub fn file(dir: &Path, root: &Path) -> PathBuf {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let sum = Sha256::digest(root.as_os_str().as_encoded_bytes());
    let name: String = sum.iter().take(12).map(|b| format!("{b:02x}")).collect();
    dir.join(format!("{name}.json"))
}

fn to_json(session: &Session) -> Value {
    let tab = |t: &Tab| {
        // Путь не в Unicode в JSON не записать.
        let path = t.path.to_str()?;
        Some(json!({ "path": path, "cursor": t.cursor, "top": t.top, "view": t.view }))
    };
    let group = |g: &Group| {
        let tabs: Vec<Value> = g.tabs.iter().take(MAX_TABS).filter_map(tab).collect();
        json!({ "active": g.active, "tabs": tabs })
    };
    let groups: Vec<Value> = session.groups.iter().map(group).collect();
    json!({ "focus": session.focus, "ratio": session.ratio, "groups": groups })
}

fn from_json(value: &Value) -> Option<Session> {
    let number = |v: &Value, name: &str| v[name].as_u64().and_then(|n| usize::try_from(n).ok());
    let tab = |t: &Value| {
        Some(Tab {
            path: PathBuf::from(t["path"].as_str()?),
            cursor: number(t, "cursor")?,
            top: number(t, "top")?,
            view: t["view"].as_bool()?,
        })
    };
    let group = |g: &Value| {
        let tabs = g["tabs"].as_array()?.iter().take(MAX_TABS);
        Some(Group {
            tabs: tabs.map(tab).collect::<Option<_>>()?,
            active: number(g, "active")?,
        })
    };
    let groups = value["groups"].as_array()?.iter().take(2);
    Some(Session {
        groups: groups.map(group).collect::<Option<_>>()?,
        focus: number(value, "focus")?,
        ratio: number(value, "ratio")?.try_into().ok()?,
    })
}

/// Читает сеанс; непонятный файл всё равно что отсутствующий.
pub fn load(file: &Path) -> Option<Session> {
    from_json(&serde_json::from_slice(&fs::read(file).ok()?).ok()?)
}

/// Записывает сеанс, а без вкладок удаляет прежний. Это удобство, а не данные:
/// неудача не мешает выйти.
pub fn store(file: &Path, session: &Session) {
    if session.groups.iter().all(|g| g.tabs.is_empty()) {
        let _ = fs::remove_file(file);
    } else {
        let _ = settings::create(file, &to_json(session).to_string());
    }
    if let Some(dir) = file.parent() {
        clean(dir, SystemTime::now());
    }
}

fn clean(dir: &Path, now: SystemTime) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let modified = entry.metadata().and_then(|m| m.modified());
        let age = modified.ok().and_then(|m| now.duration_since(m).ok());
        if path.extension().is_some_and(|e| e == "json") && age.is_some_and(|a| a > KEPT) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_is_kept_per_directory() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        let place = dir.path().join("sessions");
        assert_ne!(file(&place, &a), file(&place, &b));
        let session = Session {
            groups: vec![Group {
                tabs: vec![Tab {
                    path: a.join("ж \"1\".md"),
                    cursor: 7,
                    top: 3,
                    view: true,
                }],
                active: 0,
            }],
            focus: 0,
            ratio: 40,
        };
        let at = file(&place, &a);
        store(&at, &session);
        assert_eq!(load(&at), Some(session));
        clean(&place, SystemTime::now() + KEPT / 2);
        assert!(at.exists());
        clean(&place, SystemTime::now() + KEPT * 2);
        assert!(!at.exists());
        for bad in ["", "{}", "{\"focus\":0,\"ratio\":1,\"groups\":[{}]}"] {
            fs::write(&at, bad).unwrap();
            assert_eq!(load(&at), None, "{bad}");
        }
        store(&at, &Session::default());
        assert!(!at.exists());
    }
}
