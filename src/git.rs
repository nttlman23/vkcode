//! Состояние git для панели файлов: что изменено, что в индексе, что новое.
//!
//! Состояние берётся у установленной программы `git` (`git status`), в
//! отдельном потоке: в большом репозитории это может занять время. Нет git
//! или каталог не в репозитории: состояния нет, панель как раньше.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Состояние файла. Порядок по важности: каталог показывает самое важное
/// из того, что в нём.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Не отслеживается и не должен (`.gitignore`). На каталог выше не влияет.
    Ignored,
    /// Новый, git о нём не знает.
    Untracked,
    /// Новый, добавлен в индекс.
    Added,
    /// Изменение в индексе, после него не правился.
    Staged,
    /// Изменён и не добавлен в индекс.
    Modified,
    /// Конфликт слияния.
    Conflict,
}

impl Status {
    /// Буква справа от имени.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Ignored => "",
            Self::Untracked => "U",
            Self::Added => "A",
            Self::Staged => "S",
            Self::Modified => "M",
            Self::Conflict => "!",
        }
    }
}

/// Состояние всех файлов под корнем панели; пути от корня панели.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    files: HashMap<PathBuf, Status>,
    /// Самое важное состояние внутри каталога.
    dirs: HashMap<PathBuf, Status>,
    /// Каталоги целиком новые или игнорируемые: всё внутри такое же.
    whole: HashMap<PathBuf, Status>,
}

/// Путь из вывода git. В Windows git пишет UTF-8.
fn path_of(bytes: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Состояние по двум буквам `XY` из `git status --porcelain`.
fn classify(x: u8, y: u8) -> Status {
    match (x, y) {
        (b'?', b'?') => Status::Untracked,
        (b'!', b'!') => Status::Ignored,
        (b'U', _) | (_, b'U') | (b'A', b'A') | (b'D', b'D') => Status::Conflict,
        (_, b'M' | b'D' | b'T') => Status::Modified,
        (b'A', _) => Status::Added,
        _ => Status::Staged,
    }
}

impl Snapshot {
    /// Разбирает вывод `git status --porcelain=v1 -z`. `prefix`: путь корня
    /// панели от корня репозитория (`git rev-parse --show-prefix`), в git пути
    /// от корня репозитория.
    pub fn parse(prefix: &[u8], status: &[u8]) -> Self {
        let mut snapshot = Self::default();
        let mut fields = status.split(|&b| b == 0);
        while let Some(field) = fields.next() {
            let [x, y, b' ', path @ ..] = field else {
                continue;
            };
            // Переименование и копия: дальше старое имя.
            if matches!(x, b'R' | b'C') || matches!(y, b'R' | b'C') {
                fields.next();
            }
            let Some(path) = path.strip_prefix(prefix) else {
                continue;
            };
            let dir = path.ends_with(b"/");
            let path = path_of(path.strip_suffix(b"/").unwrap_or(path));
            if path.as_os_str().is_empty() {
                continue;
            }
            let status = classify(*x, *y);
            if dir {
                snapshot.whole.insert(path.clone(), status);
            } else {
                snapshot.files.insert(path.clone(), status);
            }
            if status == Status::Ignored {
                continue;
            }
            // Каталоги выше узнают о самом важном внутри.
            let mut dir = if dir {
                Some(path.as_path())
            } else {
                path.parent()
            };
            while let Some(d) = dir.filter(|d| !d.as_os_str().is_empty()) {
                let known = snapshot.dirs.entry(d.to_owned()).or_insert(status);
                *known = (*known).max(status);
                dir = d.parent();
            }
        }
        snapshot
    }

    /// Состояние файла или каталога; путь от корня панели.
    pub fn of(&self, path: &Path, dir: bool) -> Option<Status> {
        let own = if dir {
            self.dirs.get(path).or_else(|| self.whole.get(path))
        } else {
            self.files.get(path)
        };
        if let Some(status) = own {
            return Some(*status);
        }
        // Внутри нового или игнорируемого каталога.
        path.ancestors()
            .skip(1)
            .find_map(|a| self.whole.get(a))
            .copied()
    }
}

/// Запускает `git` в каталоге `dir`. `None`: git нет или он не справился.
fn git<A: AsRef<OsStr>>(dir: &Path, args: &[A]) -> Option<Vec<u8>> {
    let output = Command::new("git")
        // Монитор файловой системы из конфига репозитория запустил бы чужую
        // программу; блокировки индекса помешали бы git самого пользователя.
        .args(["-c", "core.fsmonitor=false", "--no-optional-locks", "-C"])
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then_some(output.stdout)
}

/// Читает состояние каталога. `None`: не репозиторий или нет git.
pub fn read(dir: &Path) -> Option<Snapshot> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.trim_ascii_end();
    let status = git(
        dir,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=normal",
            "--ignored=matching",
            "--",
            ".",
        ],
    )?;
    Some(Snapshot::parse(prefix, &status))
}

