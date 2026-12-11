//! Состояние терминала и чтение событий.

use std::io::{self, Stdout, Write, stderr, stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, Once, PoisonError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::backend::{Backend, ClearType, CrosstermBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::crossterm::cursor::{Hide, MoveTo, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, Event, KeyCode, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::queue;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
    supports_keyboard_enhancement,
};
use ratatui::layout::{Position, Size};

use crate::input::{Input, InputDecoder, Platform};

static ENHANCED: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PANIC_HOOK: Once = Once::new();
/// Поток, который рисует. Паника в остальных программу не завершает.
static OWNER: Mutex<Option<ThreadId>> = Mutex::new(None);
/// Сообщения о панике в остальных потоках, выводятся по выходе.
static REPORTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const MAX_REPORTS: usize = 10;

/// Терминал в режиме программы. Исходное состояние возвращается при
/// уничтожении значения и при панике.
pub struct Terminal {
    inner: ratatui::Terminal<QuietBackend<Stdout>>,
}

impl Terminal {
    pub fn enter(mouse: bool) -> io::Result<Self> {
        PANIC_HOOK.call_once(|| {
            let default = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                if ACTIVE.load(Ordering::SeqCst) && !is_owner() {
                    // Вывод сейчас испортил бы экран.
                    report(info.to_string());
                    return;
                }
                restore();
                default(info);
            }));
        });
        *OWNER.lock().unwrap_or_else(PoisonError::into_inner) = Some(std::thread::current().id());
        ACTIVE.store(true, Ordering::SeqCst);
        Self::setup(mouse).inspect_err(|_| restore())
    }

    fn setup(mouse: bool) -> io::Result<Self> {
        enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen)?;
        if mouse {
            execute!(stdout(), EnableMouseCapture)?;
        }
        if Platform::CURRENT == Platform::Unix {
            // В Windows о фокусе сообщается всегда.
            execute!(stdout(), EnableBracketedPaste, EnableFocusChange)?;
            // С этим протоколом терминал передаёт Ctrl + кириллица.
            if supports_keyboard_enhancement().unwrap_or(false) {
                execute!(
                    stdout(),
                    PushKeyboardEnhancementFlags(
                        KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    )
                )?;
                ENHANCED.store(true, Ordering::SeqCst);
            }
        }
        let inner = ratatui::Terminal::new(QuietBackend::new(stdout()))?;
        Ok(Self { inner })
    }

    /// Стирает экран, следующая отрисовка выведет его целиком.
    pub fn clear(&mut self) -> io::Result<()> {
        // `clear()` спросил бы позицию курсора, а ответ перехватил бы поток ввода.
        let area = self.inner.size()?.into();
        self.inner.resize(area)
    }

    pub fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> io::Result<()> {
        self.inner.draw(render).map(|_| ())
    }

    /// Поддерживает ли терминал расширенный протокол клавиатуры.
    pub fn enhanced_keyboard() -> bool {
        ENHANCED.load(Ordering::SeqCst)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        restore();
        let mut reports = REPORTS.lock().unwrap_or_else(PoisonError::into_inner);
        for report in reports.drain(..) {
            let _ = writeln!(stderr(), "vkcode: {report}");
        }
    }
}

fn is_owner() -> bool {
    let owner = *OWNER.lock().unwrap_or_else(PoisonError::into_inner);
    owner == Some(std::thread::current().id())
}

fn report(text: String) {
    let mut reports = REPORTS.lock().unwrap_or_else(PoisonError::into_inner);
    if reports.len() < MAX_REPORTS {
        reports.push(text);
    }
}

/// Ошибки не важны: терминал мог уже исчезнуть.
fn restore() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    if ENHANCED.load(Ordering::SeqCst) {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
    if Platform::CURRENT == Platform::Unix {
        let _ = execute!(stdout(), DisableBracketedPaste, DisableFocusChange);
    }
    let _ = execute!(stdout(), DisableMouseCapture);
    let _ = execute!(stdout(), LeaveAlternateScreen, Show);
    let _ = disable_raw_mode();
}

