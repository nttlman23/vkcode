//! Файлы проекта: список для быстрого открытия и поиск по содержимому.
//!
//! Обход идёт в отдельном потоке, готовое приходит частями. Поток
//! останавливается, когда получатель больше не нужен.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use ignore::{DirEntry, WalkBuilder};

use crate::encoding;
use crate::file::LARGE;
use crate::search::Search;

/// Столько файлов и столько найденных строк показывается.
const MAX_FILES: usize = 100_000;
const MAX_HITS: usize = 5_000;
/// Часть отдаётся, когда накопилось столько или прошло столько времени.
const BATCH: usize = 500;
const BATCH_TIME: Duration = Duration::from_millis(100);
/// Нулевой байт в начале: файл не текстовый.
const LOOK_BYTES: usize = 8 * 1024;
/// Столько символов строки показывается, из них до совпадения не больше.
const SHOWN: usize = 200;
const BEFORE: usize = 40;

/// Не текст: в списке только мешает.
const BINARY: &[&str] = &[
    "7z", "a", "avi", "bin", "bmp", "bz2", "class", "dll", "dylib", "eot", "exe", "gif", "gz",
    "ico", "jar", "jpeg", "jpg", "lib", "mkv", "mov", "mp3", "mp4", "o", "obj", "odt", "ogg",
    "otf", "pdb", "pdf", "png", "pyc", "rar", "rlib", "so", "tar", "tgz", "tiff", "ttf", "wasm",
    "wav", "webm", "webp", "woff", "woff2", "xlsx", "docx", "xz", "zip", "zst",
];

/// Найденная строка.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: PathBuf,
    /// Номер строки с нуля.
    pub line: usize,
    /// Текст около совпадения.
    pub text: String,
}

#[derive(Debug)]
pub enum News {
    Files(Vec<PathBuf>),
    Hits(Vec<Hit>),
    /// Показано не всё: слишком много.
    Cut,
}

/// Идущая работа.
pub struct Job {
    news: Receiver<News>,
}

impl Job {
    /// Готовое на сейчас и закончена ли работа.
    pub fn collect(&self) -> (Vec<News>, bool) {
        let mut out = Vec::new();
        loop {
            match self.news.try_recv() {
                Ok(news) => out.push(news),
                Err(TryRecvError::Empty) => return (out, false),
                Err(TryRecvError::Disconnected) => return (out, true),
            }
        }
    }
}

type Wake = Box<dyn Fn() + Send>;

fn start(wake: Wake, work: impl FnOnce(&Sender<News>, &Wake) + Send + 'static) -> Job {
    let (send, news) = mpsc::channel();
    // Без потока получатель сразу увидит конец работы.
    let _ = std::thread::Builder::new()
        .name("project".into())
        .spawn(move || {
            work(&send, &wake);
            drop(send);
            wake();
        });
    Job { news }
}

/// Корень проекта для файла: каталог с `.git` над ним, иначе свой каталог.
pub fn root_of(dir: &Path) -> PathBuf {
    let found = dir.ancestors().find(|d| d.join(".git").exists());
    found.unwrap_or(dir).to_owned()
}

fn is_binary_name(path: &Path) -> bool {
    let extension = path.extension().and_then(|e| e.to_str());
    extension.is_some_and(|e| BINARY.contains(&e.to_lowercase().as_str()))
}

/// Обычные файлы под `root` по порядку, без указанных в `.gitignore`. Скрытые
/// видны только в репозитории: там это настройки проекта, а в домашнем
/// каталоге чужие данные.
fn walk(root: &Path, all: bool) -> impl Iterator<Item = PathBuf> {
    let hidden = !all && root_of(root).join(".git").exists();
    WalkBuilder::new(root)
        .hidden(!all && !hidden)
        .require_git(false)
        .sort_by_file_name(Ord::cmp)
        .filter_entry(|e: &DirEntry| e.file_name() != ".git")
        .build()
        .flatten()
        .filter(move |e| {
            e.file_type().is_some_and(|t| t.is_file()) && (all || !is_binary_name(e.path()))
        })
        .map(DirEntry::into_path)
}

/// Список файлов под `root`; пути от него.
pub fn list(root: PathBuf, all: bool, wake: Wake) -> Job {
    start(wake, move |send, wake| {
        let mut batch = Vec::new();
        let mut sent = Instant::now();
        for (number, path) in walk(&root, all).enumerate() {
            if number == MAX_FILES {
                let _ = send.send(News::Cut);
                break;
            }
            batch.push(path.strip_prefix(&root).unwrap_or(&path).to_owned());
            if batch.len() >= BATCH || sent.elapsed() >= BATCH_TIME {
                if send.send(News::Files(std::mem::take(&mut batch))).is_err() {
                    return;
                }
                wake();
                sent = Instant::now();
            }
        }
        let _ = send.send(News::Files(batch));
    })
}

/// Текст файла. `None`: он не текстовый, слишком большой или не читается.
fn text_of(path: &Path) -> Option<String> {
    let size = fs::metadata(path).ok()?.len();
    if size > LARGE as u64 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let wide = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
    if !wide && bytes[..bytes.len().min(LOOK_BYTES)].contains(&0) {
        return None;
    }
    Some(match String::from_utf8(bytes) {
        Ok(text) => text
            .strip_prefix('\u{feff}')
            .map(str::to_owned)
            .unwrap_or(text),
        Err(e) => encoding::decode(e.as_bytes(), None).text,
    })
}

