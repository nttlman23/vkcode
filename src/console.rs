//! Встроенная консоль: оболочка в псевдотерминале, разбор её вывода, перевод
//! клавиш в байты для неё. Отрисовки здесь нет.

use std::io::{self, Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use vt100::{MouseProtocolEncoding, MouseProtocolMode};

use crate::hyperlink::{self, Hyperlinks};
use crate::key::{Chord, Key, Mods};

/// Столько строк ушедшего вверх вывода можно прокрутить назад.
const SCROLLBACK: usize = 2000;

/// Оболочка по умолчанию.
pub fn default_shell() -> String {
    if cfg!(windows) {
        let pwsh = std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|dir| dir.join("pwsh.exe").is_file())
        });
        if pwsh { "pwsh.exe" } else { "powershell.exe" }.to_owned()
    } else {
        std::env::var("SHELL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "/bin/sh".to_owned())
    }
}

/// Оболочки, из которых можно выбрать в настройках. Пустая строка: по умолчанию.
pub fn known_shells() -> Vec<String> {
    let mut shells = vec![String::new()];
    if cfg!(windows) {
        shells.extend(["pwsh.exe", "powershell.exe", "cmd.exe"].map(String::from));
    } else {
        for name in ["bash", "zsh", "fish", "sh"] {
            let found = ["/bin", "/usr/bin", "/usr/local/bin"]
                .iter()
                .map(|dir| Path::new(dir).join(name))
                .find(|path| path.is_file());
            if let Some(path) = found {
                shells.push(path.to_string_lossy().into_owned());
            }
        }
    }
    shells
}

/// Команда оболочки: существующий путь целиком, иначе слова через пробел.
fn command(shell: &str) -> Option<CommandBuilder> {
    let shell = shell.trim();
    if shell.is_empty() {
        return None;
    }
    if Path::new(shell).is_file() {
        return Some(CommandBuilder::new(shell));
    }
    let mut words = shell.split_whitespace();
    let mut command = CommandBuilder::new(words.next()?);
    command.args(words);
    Some(command)
}

/// Ошибки псевдотерминала приходят своим типом.
fn failed(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

fn size(rows: u16, cols: u16) -> (NonZeroU16, NonZeroU16) {
    let one = NonZeroU16::MIN;
    (
        NonZeroU16::new(rows).unwrap_or(one),
        NonZeroU16::new(cols).unwrap_or(one),
    )
}

/// Очередь ввода оболочки. Ответы на запросы кладёт в неё и читающий поток.
type Queue = Sender<Vec<u8>>;

/// Пишет ввод оболочке в отдельном потоке: пока программа в консоли ввод не
/// читает, запись большой вставки не возвращается, а редактор должен работать.
/// Поток завершается, когда не остаётся отправителей или консоль закрыта.
fn start_writer(mut writer: Box<dyn Write + Send>) -> io::Result<Queue> {
    let (send, receive) = mpsc::channel::<Vec<u8>>();
    std::thread::Builder::new()
        .name("console-input".into())
        .spawn(move || {
            for bytes in receive {
                if writer.write_all(&bytes).is_err() || writer.flush().is_err() {
                    break;
                }
            }
        })?;
    Ok(send)
}

/// Отмечает конец чтения, даже если разбор вывода завершился паникой: иначе
/// застывшая консоль выглядела бы работающей.
struct Reading<F: Fn()> {
    alive: Arc<AtomicBool>,
    wake: F,
}

impl<F: Fn()> Drop for Reading<F> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
        (self.wake)();
    }
}

/// Запросы, на которые программа в консоли ждёт ответа терминала. ConPTY в Windows
/// при запуске спрашивает положение курсора и до ответа ничего не выводит.
const CURSOR: &[u8] = b"\x1b[6n";
const STATUS: &[u8] = b"\x1b[5n";
const ATTRIBUTES: [&[u8]; 2] = [b"\x1b[c", b"\x1b[0c"];
/// Длина самого длинного запроса без последнего байта: столько хвоста хранится
/// между порциями вывода.
const TAIL: usize = 3;

/// Делит вывод после каждого запроса положения курсора: отвечать надо тем
/// положением, которое было в этот миг. Клиенты ИИ так измеряют ширину знаков.
/// Начало запроса могло прийти в прошлой порции, лишнее деление не мешает.
fn cursor_queries(output: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = output;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let end = (0..rest.len()).find(|&i| rest[i] == b'n' && (i == 0 || rest[i - 1] == b'6'));
        let (part, next) = rest.split_at(end.map_or(rest.len(), |i| i + 1));
        rest = next;
        Some(part)
    })
}

/// Находит запросы в выводе и готовит ответы. Запрос может прийти по частям.
#[derive(Default)]
struct Replies {
    tail: Vec<u8>,
}

