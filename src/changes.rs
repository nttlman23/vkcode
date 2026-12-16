//! Чем текст отличается от последнего коммита git: строки для меток у номеров
//! и для возврата прежнего.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffOp, capture_diff_slices_deadline};

use crate::buffer::Buffer;
use crate::encoding::{self, Enc};
use crate::git::{self, Committed};

/// Как часто узнавать, не появился ли новый коммит.
const INTERVAL: Duration = Duration::from_secs(3);
/// В более длинных файлах изменения не ищутся.
const MAX_LINES: usize = 50_000;
/// Сравнение идёт при наборе: дольше этого оно становится приблизительным.
const BUDGET: Duration = Duration::from_millis(20);
/// Столько разных строк сравниваются точно: это быстро, а время могло уйти, пока
/// работали другие программы.
const EXACT_LINES: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sign {
    Added,
    Modified,
    /// Под этой строкой (у первой: над ней) были ещё строки.
    Removed,
}

/// Отличие: строки коммита и строки текста на их месте.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

impl Hunk {
    /// Строка, у которой стоит метка.
    pub fn anchor(&self) -> usize {
        match self.new.is_empty() {
            true => self.new.start.saturating_sub(1),
            false => self.new.start,
        }
    }

    fn sign(&self) -> Sign {
        match (self.old.is_empty(), self.new.is_empty()) {
            (_, true) => Sign::Removed,
            (true, _) => Sign::Added,
            _ => Sign::Modified,
        }
    }
}

struct Base {
    id: Vec<u8>,
    bytes: Vec<u8>,
    enc: Enc,
    lines: Vec<String>,
}

#[derive(Default)]
pub struct Changes {
    path: Option<PathBuf>,
    running: Option<Receiver<Committed>>,
    /// Когда снова спросить git.
    next: Option<Instant>,
    base: Option<Base>,
    hunks: Vec<Hunk>,
    /// Текст и кодировка, для которых найдены `hunks`.
    seen: Option<(u64, Enc)>,
}

fn decode(bytes: &[u8], enc: Enc) -> Vec<String> {
    let text = encoding::decode(bytes, Some(enc)).text;
    let line = |l: &str| l.strip_suffix('\r').unwrap_or(l).to_owned();
    text.split('\n').map(line).collect()
}

/// Отличия `new` от `old` по строкам. После `deadline` они приблизительные:
/// соседние сливаются в одно.
fn compare(old: &[&str], new: &[&str], deadline: Instant) -> Vec<Hunk> {
    // Обычно меняется малая часть: одинаковое по краям не сравнивается.
    let pairs = || old.iter().zip(new);
    let head = pairs().take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - head;
    let ends = old.iter().rev().zip(new.iter().rev());
    let tail = ends.take(room).take_while(|(a, b)| a == b).count();
    let small = old.len() + new.len() - 2 * (head + tail) <= EXACT_LINES;
    let ops = capture_diff_slices_deadline(
        Algorithm::Myers,
        &old[head..old.len() - tail],
        &new[head..new.len() - tail],
        (!small).then_some(deadline),
    );
    let changed = ops.iter().filter(|op| !matches!(op, DiffOp::Equal { .. }));
    let shifted = |r: Range<usize>| r.start + head..r.end + head;
    changed
        .map(|op| Hunk {
            old: shifted(op.old_range()),
            new: shifted(op.new_range()),
        })
        .collect()
}

impl Changes {
    /// Спросить git при первой возможности.
    pub fn hurry(&mut self) {
        self.next = None;
    }

    /// Забирает готовое и, если пора, начинает новое чтение. `done`
    /// вызывается из потока по готовности.
    pub fn watch(&mut self, path: &Path, now: Instant, done: impl FnOnce() + Send + 'static) {
        if self.path.as_deref() != Some(path) {
            *self = Self {
                path: Some(path.to_owned()),
                ..Self::default()
            };
        }
        self.collect();
        if self.running.is_some() || self.next.is_some_and(|next| now < next) {
            return;
        }
        self.next = Some(now + INTERVAL);
        let (send, receive) = mpsc::channel();
        let path = path.to_owned();
        let known = self.base.as_ref().map(|b| b.id.clone());
        let started = std::thread::Builder::new()
            .name("git-file".into())
            .spawn(move || {
                let _ = send.send(git::committed(&path, known.as_deref()));
                done();
            });
        self.running = started.is_ok().then_some(receive);
    }