/// Вывод, который не трогает курсор без нужды.
///
/// `ratatui` в каждой отрисовке заново показывает курсор и ставит его на место,
/// даже когда на экране ничего не изменилось, а ячейки пишет при видимом курсоре.
/// Windows Terminal на каждую такую команду перерисовывает курсор, и тот мигает.
/// Здесь курсор прячется на время вывода ячеек, а показывается и переставляется
/// только когда это что-то меняет.
struct QuietBackend<W: Write> {
    inner: CrosstermBackend<W>,
    /// Что сейчас у терминала. `None`: неизвестно.
    shown: Option<bool>,
    at: Option<Position>,
    /// Что попросил `ratatui`, отправляется при [`Backend::flush`].
    want_shown: bool,
    want_at: Option<Position>,
}

impl<W: Write> QuietBackend<W> {
    fn new(writer: W) -> Self {
        Self {
            inner: CrosstermBackend::new(writer),
            shown: None,
            at: None,
            want_shown: false,
            want_at: None,
        }
    }
}

impl<W: Write> Backend for QuietBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut content = content.peekable();
        if content.peek().is_none() {
            return Ok(());
        }
        if self.shown != Some(false) {
            queue!(self.inner, Hide)?;
            self.shown = Some(false);
        }
        self.at = None;
        self.inner.draw(content)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.want_shown = false;
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.want_shown = true;
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        self.inner.get_cursor_position()
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        self.want_at = Some(position.into());
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.at = None;
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.at = None;
        self.inner.clear_region(clear_type)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.at = None;
        self.inner.append_lines(n)
    }

    fn size(&self) -> io::Result<Size> {
        self.inner.size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        self.inner.window_size()
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.want_shown {
            if let Some(p) = self.want_at
                && self.at != Some(p)
            {
                queue!(self.inner, MoveTo(p.x, p.y))?;
                self.at = Some(p);
            }
            if self.shown != Some(true) {
                queue!(self.inner, Show)?;
                self.shown = Some(true);
            }
        } else if self.shown != Some(false) {
            queue!(self.inner, Hide)?;
            self.shown = Some(false);
        }
        Backend::flush(&mut self.inner)
    }
}

/// События, прочитанные подряд, и их толкование.
pub struct Batch {
    pub raw: Vec<Event>,
    pub inputs: Vec<Input>,
}

struct EventReader {
    decoder: InputDecoder,
}

/// Ограничение пачки, чтобы большая вставка не останавливала отрисовку.
const MAX_BATCH: usize = 8192;
/// Сколько ждать следующую клавишу, когда поток похож на вставку.
const PASTE_GAP: Duration = Duration::from_millis(8);
/// Столько символов подряд уже похоже на вставку.
const PASTE_SUSPECT: usize = 3;

impl EventReader {
    fn new() -> Self {
        Self {
            decoder: InputDecoder::new(Platform::CURRENT),
        }
    }

    /// Ждёт событие и забирает всё, что уже пришло следом.
    fn read(&mut self) -> io::Result<Batch> {
        let mut raw = vec![event::read()?];
        let mut typed = 0;
        while raw.len() < MAX_BATCH {
            if let Some(Event::Key(key)) = raw.last()
                && key.is_press()
                && matches!(key.code, KeyCode::Char(_) | KeyCode::Enter | KeyCode::Tab)
            {
                typed += 1;
            }
            let wait = if Platform::CURRENT == Platform::Windows && typed >= PASTE_SUSPECT {
                PASTE_GAP
            } else {
                Duration::ZERO
            };
            if !event::poll(wait)? {
                break;
            }
            raw.push(event::read()?);
        }
        let inputs = self.decoder.decode(&raw, Instant::now());
        Ok(Batch { raw, inputs })
    }
}