impl Replies {
    /// `cursor`: строка и столбец курсора после этой порции, с нуля.
    fn answer(&mut self, chunk: &[u8], cursor: (u16, u16)) -> Vec<u8> {
        let mut seen = std::mem::take(&mut self.tail);
        let old = seen.len();
        seen.extend_from_slice(chunk);
        let mut out = Vec::new();
        let mut at = 0;
        while at < seen.len() {
            let rest = &seen[at..];
            let found = |query: &[u8]| rest.starts_with(query) && at + query.len() > old;
            if found(CURSOR) {
                let (row, col) = cursor;
                out.extend(format!("\x1b[{};{}R", row + 1, col + 1).into_bytes());
                at += CURSOR.len();
            } else if found(STATUS) {
                out.extend_from_slice(b"\x1b[0n");
                at += STATUS.len();
            } else if let Some(query) = ATTRIBUTES.iter().find(|q| found(q)) {
                // Как xterm: VT100 с расширенным набором.
                out.extend_from_slice(b"\x1b[?1;2c");
                at += query.len();
            } else {
                at += 1;
            }
        }
        let keep = seen.len().saturating_sub(TAIL);
        self.tail = seen[keep..].to_vec();
        out
    }
}

/// Терминалы принимают base64 и с дополнением `=`, и без него.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// То, что программа в консоли просит у терминала помимо вывода на экран.
#[derive(Default)]
pub struct Requests {
    /// Текст для буфера обмена (OSC 52): так копируют клиенты ИИ, `tmux`, `vim`.
    copied: Option<String>,
}

impl vt100::Callbacks for Requests {
    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, kind: &[u8], data: &[u8]) {
        // Только выделение мышью в X11: в буфер обмена его не кладут.
        if kind == b"p" {
            return;
        }
        let text = BASE64.decode(data).ok();
        let text = text.and_then(|bytes| String::from_utf8(bytes).ok());
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            self.copied = Some(text);
        }
    }
}

/// Разбор вывода консоли.
pub type Parser = vt100::Parser<Requests>;

pub struct Console {
    master: Box<dyn MasterPty + Send>,
    input: Queue,
    child: Box<dyn Child + Send + Sync>,
    parser: Arc<Mutex<Parser>>,
    /// Ссылки в выводе. Блокируется после `parser`.
    links: Arc<Mutex<Hyperlinks>>,
    /// Читающий поток ещё получает вывод.
    reading: Arc<AtomicBool>,
    rows: u16,
    cols: u16,
    /// Что запущено, для заголовка.
    pub title: String,
    /// Выделение мышью: откуда и докуда, строка и колонка экрана консоли.
    pick: Option<((u16, u16), (u16, u16))>,
}