/// Файл в последнем коммите.
#[derive(Debug, PartialEq, Eq)]
pub enum Committed {
    /// Тот же, что уже известен.
    Same,
    /// Номер содержимого и оно само.
    New(Vec<u8>, Vec<u8>),
    /// Его там нет, или это не репозиторий, или нет git.
    Absent,
}

/// Вместо содержимого в коммите лежит указатель Git LFS.
const LFS: &[u8] = b"version https://git-lfs";

/// Содержимое файла в последнем коммите. `known`: номер уже известного.
pub fn committed(path: &Path, known: Option<&[u8]>) -> Committed {
    let read = || {
        // У ссылки в коммите только путь, нужен сам файл.
        // В Windows `canonicalize` дал бы путь вида `\\?\C:\`, git его не понимает.
        let path = match cfg!(windows) {
            true => std::path::absolute(path).ok()?,
            false => path.canonicalize().ok()?,
        };
        let (dir, name) = (path.parent()?, path.file_name()?);
        let mut spec = OsString::from("HEAD:./");
        spec.push(name);
        let args = [
            "rev-parse".into(),
            "--verify".into(),
            "--quiet".into(),
            spec,
        ];
        let id = git(dir, &args)?.trim_ascii_end().to_owned();
        if known == Some(&*id) {
            return Some(Committed::Same);
        }
        let name = String::from_utf8(id.clone()).ok()?;
        let bytes = git(dir, &["cat-file", "blob", &name])?;
        let usable = bytes.len() <= crate::file::LARGE && !bytes.starts_with(LFS);
        usable.then_some(Committed::New(id, bytes))
    };
    read().unwrap_or(Committed::Absent)
}

/// Чтение в отдельном потоке: одно за раз, результат забирается без
/// ожидания.
#[derive(Default)]
pub struct Watcher {
    /// Каталог, который читается или прочитан.
    dir: PathBuf,
    running: Option<Receiver<Option<Snapshot>>>,
    snapshot: Option<Snapshot>,
}

impl Watcher {
    /// Состояние каталога `dir`, если оно прочитано.
    pub fn snapshot(&self, dir: &Path) -> Option<&Snapshot> {
        self.snapshot.as_ref().filter(|_| self.dir == dir)
    }

    /// Читается или прочитан каталог `dir`.
    pub fn is_for(&self, dir: &Path) -> bool {
        self.dir == dir
    }

    /// Начинает чтение, если прежнее закончено. Другой каталог: прежнее
    /// забывается. `done` вызывается из потока по готовности.
    pub fn start(&mut self, dir: &Path, done: impl FnOnce() + Send + 'static) {
        if self.dir != dir {
            self.clear();
            self.dir = dir.to_owned();
        }
        if self.running.is_some() {
            return;
        }
        let (send, receive) = mpsc::channel();
        let dir = dir.to_owned();
        let started = std::thread::Builder::new()
            .name("git".into())
            .spawn(move || {
                let _ = send.send(read(&dir));
                done();
            });
        if started.is_ok() {
            self.running = Some(receive);
        }
    }