/// Строка около совпадения: без отступа, не длиннее [`SHOWN`].
fn excerpt(line: &str, start: usize) -> String {
    let trimmed = line.trim_start();
    let start = start.saturating_sub(line.len() - trimmed.len());
    let before = trimmed[..start].chars().count();
    let skip = if before > SHOWN - BEFORE {
        before - BEFORE
    } else {
        0
    };
    let mut out = String::new();
    if skip > 0 {
        out.push('…');
    }
    out.extend(trimmed.trim_end().chars().skip(skip).take(SHOWN));
    out
}

/// Строки текста с совпадениями, каждая один раз.
fn hits<'a>(search: &'a Search, path: &'a Path, text: &'a str) -> impl Iterator<Item = Hit> + 'a {
    let (mut line, mut counted) = (0, 0);
    let mut last = None;
    search.matches(text).filter_map(move |m| {
        line += text[counted..m.start].matches('\n').count();
        counted = m.start;
        if last.replace(line) == Some(line) {
            return None;
        }
        let start = text[..m.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[m.start..]
            .find('\n')
            .map_or(text.len(), |i| m.start + i);
        Some(Hit {
            path: path.to_owned(),
            line,
            text: excerpt(&text[start..end], m.start - start),
        })
    })
}

/// Ищет во всех файлах под `root`. `open`: тексты файлов с несохранёнными
/// правками, ищется в них, а не на диске.
pub fn find(
    root: PathBuf,
    all: bool,
    search: Search,
    open: HashMap<PathBuf, String>,
    wake: Wake,
) -> Job {
    start(wake, move |send, wake| {
        let mut batch = Vec::new();
        let mut sent = Instant::now();
        let mut total = 0;
        'files: for path in walk(&root, all) {
            let read;
            let text = match open.get(&path) {
                Some(text) => text,
                None => match text_of(&path) {
                    Some(text) => {
                        read = text;
                        &read
                    }
                    None => continue,
                },
            };
            for hit in hits(&search, &path, text) {
                if total == MAX_HITS {
                    let _ = send.send(News::Hits(std::mem::take(&mut batch)));
                    let _ = send.send(News::Cut);
                    break 'files;
                }
                total += 1;
                batch.push(hit);
            }
            // Пустая часть тоже нужна: по ней видно, что поиск отменён.
            if batch.len() >= BATCH || sent.elapsed() >= BATCH_TIME {
                let some = !batch.is_empty();
                if send.send(News::Hits(std::mem::take(&mut batch))).is_err() {
                    return;
                }
                if some {
                    wake();
                }
                sent = Instant::now();
            }
        }
        let _ = send.send(News::Hits(batch));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Query;

    fn finish(job: Job) -> Vec<News> {
        job.news.iter().collect()
    }

    fn files(root: &Path, all: bool) -> Vec<String> {
        let name = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
        finish(list(root.to_owned(), all, Box::new(|| {})))
            .into_iter()
            .flat_map(|n| match n {
                News::Files(files) => files,
                other => panic!("{other:?}"),
            })
            .map(name)
            .collect()
    }

    fn write(root: &Path, name: &str, text: impl AsRef<[u8]>) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn ignored_hidden_and_binary_files_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, ".gitignore", "target/\n*.log\n");
        write(root, "target/a.rs", "");
        write(root, "x.log", "");
        write(root, "src/b.rs", "");
        write(root, "a.PNG", "");
        write(root, ".config/c.yml", "");
        assert_eq!(files(root, false), ["src/b.rs"]);
        // В репозитории скрытое относится к проекту, сам `.git` нет.
        write(root, ".git/HEAD", "");
        assert_eq!(
            files(root, false),
            [".config/c.yml", ".gitignore", "src/b.rs"]
        );
        assert!(files(root, true).contains(&"a.PNG".to_owned()));
        assert_eq!(root_of(&root.join("src")), root);
    }

    #[test]
    fn lines_are_found_in_any_encoding_and_in_unsaved_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "a.txt", "раз\n  Дело и дело\nдва\n");
        let (old, ..) = encoding_rs::WINDOWS_1251.encode("строка\nэто дело прошлое\n");
        write(root, "b.txt", &old);
        write(root, "c.bin.txt", b"\0\xd0\xb4\xd0\xb5\xd0\xbb\xd0\xbe");
        write(root, "d.txt", "ничего");
        let query = Query {
            text: "дело".into(),
            ..Query::default()
        };
        let open = HashMap::from([(root.join("d.txt"), "\n\nдело".to_owned())]);
        let search = Search::new(query).unwrap();
        let news = finish(find(root.to_owned(), false, search, open, Box::new(|| {})));
        let found: Vec<(String, usize, String)> = news
            .into_iter()
            .flat_map(|n| match n {
                News::Hits(hits) => hits,
                other => panic!("{other:?}"),
            })
            .map(|h| {
                let name = h.path.file_name().unwrap().to_string_lossy().into_owned();
                (name, h.line, h.text)
            })
            .collect();
        let want = |n: &str, l: usize, t: &str| (n.to_owned(), l, t.to_owned());
        assert_eq!(
            found,
            [
                want("a.txt", 1, "Дело и дело"),
                want("b.txt", 1, "это дело прошлое"),
                want("d.txt", 2, "дело"),
            ]
        );
    }

    #[test]
    fn long_lines_are_shown_around_the_match() {
        let line = format!("  {}дело{}", "ж".repeat(1000), "ш".repeat(1000));
        let shown = excerpt(&line, line.find("дело").unwrap());
        assert!(shown.starts_with("…ж") && shown.contains("дело"));
        assert!(shown.chars().count() <= SHOWN + 1);
    }
}