impl Console {
    /// Запускает оболочку. `wake` вызывается после каждого прочитанного вывода.
    pub fn start(
        shell: &str,
        dir: &Path,
        rows: u16,
        cols: u16,
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let (rows, cols) = (rows.max(1), cols.max(1));
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(failed)?;
        let wanted = if shell.trim().is_empty() {
            default_shell()
        } else {
            shell.to_owned()
        };
        let mut command = command(&wanted).ok_or_else(|| io::Error::other("no shell"))?;
        command.cwd(dir);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        let child = pair.slave.spawn_command(command).map_err(failed)?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(failed)?;
        let input = start_writer(pair.master.take_writer().map_err(failed)?)?;
        let (r, c) = size(rows, cols);
        let parser = Parser::new_with_callbacks(r, c, SCROLLBACK, Requests::default());
        let parser = Arc::new(Mutex::new(parser));
        let reading = Arc::new(AtomicBool::new(true));
        let (shared, alive) = (Arc::clone(&parser), Arc::clone(&reading));
        let links = Arc::new(Mutex::new(Hyperlinks::default()));
        let marker = Arc::clone(&links);
        let answers = input.clone();
        let reading_now = Reading { alive, wake };
        std::thread::spawn(move || {
            let mut chunk = [0; 16 * 1024];
            let mut replies = Replies::default();
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut parser = shared.lock().unwrap_or_else(PoisonError::into_inner);
                        crate::diag::trace_modes(&chunk[..n]);
                        for part in cursor_queries(&chunk[..n]) {
                            let output = match cfg!(windows) {
                                true => without_alternate(part),
                                false => part.into(),
                            };
                            let mut links = marker.lock().unwrap_or_else(PoisonError::into_inner);
                            parser.process(&links.mark(&output));
                            drop(links);
                            let cursor = parser.screen().cursor_position();
                            let reply = replies.answer(part, cursor);
                            if !reply.is_empty() {
                                let _ = answers.send(reply);
                            }
                        }
                        drop(parser);
                    }
                }
                (reading_now.wake)();
            }
        });
        Ok(Self {
            master: pair.master,
            input,
            child,
            parser,
            links,
            reading,
            rows,
            cols,
            title: wanted,
            pick: None,
        })
    }

    pub fn screen(&self) -> MutexGuard<'_, Parser> {
        self.parser.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Текст, который программа в консоли скопировала с прошлого вызова.
    pub fn take_copied(&self) -> Option<String> {
        self.screen().callbacks_mut().copied.take()
    }

    /// Оболочка завершилась.
    pub fn finished(&mut self) -> bool {
        let exited = self.child.try_wait().ok().flatten().is_some();
        exited || !self.reading.load(Ordering::SeqCst)
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = (rows.max(1), cols.max(1));
        if (rows, cols) == (self.rows, self.cols) {
            return;
        }
        (self.rows, self.cols) = (rows, cols);
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        let (r, c) = size(rows, cols);
        self.screen().set_size(r, c);
    }

    /// Отправляет байты оболочке. Не ждёт, пока она их прочитает.
    pub fn write(&mut self, bytes: &[u8]) {
        crate::diag::trace(|| format!("console <- {:?}", String::from_utf8_lossy(bytes)));
        self.pick = None;
        // Ввод всегда возвращает к последнему выводу.
        self.screen().screen_mut().set_scrollback(0);
        let _ = self.input.send(bytes.to_vec());
    }

    pub fn key(&mut self, chord: Chord) {
        let application = self.screen().screen().application_cursor();
        if let Some(bytes) = encode(chord, application) {
            self.write(&bytes);
        }
    }

    pub fn paste(&mut self, text: &str) {
        let bracketed = self.screen().screen().bracketed_paste();
        // Переводы строк вставки как нажатия Enter. Остальные управляющие знаки
        // убираются, как в терминалах: иначе вставленное сошло бы за нажатия
        // клавиш, а `ESC[201~` внутри текста закончил бы вставку раньше.
        let mut text = text.replace("\r\n", "\r").replace('\n', "\r");
        text.retain(|c| matches!(c, '\r' | '\t') || !c.is_control());
        let bytes = match bracketed {
            true => format!("\x1b[200~{text}\x1b[201~"),
            false => text,
        };
        self.write(bytes.as_bytes());
    }

    /// Колесо мыши над консолью, `row` и `col` на её экране. Как в терминалах:
    /// программе, которая приняла мышь, событие колеса; на другом экране
    /// (полноэкранной программе) стрелки; иначе прокрутка своего вывода.
    pub fn wheel(&mut self, up: bool, row: u16, col: u16, lines: usize) {
        let bytes = {
            let parser = self.screen();
            let screen = parser.screen();
            crate::diag::trace(|| {
                format!(
                    "wheel up={up} alternate={} mouse={:?}/{:?} scrollback={}",
                    screen.alternate_screen(),
                    screen.mouse_protocol_mode(),
                    screen.mouse_protocol_encoding(),
                    screen.scrollback()
                )
            });
            wheel_bytes(screen, up, row, col, lines, cfg!(windows))
        };
        match bytes {
            Some(bytes) => self.write(&bytes),
            None => {
                let lines = isize::try_from(lines).unwrap_or(isize::MAX);
                self.scroll(if up { -lines } else { lines });
            }
        }
    }

    /// Прокручивает назад к ушедшему вверх выводу.
    pub fn scroll(&mut self, delta: isize) {
        let mut parser = self.screen();
        let screen = parser.screen_mut();
        let back = screen.scrollback().saturating_add_signed(-delta);
        screen.set_scrollback(back);
    }

    pub fn pick_from(&mut self, row: u16, col: u16) {
        self.pick = Some(((row, col), (row, col)));
    }

    pub fn pick_to(&mut self, row: u16, col: u16) {
        if let Some((anchor, _)) = self.pick {
            let row = row.min(self.rows - 1);
            self.pick = Some((anchor, (row, col.min(self.cols))));
        }
    }

    pub fn clear_pick(&mut self) {
        self.pick = None;
    }

    fn picked(&self) -> Option<((u16, u16), (u16, u16))> {
        let (a, b) = self.pick?;
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    /// Выделенные колонки строки экрана консоли.
    pub fn picked_columns(&self, row: u16) -> Option<std::ops::Range<u16>> {
        let ((r0, c0), (r1, c1)) = self.picked()?;
        if row < r0 || row > r1 {
            return None;
        }
        let from = if row == r0 { c0 } else { 0 };
        let to = if row == r1 { c1 } else { self.cols };
        (from < to).then_some(from..to)
    }

    /// Выделенный текст, как его отдал бы терминал.
    pub fn picked_text(&self) -> Option<String> {
        let ((r0, c0), (r1, c1)) = self.picked()?;
        let text = self.screen().screen().contents_between(r0, c0, r1, c1);
        Some(hyperlink::clean(&text).into_owned()).filter(|t| !t.trim().is_empty())
    }

    /// Где щёлкнули: кнопку нажали и отпустили на месте.
    fn clicked(&self) -> Option<(u16, u16)> {
        self.pick.filter(|(from, to)| from == to).map(|(at, _)| at)
    }

    /// Адрес ссылки, на которой щёлкнули.
    pub fn clicked_link(&self) -> Option<String> {
        let (row, col) = self.clicked()?;
        let parser = self.screen();
        let links = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        links.at(parser.screen(), row, col)
    }

    /// Передаёт щелчок программе, если она принимает мышь: клиенты ИИ так
    /// открывают файлы, упомянутые в ответе.
    pub fn pass_click(&mut self) {
        let Some((row, col)) = self.clicked() else {
            return;
        };
        let bytes = click_bytes(self.screen().screen(), row, col);
        if let Some(bytes) = bytes {
            self.write(&bytes);
        }
    }

    pub fn kill(&mut self) {
        let _ = self.child.kill();
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.kill();
    }
}

