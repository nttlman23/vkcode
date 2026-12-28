//! Ссылки в выводе консоли: гиперссылки терминала (OSC 8), у которых адрес
//! спрятан под текстом, и адреса, написанные как есть.
//!
//! `vt100` гиперссылок не знает, и хранить адрес в ячейке ему негде. Поэтому к
//! каждому знаку ссылки приписывается метка: два знака нулевой ширины с её
//! номером. Метка лежит в ячейке вместе со знаком и движется с ним при
//! прокрутке, перерисовке и стирании. Перед показом и копированием она убирается.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use linkify::{LinkFinder, LinkKind};
use unicode_width::UnicodeWidthChar;

/// Знаки меток: не назначены в Юникоде, по стандарту не показываются и ширины
/// не имеют, в настоящем тексте не встречаются.
const TAG_FIRST: u32 = 0xE01F0;
const TAG_LAST: u32 = 0xE0FFF;
const TAG_BASE: u32 = TAG_LAST - TAG_FIRST + 1;
/// Столько адресов хранится. Номера не повторяются, поэтому старая ссылка
/// перестаёт открываться, но не ведёт на чужой адрес.
const KEPT: usize = 10_000;
/// Адреса длиннее не запоминаются.
const MAX_URL: usize = 4096;

fn is_tag(c: char) -> bool {
    (TAG_FIRST..=TAG_LAST).contains(&u32::from(c))
}

fn tag(id: u32) -> String {
    [id / TAG_BASE, id % TAG_BASE]
        .iter()
        .filter_map(|n| char::from_u32(TAG_FIRST + n))
        .collect()
}

/// Номер ссылки в содержимом ячейки.
fn tagged(contents: &str) -> Option<u32> {
    let mut digits = contents
        .chars()
        .filter(|c| is_tag(*c))
        .map(|c| u32::from(c) - TAG_FIRST);
    Some(digits.next()? * TAG_BASE + digits.next()?)
}

/// Текст без меток.
pub fn clean(text: &str) -> Cow<'_, str> {
    match text.contains(is_tag) {
        true => text.chars().filter(|c| !is_tag(*c)).collect(),
        false => text.into(),
    }
}

/// Что сейчас разбирается в выводе. Границы те же, что у разбора в `vt100`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Text,
    Escape,
    /// После `ESC [`: скобка ещё не передана.
    Bracket,
    Csi,
    Osc,
    /// DCS, SOS, PM, APC: до ESC.
    Skip,
}

/// Помечает текст гиперссылок в выводе и помнит их адреса. Вывод может
/// приходить любыми частями.
#[derive(Default)]
pub struct Hyperlinks {
    state: State,
    /// Начало знака UTF-8, остальное ещё не пришло.
    partial: Vec<u8>,
    osc: Vec<u8>,
    /// Ссылка, внутри которой идёт текст.
    active: Option<u32>,
    /// Метка к последнему знаку. Ставится после его диакритики и выбора вида
    /// (U+FE0F): `vt100` учитывает их, только если они идут сразу за знаком.
    pending: Option<u32>,
    next: u32,
    urls: BTreeMap<u32, String>,
    ids: HashMap<String, u32>,
}