    fn collect(&mut self) {
        let Some(running) = &self.running else { return };
        match running.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Committed::Same) => {}
            Ok(Committed::New(id, bytes)) => {
                self.base = Some(Base {
                    id,
                    bytes,
                    enc: Enc::Utf8,
                    lines: Vec::new(),
                });
                self.seen = None;
            }
            Ok(Committed::Absent) | Err(TryRecvError::Disconnected) => {
                self.base = None;
                self.hunks.clear();
                self.seen = None;
            }
        }
        self.running = None;
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Файл есть в последнем коммите.
    pub fn is_known(&self) -> bool {
        self.base.is_some()
    }

    /// Сравнивает с текстом, если он или коммит изменились.
    pub fn update(&mut self, buffer: &Buffer, enc: Enc) {
        let now = Some((buffer.revision(), enc));
        let Some(base) = self.base.as_mut().filter(|_| self.seen != now) else {
            return;
        };
        if base.lines.is_empty() || base.enc != enc {
            base.lines = decode(&base.bytes, enc);
            base.enc = enc;
        }
        self.seen = now;
        self.hunks.clear();
        if base.lines.len().max(buffer.line_count()) > MAX_LINES {
            return;
        }
        let new: Vec<_> = buffer.line_heads(0, usize::MAX).collect();
        let new: Vec<&str> = new.iter().map(|l| &**l).collect();
        let old: Vec<&str> = base.lines.iter().map(String::as_str).collect();
        self.hunks = compare(&old, &new, Instant::now() + BUDGET);
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    /// Отличие, к которому относится строка.
    pub fn at(&self, line: usize) -> Option<&Hunk> {
        let next = self.hunks.partition_point(|h| h.new.end <= line);
        let around = &self.hunks[next.saturating_sub(1)..(next + 2).min(self.hunks.len())];
        let inside = around.iter().find(|h| h.new.contains(&line));
        inside.or_else(|| {
            around
                .iter()
                .find(|h| h.new.is_empty() && h.anchor() == line)
        })
    }

    pub fn sign(&self, line: usize) -> Option<Sign> {
        self.at(line).map(Hunk::sign)
    }

    /// Правка, которая возвращает на место `hunk` строки коммита.
    pub fn reverted(&self, hunk: &Hunk, buffer: &Buffer) -> Option<(Range<usize>, String)> {
        let eol = buffer.ends.eol.as_str();
        let old = self.base.as_ref()?.lines.get(hunk.old.clone())?.join(eol);
        let new = &hunk.new;
        let count = buffer.line_count();
        let start = buffer.line_start(new.start);
        Some(match (hunk.old.is_empty(), new.is_empty()) {
            (_, true) if new.start < count => (start..start, format!("{old}{eol}")),
            (_, true) => (buffer.len()..buffer.len(), format!("{eol}{old}")),
            (true, _) if new.end < count => (start..buffer.line_start(new.end), old),
            // Последние строки уходят вместе с переводом строки перед ними.
            (true, _) => {
                let start = new.start.checked_sub(1).map_or(0, |l| buffer.line_end(l));
                (start..buffer.len(), old)
            }
            _ => (start..buffer.line_end(new.end - 1), old),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(old: &str, new: &str) -> (Changes, Buffer) {
        let mut c = Changes {
            base: Some(Base {
                id: Vec::new(),
                bytes: old.into(),
                enc: Enc::Utf8,
                lines: Vec::new(),
            }),
            ..Changes::default()
        };
        let buffer = Buffer::new(new);
        c.update(&buffer, Enc::Utf8);
        (c, buffer)
    }

    #[test]
    fn lines_are_marked() {
        use Sign::{Added, Modified, Removed};
        let (c, b) = changes("a\nb\nc\nd\ne\n", "a\nB\nc\ne\nf\n");
        let signs: Vec<_> = (0..b.line_count()).map(|l| c.sign(l)).collect();
        assert_eq!(
            signs,
            [None, Some(Modified), Some(Removed), None, Some(Added), None]
        );
        // Удалено в самом начале: метка у первой строки.
        let (c, _) = changes("a\nb\n", "b\n");
        assert_eq!(c.sign(0), Some(Removed));
        // Другие переводы строк не отличие.
        assert!(changes("a\r\nb\r\n", "a\nb\n").0.hunks().is_empty());
    }

    #[test]
    fn small_difference_is_exact_on_a_busy_computer() {
        let old = ["a", "b", "}", "", "c"];
        let new = ["a", "b2", "}", "new", "", "c"];
        let late = Instant::now() - Duration::from_secs(1);
        assert_eq!(compare(&old, &new, late).len(), 2);
    }

    #[test]
    fn every_difference_can_be_reverted() {
        let texts = [
            "",
            "a",
            "a\n",
            "a\nb\nc\n",
            "b\nc\n",
            "a\nc\n",
            "a\nb\n",
            "a\nb",
            "x\na\nb\nc\ny\n",
            "a\nB\nc\n",
            "\n\na\n",
            "a\r\nb\r\nc\r\n",
        ];
        for old in texts {
            for new in texts {
                let (mut c, mut b) = changes(old, new);
                for _ in 0..10 {
                    let Some(hunk) = c.hunks().first().cloned() else {
                        break;
                    };
                    assert!(c.at(hunk.anchor()).is_some(), "{old:?} {new:?}");
                    let (range, text) = c.reverted(&hunk, &b).unwrap();
                    b.edit(range, &text, None);
                    c.update(&b, Enc::Utf8);
                }
                let plain = |t: &str| t.replace("\r\n", "\n");
                assert_eq!(plain(&b.text()), plain(old), "from {new:?}");
            }
        }
    }
}