/// Ввод, который читает отдельный поток.
///
/// Если терминал исчез, `crossterm` может не вернуться из чтения никогда. Основной
/// цикл при этом продолжает работать и успевает записать несохранённые правки.
pub struct Events {
    receiver: Receiver<io::Result<Batch>>,
    sender: Sender<io::Result<Batch>>,
}

impl Events {
    /// Запускается после [`Terminal::enter`]: тот сам читает ответы терминала.
    pub fn start() -> Self {
        let (sender, receiver) = channel();
        let own = sender.clone();
        std::thread::spawn(move || {
            let mut reader = EventReader::new();
            loop {
                let batch = reader.read();
                let failed = batch.is_err();
                if sender.send(batch).is_err() || failed {
                    return;
                }
            }
        });
        Self {
            receiver,
            sender: own,
        }
    }

    /// Будит ожидание [`Events::next`] из другого потока.
    pub fn waker(&self) -> impl Fn() + Send + Sync + 'static {
        let sender = Mutex::new(self.sender.clone());
        move || {
            let empty = Batch {
                raw: Vec::new(),
                inputs: Vec::new(),
            };
            let sender = sender.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = sender.send(Ok(empty));
        }
    }

    /// Ждёт ввод не дольше `timeout`.
    pub fn next(&self, timeout: Duration) -> io::Result<Option<Batch>> {
        match self.receiver.recv_timeout(timeout) {
            Ok(batch) => batch.map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(io::Error::other("input thread stopped")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::widgets::Paragraph;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Clone, Default)]
    struct Shared(Rc<RefCell<Vec<u8>>>);

    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Shared {
        fn take(&self) -> String {
            String::from_utf8(std::mem::take(&mut *self.0.borrow_mut())).unwrap()
        }
    }

    fn frame(
        t: &mut ratatui::Terminal<QuietBackend<Shared>>,
        text: &str,
        cursor: Option<(u16, u16)>,
    ) {
        t.draw(|f| {
            f.render_widget(Paragraph::new(text), f.area());
            if let Some((x, y)) = cursor {
                f.set_cursor_position(Position::new(x, y));
            }
        })
        .unwrap();
    }

    #[test]
    fn cursor_is_sent_only_when_it_changes() {
        let out = Shared::default();
        let backend = QuietBackend::new(out.clone());
        let options = ratatui::TerminalOptions {
            viewport: ratatui::Viewport::Fixed(ratatui::layout::Rect::new(0, 0, 10, 2)),
        };
        let mut t = ratatui::Terminal::with_options(backend, options).unwrap();

        frame(&mut t, "ab", Some((2, 0)));
        let first = out.take();
        let hide = first.find("\x1b[?25l").expect("hidden while drawing");
        let text = first.find("ab").unwrap();
        let mv = first.rfind("\x1b[1;3H").expect("cursor placed");
        let show = first.rfind("\x1b[?25h").expect("cursor shown");
        assert!(hide < text && text < mv && mv < show, "{first:?}");

        // Ничего не изменилось: в терминал ничего не уходит.
        frame(&mut t, "ab", Some((2, 0)));
        assert_eq!(out.take(), "");

        // Только курсор сдвинулся: одно перемещение, без показа.
        frame(&mut t, "ab", Some((1, 0)));
        assert_eq!(out.take(), "\x1b[1;2H");

        // Новый текст: курсор прячется на время вывода и возвращается на место.
        frame(&mut t, "abc", Some((1, 0)));
        let third = out.take();
        assert!(third.starts_with("\x1b[?25l"), "{third:?}");
        assert!(third.ends_with("\x1b[1;2H\x1b[?25h"), "{third:?}");

        // Курсор не нужен: прячется один раз.
        frame(&mut t, "abc", None);
        assert_eq!(out.take(), "\x1b[?25l");
        frame(&mut t, "abc", None);
        assert_eq!(out.take(), "");
    }
}