    /// Забирает готовое чтение. `true`: состояние изменилось.
    pub fn collect(&mut self) -> bool {
        let Some(receive) = &self.running else {
            return false;
        };
        let got = match receive.try_recv() {
            Ok(got) => got,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.running = None;
        let changed = got != self.snapshot;
        self.snapshot = got;
        changed
    }

    /// Ждёт чтение до конца (для тестов и первого показа).
    pub fn wait(&mut self) -> bool {
        let Some(receive) = self.running.take() else {
            return false;
        };
        let got = receive.recv().ok().flatten();
        let changed = got != self.snapshot;
        self.snapshot = got;
        changed
    }

    /// Забывает состояние: другой корень или git выключен.
    pub fn clear(&mut self) {
        self.running = None;
        self.snapshot = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &[u8] = b"M  c.md\0 M sub/a.md\0A  sub/deep/b2.md\0R  sub/deep/bb.md\0sub/deep/b.md\0?? sub/new.md\0?? sub/newdir/\0!! ign/\0!! sub/x.log\0UU sub/both.md\0MM d.md\0";

    #[test]
    fn statuses_are_read_from_porcelain() {
        let s = Snapshot::parse(b"", STATUS);
        let of = |p: &str, dir: bool| s.of(Path::new(p), dir);
        assert_eq!(of("c.md", false), Some(Status::Staged));
        assert_eq!(of("d.md", false), Some(Status::Modified));
        assert_eq!(of("sub/a.md", false), Some(Status::Modified));
        assert_eq!(of("sub/deep/b2.md", false), Some(Status::Added));
        assert_eq!(of("sub/deep/bb.md", false), Some(Status::Staged));
        // Старое имя переименованного не считается файлом.
        assert_eq!(of("sub/deep/b.md", false), None);
        assert_eq!(of("sub/new.md", false), Some(Status::Untracked));
        assert_eq!(of("sub/newdir", true), Some(Status::Untracked));
        assert_eq!(of("sub/newdir/z.md", false), Some(Status::Untracked));
        assert_eq!(
            of("sub/newdir/in/deeper.md", false),
            Some(Status::Untracked)
        );
        assert_eq!(of("ign", true), Some(Status::Ignored));
        assert_eq!(of("ign/q", false), Some(Status::Ignored));
        assert_eq!(of("sub/x.log", false), Some(Status::Ignored));
        assert_eq!(of("sub/both.md", false), Some(Status::Conflict));
        assert_eq!(of("same.md", false), None);
        // Каталог: самое важное внутри; игнорируемое не в счёт.
        assert_eq!(of("sub", true), Some(Status::Conflict));
        assert_eq!(
            of("sub/deep", true),
            Some(Status::Added.max(Status::Staged))
        );
        assert_eq!(of("other", true), None);
    }

    #[test]
    fn paths_are_taken_from_the_panel_root() {
        let s = Snapshot::parse(b"sub/", STATUS);
        assert_eq!(s.of(Path::new("a.md"), false), Some(Status::Modified));
        assert_eq!(s.of(Path::new("newdir"), true), Some(Status::Untracked));
        assert_eq!(s.of(Path::new("deep"), true), Some(Status::Staged));
        assert_eq!(s.of(Path::new("c.md"), false), None);
        // Сам корень панели не строка дерева.
        assert_eq!(Snapshot::parse(b"sub/", b"?? sub/\0"), Snapshot::default());
    }

    #[test]
    fn broken_output_is_skipped() {
        for status in [
            &b""[..],
            b"\0",
            b"M",
            b"MM",
            b"R  a\0",
            b"\xff\xfe x\0",
            b"?? \0",
        ] {
            let _ = Snapshot::parse(b"", status);
        }
    }

    fn run(dir: &Path, args: &[&str]) {
        let done = Command::new("git").arg("-C").arg(dir).args(args).output();
        assert!(done.is_ok_and(|o| o.status.success()), "git {args:?}");
    }

    /// С настоящим git, если он есть.
    #[test]
    fn real_repository() {
        if Command::new("git").arg("--version").output().is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(read(root), None, "not a repository");
        run(root, &["init", "-q"]);
        run(root, &["config", "user.email", "test@example.com"]);
        run(root, &["config", "user.name", "test"]);
        std::fs::create_dir(root.join("каталог")).unwrap();
        std::fs::write(root.join("каталог/старый.md"), "a").unwrap();
        std::fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        run(root, &["add", "-A"]);
        run(root, &["commit", "-qm", "first"]);
        std::fs::write(root.join("каталог/старый.md"), "b").unwrap();
        std::fs::write(root.join("новый.md"), "").unwrap();
        std::fs::write(root.join("x.log"), "").unwrap();

        let mut watcher = Watcher::default();
        watcher.start(root, || {});
        assert!(watcher.wait());
        assert!(watcher.snapshot(&root.join("каталог")).is_none());
        let s = watcher.snapshot(root).unwrap();
        assert_eq!(
            s.of(Path::new("каталог/старый.md"), false),
            Some(Status::Modified)
        );
        assert_eq!(s.of(Path::new("каталог"), true), Some(Status::Modified));
        assert_eq!(s.of(Path::new("новый.md"), false), Some(Status::Untracked));
        assert_eq!(s.of(Path::new("x.log"), false), Some(Status::Ignored));
        assert_eq!(s.of(Path::new(".gitignore"), false), None);
        // Из подкаталога пути от него.
        let sub = read(&root.join("каталог")).unwrap();
        assert_eq!(
            sub.of(Path::new("старый.md"), false),
            Some(Status::Modified)
        );
        assert_eq!(sub.of(Path::new("новый.md"), false), None);
        // Ничего не поменялось: и сообщать не о чем.
        watcher.start(root, || {});
        assert!(!watcher.wait());
        // Другой каталог: прежнее состояние забыто.
        watcher.start(&root.join("каталог"), || {});
        assert!(watcher.snapshot(root).is_none());
        assert!(watcher.wait());
    }
}