impl Hyperlinks {
    /// Вывод с метками для `vt100`. Заодно заменяет `CSI s` и `CSI u`, которых
    /// он не знает.
    pub fn mark(&mut self, output: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(output.len());
        for &byte in output {
            match self.state {
                State::Text => self.text(byte, &mut out),
                State::Escape if byte == b'[' => self.state = State::Bracket,
                State::Escape => {
                    out.push(byte);
                    self.state = match byte {
                        b']' => {
                            self.osc.clear();
                            State::Osc
                        }
                        b'P' | b'X' | b'^' | b'_' => State::Skip,
                        0x18 | 0x1a => State::Text,
                        // Полный сброс терминала.
                        b'c' => {
                            self.active = None;
                            State::Text
                        }
                        0x30..=0x7e => State::Text,
                        _ => State::Escape,
                    };
                }
                // Запомнить и вернуть место курсора. `vt100` знает для этого
                // только ESC 7 и ESC 8, а opencode запоминает его через CSI:
                // после выхода из него приглашение вставало поверх старого
                // вывода, и за командой оставались чужие знаки.
                State::Bracket if byte == b's' || byte == b'u' => {
                    out.push(if byte == b's' { b'7' } else { b'8' });
                    self.state = State::Text;
                }
                State::Bracket | State::Csi => {
                    if self.state == State::Bracket {
                        out.push(b'[');
                    }
                    out.push(byte);
                    self.state = match byte {
                        0x1b => State::Escape,
                        0x18 | 0x1a | 0x40..=0x7e => State::Text,
                        _ => State::Csi,
                    };
                }
                State::Osc => {
                    out.push(byte);
                    match byte {
                        0x07 | 0x1b | 0x18 | 0x1a => {
                            self.command();
                            self.state = match byte {
                                0x1b => State::Escape,
                                _ => State::Text,
                            };
                        }
                        // Один лишний байт показывает, что адрес слишком длинный.
                        _ if self.osc.len() <= MAX_URL => self.osc.push(byte),
                        _ => {}
                    }
                }
                State::Skip => {
                    out.push(byte);
                    self.state = match byte {
                        0x1b => State::Escape,
                        0x18 | 0x1a => State::Text,
                        _ => State::Skip,
                    };
                }
            }
        }
        out
    }

    fn text(&mut self, byte: u8, out: &mut Vec<u8>) {
        if !self.partial.is_empty() && !(0x80..0xc0).contains(&byte) {
            // Знак оборвался: пусть его покажет `vt100`.
            self.put_tag(out);
            out.append(&mut self.partial);
        }
        if byte < 0x80 {
            self.put_tag(out);
            out.push(byte);
            if byte == 0x1b {
                self.state = State::Escape;
            } else if (0x20..0x7f).contains(&byte) {
                self.pending = self.active;
            }
            return;
        }
        self.partial.push(byte);
        match std::str::from_utf8(&self.partial) {
            Ok(text) => {
                let width = text.chars().next().and_then(UnicodeWidthChar::width);
                if width != Some(0) {
                    self.put_tag(out);
                }
                if width.is_some_and(|w| w > 0) {
                    self.pending = self.active;
                }
                out.append(&mut self.partial);
            }
            Err(e) if e.error_len().is_some() => {
                self.put_tag(out);
                out.append(&mut self.partial);
            }
            Err(_) => {}
        }
    }

    fn put_tag(&mut self, out: &mut Vec<u8>) {
        if let Some(id) = self.pending.take() {
            out.extend_from_slice(tag(id).as_bytes());
        }
    }

    /// `8;параметры;адрес` начинает ссылку, с пустым адресом заканчивает.
    fn command(&mut self) {
        let osc = std::mem::take(&mut self.osc);
        let Some(rest) = osc.strip_prefix(b"8;") else {
            return;
        };
        self.active = rest
            .iter()
            .position(|b| *b == b';')
            .filter(|_| osc.len() <= MAX_URL)
            .and_then(|at| std::str::from_utf8(&rest[at + 1..]).ok())
            .filter(|url| !url.is_empty())
            .map(|url| self.id(url));
    }

    fn id(&mut self, url: &str) -> u32 {
        if let Some(id) = self.ids.get(url) {
            return *id;
        }
        let id = self.next;
        self.next = (id + 1) % (TAG_BASE * TAG_BASE);
        self.urls.insert(id, url.to_owned());
        self.ids.insert(url.to_owned(), id);
        if self.urls.len() > KEPT
            && let Some((_, old)) = self.urls.pop_first()
        {
            self.ids.remove(&old);
        }
        id
    }

    /// Адрес под ячейкой экрана: гиперссылка или написанный в тексте.
    pub fn at(&self, screen: &vt100::Screen, row: u16, col: u16) -> Option<String> {
        let cell = screen.cell(row, col)?;
        let col = match cell.is_wide_continuation() {
            true => col.checked_sub(1)?,
            false => col,
        };
        match tagged(screen.cell(row, col)?.contents()) {
            Some(id) => self.urls.get(&id).cloned(),
            None => written(screen, row, col),
        }
    }
}