/// Событие мыши в той кодировке, которую выбрала программа.
fn mouse_event(screen: &vt100::Screen, button: u16, row: u16, col: u16, press: bool) -> Vec<u8> {
    let (x, y) = (col + 1, row + 1);
    let encoding = screen.mouse_protocol_encoding();
    if encoding == MouseProtocolEncoding::Sgr {
        let end = if press { 'M' } else { 'm' };
        return format!("\x1b[<{button};{x};{y}{end}").into_bytes();
    }
    // Старая кодировка: байт на число со сдвигом 32, UTF-8 для больших; какую
    // кнопку отпустили, в ней не сообщается.
    let button = if press { button } else { 3 };
    let mut out = b"\x1b[M".to_vec();
    for n in [button, x, y] {
        let n = u32::from(n) + 32;
        if encoding == MouseProtocolEncoding::Utf8 {
            let c = char::from_u32(n).unwrap_or(' ');
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
        } else {
            out.push(u8::try_from(n).unwrap_or(u8::MAX));
        }
    }
    out
}

/// Щелчок левой кнопкой для программы, которая приняла мышь.
fn click_bytes(screen: &vt100::Screen, row: u16, col: u16) -> Option<Vec<u8>> {
    let mode = screen.mouse_protocol_mode();
    // Прокрученный назад вывод: под мышью не то, что сейчас у программы.
    if mode == MouseProtocolMode::None || screen.scrollback() > 0 {
        return None;
    }
    let mut out = mouse_event(screen, 0, row, col, true);
    if mode != MouseProtocolMode::Press {
        out.extend(mouse_event(screen, 0, row, col, false));
    }
    Some(out)
}

/// Что передать программе в консоли на щелчок колеса. `None`: программа
/// колесо не принимает, прокручивается вывод.
///
/// `conpty`: в Windows между консолью и программой стоит ConPTY, и по тому,
/// что он присылает, нельзя надёжно понять, ждёт ли программа колесо: клиент
/// ИИ pi получал стрелки и листал историю запросов вместо диалога. Поэтому там
/// колесо всегда прокручивает вывод консоли.
fn wheel_bytes(
    screen: &vt100::Screen,
    up: bool,
    row: u16,
    col: u16,
    lines: usize,
    conpty: bool,
) -> Option<Vec<u8>> {
    if conpty {
        return None;
    }
    let button: u16 = if up { 64 } else { 65 };
    if screen.mouse_protocol_mode() != MouseProtocolMode::None {
        return Some(mouse_event(screen, button, row, col, true));
    }
    if screen.alternate_screen() {
        let arrow: &[u8] = match (screen.application_cursor(), up) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1bOB",
            (false, true) => b"\x1b[A",
            (false, false) => b"\x1b[B",
        };
        return Some(arrow.repeat(lines));
    }
    None
}

/// Переключения на другой экран и обратно. В Windows системный ConPTY
/// включает другой экран и для программ на основном (так было с pi), а у
/// другого экрана нет истории: колесу нечего прокручивать. Без них всё, что
/// уходит вверх, остаётся в истории консоли.
const ALTERNATE: [&[u8]; 6] = [
    b"\x1b[?1049h",
    b"\x1b[?1049l",
    b"\x1b[?1047h",
    b"\x1b[?1047l",
    b"\x1b[?47h",
    b"\x1b[?47l",
];

fn without_alternate(output: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if !output.windows(3).any(|w| w == b"\x1b[?") {
        return output.into();
    }
    let mut out = Vec::with_capacity(output.len());
    let mut at = 0;
    while at < output.len() {
        if let Some(found) = ALTERNATE.iter().find(|s| output[at..].starts_with(s)) {
            crate::diag::trace(|| format!("dropped {:?}", String::from_utf8_lossy(found)));
            at += found.len();
        } else {
            out.push(output[at]);
            at += 1;
        }
    }
    out.into()
}

/// Каталог для консоли: каталог файла, а без него показанный или текущий.
pub fn start_dir(file: Option<&Path>, shown: Option<&Path>) -> PathBuf {
    let of_file = file
        .and_then(|f| std::path::absolute(f).ok())
        .and_then(|f| f.parent().map(Path::to_owned));
    of_file
        .filter(|d| d.is_dir())
        .or_else(|| shown.map(Path::to_owned).filter(|d| d.is_dir()))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Номер модификаторов в последовательностях xterm: 1 + Shift + 2·Alt + 4·Ctrl.
fn modifier(mods: Mods) -> u8 {
    1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl)
}