/// Адрес http или https в тексте экрана. Строки, которые консоль перенесла
/// сама, читаются как одна.
fn written(screen: &vt100::Screen, row: u16, col: u16) -> Option<String> {
    let (rows, cols) = screen.size();
    let mut first = row;
    while first > 0 && screen.row_wrapped(first - 1) {
        first -= 1;
    }
    let mut text = String::new();
    let mut clicked = 0;
    for r in first..rows.get() {
        for c in 0..cols.get() {
            if (r, c) == (row, col) {
                clicked = text.len();
            }
            match screen.cell(r, c) {
                Some(cell) if cell.is_wide_continuation() => {}
                Some(cell) if cell.has_contents() => text.push_str(&clean(cell.contents())),
                _ => text.push(' '),
            }
        }
        if !screen.row_wrapped(r) {
            break;
        }
    }
    LinkFinder::new()
        .kinds(&[LinkKind::Url])
        .links(&text)
        .find(|link| (link.start()..link.end()).contains(&clicked))
        .map(|link| link.as_str().to_owned())
        .filter(|url| {
            let url = url.to_ascii_lowercase();
            url.starts_with("http://") || url.starts_with("https://")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU16;

    const A: &str = "\x1b]8;;https://a.ru/x;y\x1b\\";
    const B: &str = "\x1b]8;id=7;https://b.ru\x07";
    const END: &str = "\x1b]8;;\x1b\\";

    struct Screen {
        links: Hyperlinks,
        parser: vt100::Parser,
    }

    impl Screen {
        fn new(rows: u16, cols: u16) -> Self {
            let size = |n| NonZeroU16::new(n).unwrap();
            Self {
                links: Hyperlinks::default(),
                parser: vt100::Parser::new(size(rows), size(cols), 100),
            }
        }

        fn feed(&mut self, output: &[u8]) {
            let marked = self.links.mark(output);
            self.parser.process(&marked);
        }

        fn at(&self, row: u16, col: u16) -> Option<String> {
            self.links.at(self.parser.screen(), row, col)
        }
    }

    fn shown(rows: u16, cols: u16, output: &str) -> Screen {
        let mut screen = Screen::new(rows, cols);
        screen.feed(output.as_bytes());
        screen
    }

    #[test]
    fn cursor_is_saved_and_restored_as_in_xterm() {
        let output = b"ab\x1b[s\x1b[3;7H\x1b[uc";
        // Целиком и по одному байту.
        for size in [output.len(), 1] {
            let mut s = Screen::new(5, 20);
            output.chunks(size).for_each(|part| s.feed(part));
            assert_eq!(s.parser.screen().contents(), "abc");
        }
        // Похожее на них: протокол клавиатуры Kitty и поля.
        let mut links = Hyperlinks::default();
        let others = b"\x1b[>1u\x1b[?u\x1b[<u\x1b[=1;1u\x1b[1;5s\x1b[1m";
        assert_eq!(links.mark(others), others);
    }

    #[test]
    fn tags_take_no_room_and_are_removed() {
        for c in (TAG_FIRST..=TAG_LAST).filter_map(char::from_u32) {
            assert_eq!(c.width(), Some(0), "{c:?}");
        }
        for id in [0, 1, TAG_BASE, TAG_BASE * TAG_BASE - 1] {
            let text = format!("я{}", tag(id));
            assert_eq!(tagged(&text), Some(id));
            assert_eq!(clean(&text), "я");
        }
        assert_eq!(tagged("я"), None);
    }

    #[test]
    fn the_address_is_found_under_the_text() {
        let s = shown(3, 30, &format!("до {A}\x1b[4mимя 世{END} после {B}b{END}"));
        assert_eq!(
            clean(&s.parser.screen().contents()).trim_end(),
            "до имя 世 после b"
        );
        assert_eq!(s.at(0, 2), None);
        for col in 3..9 {
            assert_eq!(s.at(0, col).as_deref(), Some("https://a.ru/x;y"), "{col}");
        }
        assert_eq!(s.at(0, 9), None);
        assert_eq!(s.at(0, 16).as_deref(), Some("https://b.ru"));
        assert_eq!(s.at(2, 0), None);
    }

    #[test]
    fn output_in_pieces_gives_the_same_screen() {
        let output = format!("я{A}\x1b[1mжé❤\u{fe0f}世\x1b[0mк{END}z\x1bPq{A}\x1b\\ w");
        let whole = shown(2, 20, &output);
        let mut pieces = Screen::new(2, 20);
        for byte in output.as_bytes() {
            pieces.feed(&[*byte]);
        }
        assert_eq!(
            whole.parser.screen().contents_formatted(),
            pieces.parser.screen().contents_formatted()
        );
        // Метки не меняют ни текста, ни места знаков.
        let mut plain = Screen::new(2, 20);
        plain.parser.process(output.as_bytes());
        assert_eq!(
            clean(&whole.parser.screen().contents()),
            plain.parser.screen().contents()
        );
        assert_eq!(
            whole.parser.screen().cursor_position(),
            plain.parser.screen().cursor_position()
        );
    }

    #[test]
    fn broken_text_is_passed_as_it_is() {
        let mut links = Hyperlinks::default();
        assert_eq!(links.mark(b"a\xd0b\xffc\xe4\xb8"), b"a\xd0b\xffc");
        assert_eq!(links.mark(b"\x96\r\n"), "世\r\n".as_bytes());
    }

    #[test]
    fn links_move_with_the_text() {
        let mut s = shown(3, 10, &format!("{A}раз{END}\r\n2\r\n3"));
        s.feed(b"\r\n4");
        assert_eq!(s.at(0, 0), None);
        s.parser.screen_mut().set_scrollback(1);
        assert_eq!(s.at(0, 0).as_deref(), Some("https://a.ru/x;y"));
        s.parser.screen_mut().set_scrollback(0);
        // Поверх ссылки написан другой текст.
        s.feed(format!("\x1b[1;1H{B}два{END}\x1b[1;1Hя").as_bytes());
        assert_eq!(s.at(0, 0), None);
        assert_eq!(s.at(0, 1).as_deref(), Some("https://b.ru"));
        // Ссылка перешла на следующую строку.
        let s = shown(3, 4, &format!("12{A}имяя{END}"));
        assert_eq!(s.at(0, 3).as_deref(), Some("https://a.ru/x;y"));
        assert_eq!(s.at(1, 1).as_deref(), Some("https://a.ru/x;y"));
    }

    #[test]
    fn written_addresses_are_found() {
        let s = shown(4, 12, "см. (https://a.ru/путь). a@b.ru\r\nftp://a.ru");
        for (row, col) in [(0, 5), (0, 11), (1, 0), (1, 8)] {
            assert_eq!(
                s.at(row, col).as_deref(),
                Some("https://a.ru/путь"),
                "{row}:{col}"
            );
        }
        for (row, col) in [(0, 0), (0, 4), (1, 10), (2, 0), (3, 2)] {
            assert_eq!(s.at(row, col), None, "{row}:{col}");
        }
    }

    #[test]
    fn old_addresses_are_forgotten_not_mixed_up() {
        let mut s = shown(3, 10, &format!("{A}a{END}"));
        for n in 0..KEPT {
            s.feed(format!("\x1b[2;1H\x1b]8;;https://b.ru/{n}\x07b{END}").as_bytes());
        }
        assert_eq!(s.links.urls.len(), KEPT);
        assert_eq!(s.links.ids.len(), KEPT);
        assert_eq!(s.at(0, 0), None);
        let last = format!("https://b.ru/{}", KEPT - 1);
        assert_eq!(s.at(1, 0), Some(last));
        // Слишком длинный адрес не запоминается и не обрезается.
        let long = "x".repeat(MAX_URL);
        let s = shown(3, 10, &format!("{A}a\x1b]8;;https://{long}\x07b{END}"));
        assert_eq!(s.at(0, 1), None);
    }
}