/// Байты, которые терминал xterm посылает на это нажатие.
pub fn encode(chord: Chord, application: bool) -> Option<Vec<u8>> {
    let mods = chord.mods;
    let plain = mods.is_none();
    let m = modifier(mods);
    let cursor = |letter: char| match (plain, application) {
        (true, true) => format!("\x1bO{letter}"),
        (true, false) => format!("\x1b[{letter}"),
        (false, _) => format!("\x1b[1;{m}{letter}"),
    };
    let tilde = |number: u8| match plain {
        true => format!("\x1b[{number}~"),
        false => format!("\x1b[{number};{m}~"),
    };
    let alt = |bytes: &[u8]| {
        let mut out = Vec::new();
        if mods.alt {
            out.push(0x1b);
        }
        out.extend_from_slice(bytes);
        out
    };
    let text = match chord.key {
        Key::Char(c) if mods.ctrl => {
            let control = match c {
                'a'..='z' => c as u8 - b'a' + 1,
                '@' | ' ' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '/' | '7' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            return Some(alt(&[control]));
        }
        Key::Char(c) => return Some(alt(c.encode_utf8(&mut [0; 4]).as_bytes())),
        Key::Enter => return Some(alt(b"\r")),
        Key::Tab if mods.shift => "\x1b[Z".to_owned(),
        Key::Tab => return Some(alt(b"\t")),
        Key::Backspace if mods.ctrl => return Some(alt(b"\x08")),
        Key::Backspace => return Some(alt(b"\x7f")),
        Key::Esc => return Some(alt(b"\x1b")),
        Key::Up => cursor('A'),
        Key::Down => cursor('B'),
        Key::Right => cursor('C'),
        Key::Left => cursor('D'),
        Key::Home => cursor('H'),
        Key::End => cursor('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::F(n @ 1..=4) => {
            let letter = (b'P' + n - 1) as char;
            match plain {
                true => format!("\x1bO{letter}"),
                false => format!("\x1b[1;{m}{letter}"),
            }
        }
        Key::F(n) => {
            let number = match n {
                5 => 15,
                6 => 17,
                7 => 18,
                8 => 19,
                9 => 20,
                10 => 21,
                11 => 23,
                12 => 24,
                _ => return None,
            };
            tilde(number)
        }
    };
    Some(text.into_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn alternate_screen_switches_are_dropped() {
        let out = super::without_alternate(b"a\x1b[?1049h\x1b[?25lb\x1b[?1049lc\x1b[?47h");
        assert_eq!(&*out, b"a\x1b[?25lbc");
        assert!(matches!(
            super::without_alternate(b"plain"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn wheel_goes_to_programs_that_want_it() {
        let screen = |setup: &str| {
            let (rows, cols) = super::size(24, 80);
            let mut parser = vt100::Parser::new(rows, cols, 0);
            parser.process(setup.as_bytes());
            parser
        };
        let wheel =
            |setup: &str, up| super::wheel_bytes(screen(setup).screen(), up, 4, 9, 3, false);
        // Windows: программе ничего, всегда прокручивается вывод.
        let conpty = |setup: &str| super::wheel_bytes(screen(setup).screen(), true, 4, 9, 3, true);
        for setup in [
            "",
            "\x1b[?1000h\x1b[?1006h",
            "\x1b[?1049h",
            "\x1b[?1049h\x1b[?1000h",
        ] {
            assert_eq!(conpty(setup), None, "{setup:?}");
        }
        // Обычная оболочка: колесо прокручивает вывод.
        assert_eq!(wheel("", true), None);
        // Полноэкранная программа без мыши: стрелки.
        assert_eq!(wheel("\x1b[?1049h", true).unwrap(), b"\x1b[A\x1b[A\x1b[A");
        assert_eq!(
            wheel("\x1b[?1049h\x1b[?1h", false).unwrap(),
            b"\x1bOB\x1bOB\x1bOB"
        );
        // Программа с мышью: одно событие колеса, где оно было.
        assert_eq!(
            wheel("\x1b[?1000h\x1b[?1006h", true).unwrap(),
            b"\x1b[<64;10;5M"
        );
        assert_eq!(
            wheel("\x1b[?1049h\x1b[?1002h\x1b[?1006h", false).unwrap(),
            b"\x1b[<65;10;5M"
        );
        assert_eq!(wheel("\x1b[?1000h", true).unwrap(), b"\x1b[M\x60\x2a\x25");
        assert_eq!(
            wheel("\x1b[?1000h\x1b[?1005h", false).unwrap(),
            b"\x1b[Ma*%"
        );
    }

    #[test]
    fn clicks_go_to_programs_that_want_them() {
        let click = |setup: &str| {
            let (rows, cols) = super::size(24, 80);
            let mut parser = vt100::Parser::new(rows, cols, 100);
            parser.process(setup.as_bytes());
            super::click_bytes(parser.screen(), 4, 9)
        };
        assert_eq!(click(""), None);
        assert_eq!(click("\x1b[?1049h"), None);
        assert_eq!(
            click("\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h").unwrap(),
            b"\x1b[<0;10;5M\x1b[<0;10;5m"
        );
        assert_eq!(
            click("\x1b[?1000h").unwrap(),
            b"\x1b[M\x20\x2a\x25\x1b[M\x23\x2a\x25"
        );
        // X10: только нажатие.
        assert_eq!(click("\x1b[?9h\x1b[?1006h").unwrap(), b"\x1b[<0;10;5M");
    }

    use super::*;
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    fn encoded(chord: &str, application: bool) -> String {
        let chord: Chord = chord.parse().unwrap();
        String::from_utf8(encode(chord, application).unwrap()).unwrap()
    }

    #[test]
    fn keys_are_sent_as_xterm_sends_them() {
        for (chord, bytes) in [
            ("enter", "\r"),
            ("tab", "\t"),
            ("shift+tab", "\x1b[Z"),
            ("backspace", "\x7f"),
            ("esc", "\x1b"),
            ("up", "\x1b[A"),
            ("ctrl+left", "\x1b[1;5D"),
            ("shift+end", "\x1b[1;2F"),
            ("delete", "\x1b[3~"),
            ("ctrl+pagedown", "\x1b[6;5~"),
            ("f1", "\x1bOP"),
            ("shift+f4", "\x1b[1;2S"),
            ("f5", "\x1b[15~"),
            ("f12", "\x1b[24~"),
            ("ctrl+c", "\x03"),
            ("ctrl+d", "\x04"),
            ("alt+b", "\x1bb"),
            ("ctrl+alt+x", "\x1b\x18"),
        ] {
            assert_eq!(encoded(chord, false), bytes, "{chord}");
        }
        let ctrl = Mods {
            ctrl: true,
            ..Mods::NONE
        };
        let escape = encode(Chord::new(Key::Char('['), ctrl), false);
        assert_eq!(escape.unwrap(), b"\x1b");
        assert_eq!(encoded("up", true), "\x1bOA");
        assert_eq!(encoded("ctrl+up", true), "\x1b[1;5A");
        let typed = encode(Chord::plain(Key::Char('ж')), false).unwrap();
        assert_eq!(typed, "ж".as_bytes());
        // Ctrl с кириллицей приходит латинской буквой по месту клавиши.
        let russian = Chord::shortcut(
            'с',
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
        );
        assert_eq!(encode(russian, false).unwrap(), b"\x03");
        assert_eq!(encode(Chord::plain(Key::F(13)), false), None);
    }

    #[test]
    fn terminal_queries_are_answered() {
        let mut r = Replies::default();
        assert_eq!(r.answer(b"\x1b[6n", (0, 0)), b"\x1b[1;1R");
        assert_eq!(r.answer(b"text\x1b[5n more", (2, 7)), b"\x1b[0n");
        assert_eq!(r.answer(b"\x1b[c\x1b[0c", (0, 0)), b"\x1b[?1;2c\x1b[?1;2c");
        // Запрос, разрезанный между порциями, находится один раз.
        let mut r = Replies::default();
        assert!(r.answer(b"abc\x1b[", (0, 0)).is_empty());
        assert_eq!(r.answer(b"6n", (4, 9)), b"\x1b[5;10R");
        assert!(r.answer(b"x", (0, 0)).is_empty());
        let mut r = Replies::default();
        assert!(r.answer(b"\x1b", (0, 0)).is_empty());
        assert!(r.answer(b"[", (0, 0)).is_empty());
        assert_eq!(r.answer(b"6n\x1b[6n", (0, 0)), b"\x1b[1;1R\x1b[1;1R");
        // Похожее, но не запрос.
        let mut r = Replies::default();
        for chunk in [&b"\x1b[6"[..], b"m", b"\x1b[16n", b"\x1b[cc", b"[6n"] {
            let got = r.answer(chunk, (0, 0));
            assert!(chunk == b"\x1b[cc" || got.is_empty(), "{chunk:?}: {got:?}");
        }
    }

    /// Программа, которая молчит, пока терминал не ответит, где курсор.
    #[cfg(unix)]
    #[test]
    fn program_waiting_for_the_cursor_gets_an_answer() {
        if !Path::new("/bin/bash").is_file() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut console = Console::start("/bin/sh", dir.path(), 10, 40, || {}).unwrap();
        // В команде `}конец`, в выводе номер столбца: ждём именно ответа.
        let ask = r"/bin/bash -c 'IFS= read -rsd R -p $'\''\e[6n'\'' pos; echo ${pos#*[}конец'";
        console.write(format!("{ask}\r").as_bytes());
        // Ответ: строка и столбец, два числа через точку с запятой прямо перед
        // «конец». Перед ними может быть эхо самого ответа: bash 3.2 в macOS
        // выключает его позже, чем ответ приходит.
        let answered = |line: &str| {
            line.split_once("конец").is_some_and(|(before, _)| {
                let start = before
                    .rfind(|c: char| !c.is_ascii_digit() && c != ';')
                    .map_or(0, |i| i + 1);
                let parts: Vec<_> = before[start..].split(';').collect();
                parts.len() == 2 && parts.iter().all(|p| p.parse::<u16>().is_ok())
            })
        };
        assert!(answered("^[[6;1R6;1конец") && answered("$ 12;40конец"));
        assert!(!answered("${pos#*[}конец") && !answered("1;2;3конец"));
        let start = Instant::now();
        while !console.screen().screen().contents().lines().any(answered) {
            let shown = console.screen().screen().contents();
            assert!(start.elapsed() < Duration::from_secs(20), "{shown}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// В Windows консоль работает через ConPTY.
    #[cfg(windows)]
    #[test]
    fn windows_shells_show_output() {
        let dir = tempfile::tempdir().unwrap();
        for (shell, command, expected) in [
            ("cmd.exe", "echo %COMSPEC%", "cmd.exe"),
            ("powershell.exe -NoProfile", "'abc' + 'def'", "abcdef"),
        ] {
            let mut console = Console::start(shell, dir.path(), 20, 80, || {}).unwrap();
            console.write(format!("{command}\r").as_bytes());
            let start = std::time::Instant::now();
            loop {
                let shown = console.screen().screen().contents();
                if shown.to_lowercase().contains(expected) {
                    break;
                }
                assert!(
                    start.elapsed() < std::time::Duration::from_secs(60),
                    "{shell}: {shown:?}"
                );
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            console.write(b"exit\r");
        }
    }

    #[test]
    fn shell_commands_are_read() {
        assert!(command("").is_none() && command("   ").is_none());
        let words = command("bash -l").unwrap();
        let argv: Vec<_> = words
            .get_argv()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(argv, ["bash", "-l"]);
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("my shell");
        std::fs::write(&spaced, "").unwrap();
        let whole = command(spaced.to_str().unwrap()).unwrap();
        assert_eq!(whole.get_argv().len(), 1);
        assert!(!default_shell().is_empty());
        assert_eq!(known_shells()[0], "");
    }

    #[test]
    fn start_dir_is_the_files_dir() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        assert_eq!(start_dir(Some(&file), None), dir.path());
        let shown = dir.path().join("shown");
        std::fs::create_dir(&shown).unwrap();
        let gone = dir.path().join("none").join("a.md");
        assert_eq!(start_dir(Some(&gone), Some(&shown)), shown);
        assert_eq!(start_dir(None, None), std::env::current_dir().unwrap());
    }

    #[cfg(unix)]
    fn wait(console: &Console, what: &str) {
        let start = Instant::now();
        while !console.screen().screen().contents().contains(what) {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{what}: {}",
                console.screen().screen().contents()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn shell_runs_in_the_given_dir_and_exits() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("здесь.md"), "").unwrap();
        let woken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woken);
        let mut console = Console::start("/bin/sh", dir.path(), 10, 40, move || {
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();
        // Ждать надо вывода, а не набранной команды: кавычки внутри слова есть
        // только в команде.
        console.write("ls; echo $TERM; echo гото''во\r".as_bytes());
        wait(&console, "готово");
        let shown = console.screen().screen().contents();
        assert!(
            shown.contains("здесь.md") && shown.contains("xterm-256color"),
            "{shown}"
        );
        assert!(woken.load(Ordering::SeqCst));
        console.resize(5, 20);
        console.write(b"stty size\r");
        wait(&console, "5 20");
        console.paste("echo од''ин\necho д''ва\n");
        wait(&console, "два");
        // Прокрутка назад и возврат при вводе.
        for i in 0..30 {
            console.write(format!("echo стро''ка{i}\r").as_bytes());
        }
        wait(&console, "строка29");
        console.scroll(-10);
        assert!(console.screen().screen().scrollback() > 0);
        console.scroll(100);
        assert_eq!(console.screen().screen().scrollback(), 0);
        console.scroll(-10);
        console.key("enter".parse().unwrap());
        assert_eq!(console.screen().screen().scrollback(), 0);
        assert!(!console.finished());
        console.write(b"exit\r");
        let start = Instant::now();
        while !console.finished() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn output_is_picked_with_the_mouse() {
        let dir = tempfile::tempdir().unwrap();
        let mut console = Console::start("/bin/sh", dir.path(), 10, 40, || {}).unwrap();
        console.write("printf 'раз два\\nтри\\n'\r".as_bytes());
        wait(&console, "три\n");
        let contents = console.screen().screen().contents();
        let lines: Vec<&str> = contents.lines().collect();
        // Перед выводом может стоять приглашение оболочки.
        let row = lines
            .iter()
            .position(|l| l.ends_with("раз два") && !l.contains('\''));
        let row = row.unwrap_or_else(|| panic!("{contents:?}")) as u16;
        let line = lines[row as usize];
        let col = line[..line.find("два").unwrap()].chars().count() as u16;
        console.pick_from(row, col);
        console.pick_to(row + 1, 3);
        assert_eq!(console.picked_text().as_deref(), Some("два\nтри"));
        assert_eq!(console.picked_columns(row), Some(col..40));
        assert_eq!(console.picked_columns(row + 1), Some(0..3));
        assert_eq!(console.picked_columns(row + 2), None);
        // Назад так же; щелчок без протягивания ничего не выделяет.
        console.pick_from(row + 1, 3);
        console.pick_to(row, col);
        assert_eq!(console.picked_text().as_deref(), Some("два\nтри"));
        console.pick_from(row, 1);
        assert_eq!(console.picked_text(), None);
        // Ввод снимает выделение.
        console.pick_from(row, 0);
        console.pick_to(row, 3);
        console.write(b" ");
        assert_eq!(console.picked_text(), None);
    }

    #[test]
    fn programs_copy_through_the_terminal() {
        let (rows, cols) = size(5, 20);
        let copied = |output: &str| {
            let mut parser = Parser::new_with_callbacks(rows, cols, 0, Requests::default());
            parser.process(output.as_bytes());
            assert_eq!(parser.screen().contents(), "");
            parser.callbacks_mut().copied.take()
        };
        // «Привет» с дополнением и без, с обоими окончаниями, вид буфера пропущен.
        let text = Some("Привет!".to_owned());
        assert_eq!(copied("\x1b]52;c;0J/RgNC40LLQtdGCIQ==\x07"), text);
        assert_eq!(copied("\x1b]52;c;0J/RgNC40LLQtdGCIQ\x1b\\"), text);
        assert_eq!(copied("\x1b]52;;0J/RgNC40LLQtdGCIQ==\x07"), text);
        assert_eq!(copied("\x1b]52;pc;0J/RgNC40LLQtdGCIQ==\x07"), text);
        // Выделение X11, запрос чужого буфера, пустое, не base64, не UTF-8.
        for output in ["p;0J/RgA==", "c;?", "c;", "c;!!!", "c;A", "c;/w=="] {
            assert_eq!(copied(&format!("\x1b]52;{output}\x07")), None, "{output}");
        }
    }

    #[test]
    fn output_is_split_after_cursor_queries() {
        let parts = |output: &'static str| -> Vec<&str> {
            let parts = cursor_queries(output.as_bytes());
            parts.map(|p| std::str::from_utf8(p).unwrap()).collect()
        };
        assert_eq!(parts(""), [""; 0]);
        assert_eq!(parts("один\n"), ["один\n"]);
        assert_eq!(parts("a\x1b[6nb\x1b[6n"), ["a\x1b[6n", "b\x1b[6n"]);
        assert_eq!(parts("n\x1b[Hb"), ["n", "\x1b[Hb"]);
    }

    /// Так начинает и заканчивает opencode: запоминает место курсора, двигает
    /// его, спрашивая ширину знаков, возвращает и открывает другой экран.
    #[cfg(unix)]
    #[test]
    fn cursor_returns_after_a_full_screen_program() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("client.sh");
        let text = "stty raw -echo\nprintf 'one\\r\\ntwo\\r\\n'\n\
            printf '\\033[s\\033[6n\\033[H\\033[6n\\033[Hab\\033[6n\\033[u'\n\
            printf '\\033[s\\033[?1049h\\033[5;5Hfull'\n\
            answer=$(dd bs=1 count=18 2>/dev/null | tr '\\033' 'E')\n\
            printf '\\033[?1049l\\033[u%s' \"$answer\"\nsleep 60\n";
        std::fs::write(&script, text).unwrap();
        let shell = format!("/bin/sh {}", script.display());
        let console = Console::start(&shell, dir.path(), 10, 40, || {}).unwrap();
        wait(&console, "abe\ntwo\nE[3;1RE[1;1RE[1;3R");
    }

    /// Управляющие знаки вставки не должны сойти за клавиши, в том числе
    /// закончить вставку раньше времени.
    #[cfg(unix)]
    #[test]
    fn pasted_control_characters_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let mut console = Console::start("/bin/sh", dir.path(), 10, 60, || {}).unwrap();
        console.write(b"stty raw -echo; printf '\\033[?2004hready'; cat -v\r");
        wait(&console, "ready");
        console.paste("ab\x1b[201~\x03\u{9b}\x7fc\n");
        // `cat -v` показывает и перевод строки. Русских букв здесь нет: в
        // macOS он показывает их иначе, чем в Linux.
        wait(&console, "^[[200~ab[201~c^M^[[201~");
    }

    /// Программа не читает ввод: вставка ждёт в очереди, а не в редакторе, и
    /// доходит целиком, когда чтение начинается.
    #[cfg(unix)]
    #[test]
    fn large_paste_does_not_wait_for_the_program() {
        const LINES: usize = 4000;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("late.sh");
        let text = "#!/bin/sh\nstty -echo\necho started\n\
            while [ ! -e go ]; do sleep 0.05; done\n\
            echo lines $(head -n 4000 | wc -l)\nsleep 60\n";
        std::fs::write(&script, text).unwrap();
        let shell = format!("/bin/sh {}", script.display());
        let mut console = Console::start(&shell, dir.path(), 10, 40, || {}).unwrap();
        wait(&console, "started");
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            console.paste(&format!("{}\n", "x".repeat(79)).repeat(LINES));
            let _ = send.send(console);
        });
        let console = receive.recv_timeout(Duration::from_secs(10));
        let console = console.expect("the paste waits for the program");
        std::fs::write(dir.path().join("go"), "").unwrap();
        wait(&console, &format!("lines {LINES}"));
    }

    #[test]
    fn reading_ends_even_after_a_panic() {
        let alive = Arc::new(AtomicBool::new(true));
        let (send, woken) = mpsc::channel();
        let reading = Reading {
            alive: Arc::clone(&alive),
            wake: move || {
                let _ = send.send(());
            },
        };
        let thread = std::thread::spawn(move || {
            let _reading = reading;
            panic!("broken output");
        });
        assert!(thread.join().is_err());
        assert!(!alive.load(Ordering::SeqCst));
        assert!(woken.try_recv().is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn missing_shell_is_an_error_or_ends_at_once() {
        let dir = tempfile::tempdir().unwrap();
        match Console::start("/nonexistent/shell", dir.path(), 5, 20, || {}) {
            Err(_) => {}
            Ok(mut console) => {
                let start = Instant::now();
                while !console.finished() {
                    assert!(start.elapsed() < Duration::from_secs(20));
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}
