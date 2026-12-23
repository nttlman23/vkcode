//! Проверки собранной программы в псевдотерминале.
//!
//! Общие тесты идут и в Linux, и в Windows (ConPTY). Экран восстанавливает эмулятор
//! терминала, поэтому проверяется то, что увидел бы пользователь.

#![cfg_attr(not(unix), allow(dead_code))]

use std::fs;
use std::io::{Read, Write};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const ROWS: u16 = 24;
const COLS: u16 = 100;
const PATIENCE: Duration = Duration::from_secs(20);

const ENTER: &str = "\r";
const ESC: &str = "\x1b";
const TAB: &str = "\t";
const F1: &str = "\x1bOP";
const F4: &str = "\x1bOS";
const F5: &str = "\x1b[15~";
const F6: &str = "\x1b[17~";
const F7: &str = "\x1b[18~";
const F9: &str = "\x1b[20~";
const DOWN: &str = "\x1b[B";
const RIGHT: &str = "\x1b[C";
const CTRL_A: &str = "\x01";
const CTRL_C: &str = "\x03";
const CTRL_E: &str = "\x05";
const CTRL_F: &str = "\x06";
const CTRL_Q: &str = "\x11";
const CTRL_R: &str = "\x12";
const CTRL_S: &str = "\x13";
const CTRL_V: &str = "\x16";
const CTRL_Z: &str = "\x1a";

fn size(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("size is not zero")
}

/// Что умеет изображаемый терминал.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Terminal {
    Plain,
    /// Расширенный протокол клавиатуры и графика Kitty.
    Kitty,
    Sixel,
    /// Не отвечает ни на что.
    Silent,
}

struct Seen {
    parser: vt100::Parser,
    raw: Vec<u8>,
}

/// Отдельные каталоги настроек и состояния, чтобы не трогать настоящие.
struct Home {
    dir: tempfile::TempDir,
    terminal: Terminal,
    env: Vec<(&'static str, &'static str)>,
}

impl Home {
    /// Программа здесь уже запускалась: знакомство не предлагается.
    fn new() -> Self {
        let home = Self::fresh();
        fs::create_dir_all(home.path("state/vkcode")).unwrap();
        home
    }

    /// Чистая система.
    fn fresh() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            terminal: Terminal::Plain,
            env: Vec::new(),
        }
    }

    fn on(terminal: Terminal) -> Self {
        Self {
            terminal,
            ..Self::new()
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn config(&self, text: &str) {
        let dir = self.path("config/vkcode");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), text).unwrap();
    }

    /// Файлы восстановления.
    fn copies(&self) -> usize {
        let dir = self.path("state/vkcode/recovery");
        fs::read_dir(dir).map_or(0, Iterator::count)
    }

    /// Содержимое резервных копий.
    fn backups(&self) -> Vec<Vec<u8>> {
        let entries = fs::read_dir(self.path("state/vkcode/backups"));
        let entries = entries.into_iter().flatten().flatten();
        entries.map(|e| fs::read(e.path()).unwrap()).collect()
    }

    /// Есть ли готовая копия. Число файлов этого не скажет: пока копия пишется,
    /// рядом с блокировкой лежит временный файл.
    fn has_copy(&self) -> bool {
        let Ok(entries) = fs::read_dir(self.path("state/vkcode/recovery")) else {
            return false;
        };
        entries
            .flatten()
            .any(|e| e.path().extension().is_some_and(|e| e == "rec"))
    }

    fn start(&self, args: &[&str]) -> Session {
        let mut command = CommandBuilder::new(env!("CARGO_BIN_EXE_vkcode"));
        command.args(["--lang", "ru"]);
        command.args(args);
        self.spawn(command)
    }

    fn spawn(&self, mut command: CommandBuilder) -> Session {
        let pty = native_pty_system()
            .openpty(PtySize {
                rows: ROWS,
                cols: COLS,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        command.cwd(self.dir.path());
        for name in [
            "TMUX",
            "STY",
            "TERM_PROGRAM",
            "KONSOLE_VERSION",
            "WEZTERM_EXECUTABLE",
        ] {
            command.env_remove(name);
        }
        // Настоящий буфер обмена тесты не трогают.
        for name in [
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "WAYLAND_SOCKET",
            "XDG_RUNTIME_DIR",
        ] {
            command.env_remove(name);
        }
        command.env("TERM", "xterm-256color");
        for name in ["XDG_CONFIG_HOME", "APPDATA"] {
            command.env(name, self.path("config"));
        }
        for name in ["XDG_STATE_HOME", "LOCALAPPDATA"] {
            command.env(name, self.path("state"));
        }
        // Корзина Linux: удалённое тестами остаётся в песочнице.
        command.env("XDG_DATA_HOME", self.path("data"));
        for (name, value) in &self.env {
            command.env(name, value);
        }
        let child = pty.slave.spawn_command(command).unwrap();
        drop(pty.slave);

        let writer = Arc::new(Mutex::new(pty.master.take_writer().unwrap()));
        let seen = Arc::new(Mutex::new(Seen {
            parser: vt100::Parser::new(size(ROWS), size(COLS), 0),
            raw: Vec::new(),
        }));
        let detach = Arc::new(AtomicBool::new(false));
        let mut reader = pty.master.try_clone_reader().unwrap();
        let thread = {
            let (writer, seen) = (Arc::clone(&writer), Arc::clone(&seen));
            let (detach, terminal) = (Arc::clone(&detach), self.terminal);
            thread::spawn(move || {
                let mut answers = Answers::new(terminal);
                let mut chunk = [0; 8192];
                while let Ok(n) = reader.read(&mut chunk) {
                    if n == 0 || detach.load(Ordering::SeqCst) {
                        break;
                    }
                    let mut seen = seen.lock().unwrap();
                    seen.raw.extend_from_slice(&chunk[..n]);
                    seen.parser.process(&chunk[..n]);
                    let reply = answers.next(&seen.raw);
                    drop(seen);
                    if !reply.is_empty() {
                        let mut writer = writer.lock().unwrap();
                        let _ = writer.write_all(reply.as_bytes());
                        let _ = writer.flush();
                    }
                }
            })
        };
        Session {
            child,
            master: Some(pty.master),
            writer: Some(writer),
            seen,
            detach,
            thread: Some(thread),
        }
    }

    /// Открывает файл и ждёт, когда программа появится на экране.
    fn open(&self, args: &[&str]) -> Session {
        let session = self.start(args);
        session.wait_for("F1: справка");
        session
    }
}

/// Ответы терминала на запросы программы.
struct Answers {
    terminal: Terminal,
    attributes: usize,
    cursor: usize,
}

impl Answers {
    fn new(terminal: Terminal) -> Self {
        Self {
            terminal,
            attributes: 0,
            cursor: 0,
        }
    }

    fn next(&mut self, raw: &[u8]) -> String {
        let count = |what: &[u8]| raw.windows(what.len()).filter(|w| *w == what).count();
        let mut reply = String::new();
        // ConPTY при запуске спрашивает позицию курсора и ждёт ответа.
        while self.cursor < count(b"\x1b[6n") {
            self.cursor += 1;
            reply.push_str("\x1b[1;1R");
        }
        if self.terminal == Terminal::Silent {
            return reply;
        }
        while self.attributes < count(b"\x1b[c") {
            self.attributes += 1;
            let graphics = self.attributes > 1;
            reply.push_str(match (self.terminal, graphics) {
                (Terminal::Kitty, false) => "\x1b[?0u\x1b[?62c",
                (Terminal::Kitty, true) => "\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[?62;22c",
                (Terminal::Sixel, true) => "\x1b[6;20;10t\x1b[?62;4;22c",
                _ => "\x1b[?62;22c",
            });
        }
        reply
    }
}

struct Session {
    child: Box<dyn Child + Send + Sync>,
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Option<Arc<Mutex<Box<dyn Write + Send>>>>,
    seen: Arc<Mutex<Seen>>,
    detach: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Session {
    fn send(&self, text: &str) {
        let mut writer = self.writer.as_ref().unwrap().lock().unwrap();
        writer.write_all(text.as_bytes()).unwrap();
        writer.flush().unwrap();
        drop(writer);
        // В Windows быстрый поток символов считается вставкой.
        thread::sleep(Duration::from_millis(60));
    }

    /// Набирает текст как человек, по одной клавише.
    fn type_text(&self, text: &str) {
        for c in text.chars() {
            self.send(c.encode_utf8(&mut [0; 4]));
        }
    }

    fn screen(&self) -> String {
        self.seen.lock().unwrap().parser.screen().contents()
    }

    fn raw(&self) -> Vec<u8> {
        self.seen.lock().unwrap().raw.clone()
    }

    fn raw_len(&self) -> usize {
        self.seen.lock().unwrap().raw.len()
    }

    fn contains(&self, from: usize, what: &str) -> bool {
        let raw = self.raw();
        raw[from..]
            .windows(what.len())
            .any(|w| w == what.as_bytes())
    }

    fn wait(&self, what: &str, ready: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !ready(self) {
            assert!(
                start.elapsed() < PATIENCE,
                "не дождались: {what}\n--- экран ---\n{}",
                self.screen()
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for(&self, text: &str) {
        self.wait(text, |s| s.screen().contains(text));
    }

    fn wait_gone(&self, text: &str) {
        self.wait(&format!("исчезнет {text}"), |s| {
            !s.screen().contains(text)
        });
    }

    fn wait_file(&self, path: &Path, text: &str) {
        self.wait(&format!("в файле {text:?}"), |_| {
            fs::read_to_string(path).is_ok_and(|t| t == text)
        });
    }

    /// Ждёт завершения, возвращает код.
    fn code(&mut self) -> u32 {
        let start = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.exit_code();
            }
            if start.elapsed() > PATIENCE {
                let _ = self.child.kill();
                panic!("программа не завершилась\n{}", self.screen());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn quit(&mut self) {
        self.send(CTRL_Q);
        assert_eq!(self.code(), 0);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn arg(path: &Path) -> &str {
    path.to_str().unwrap()
}

// --- Общие проверки ---

#[test]
fn text_is_typed_saved_and_reopened() {
    let home = Home::new();
    let path = home.path("новый.md");
    let mut s = home.open(&[arg(&path)]);
    s.type_text("# Привет");
    s.wait_for("# Привет");
    s.send(CTRL_S);
    s.wait_file(&path, "# Привет");
    s.quit();
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("# Привет");
    s.quit();
    assert_eq!(home.copies(), 0);
}

#[test]
fn both_hotkeys_switch_modes() {
    let home = Home::new();
    let path = home.write("a.md", "# Глава\n\n- [x] **дело**\n");
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("ПРАВКА");
    s.send(F5);
    s.wait_for("ПРОСМОТР");
    s.wait_for("☑ дело");
    assert!(!s.screen().contains("**"));
    s.send(CTRL_E);
    s.wait_for("ПРАВКА");
    s.wait_for("**дело**");
    s.quit();
}

#[test]
fn flowchart_is_drawn_in_preview() {
    let home = Home::new();
    let text = "```mermaid\nflowchart TD\n  A[Токен] -->|вход| B[(База)]\n```\n";
    let file = home.write("a.md", text);
    let mut s = home.open(&[arg(&file)]);
    s.wait_for("flowchart TD");
    s.send(F5);
    s.wait_for("│ Токен │");
    s.wait_for("├──────┤");
    s.wait_gone("flowchart TD");
    s.send(F5);
    s.wait_for("flowchart TD");
    s.quit();
}

#[test]
fn quitting_with_changes_asks_first() {
    let home = Home::new();
    let path = home.write("a.md", "старое");
    let mut s = home.open(&[arg(&path)]);
    s.type_text("x");
    s.wait_for("xстарое");
    s.send(CTRL_Q);
    s.wait_for("Не сохранять");
    s.send(ESC);
    s.wait_gone("Не сохранять");
    s.send(CTRL_Q);
    s.wait_for("Не сохранять");
    s.send(DOWN);
    s.send(ENTER);
    assert_eq!(s.code(), 0);
    assert_eq!(home.read("a.md"), "старое");
    assert_eq!(home.copies(), 0);
}

#[test]
fn undo_and_internal_clipboard() {
    let home = Home::new();
    let path = home.write("a.md", "кот");
    let mut s = home.open(&[arg(&path)]);
    s.send(CTRL_A);
    s.type_text("x");
    s.wait_for("1 x");
    s.send(CTRL_Z);
    s.wait_for("1 кот");
    if cfg!(unix) {
        s.send(CTRL_A);
        s.send(CTRL_C);
        s.send("\x1b[F");
        s.send(CTRL_V);
        s.wait_for("1 коткот");
        s.send(CTRL_Z);
        s.wait_gone("коткот");
    }
    s.send(CTRL_S);
    s.quit();
    assert_eq!(home.read("a.md"), "кот");
}

#[test]
fn search_and_replace() {
    let home = Home::new();
    let path = home.write("a.md", "кот Кот\nпёс\n");
    let mut s = home.open(&[arg(&path)]);
    s.send(CTRL_F);
    s.type_text("кот");
    s.send(ENTER);
    s.wait_for("1 из 2");
    s.send(CTRL_R);
    s.wait_for("Заменить [");
    s.send(ENTER);
    s.wait_for("Заменить на");
    s.type_text("кит");
    s.send(ENTER);
    s.wait_for("Пробел: пропустить");
    s.type_text("ф");
    s.wait_for("Заменено: 2");
    s.send(CTRL_S);
    s.wait_file(&path, "кит кит\nпёс\n");
    s.quit();
}

#[test]
fn lists_continue_while_typing() {
    let home = Home::new();
    let path = home.write("a.md", "\n");
    let mut s = home.open(&[arg(&path)]);
    s.type_text("- раз");
    s.send(ENTER);
    s.type_text("два");
    s.wait_for("- два");
    s.send(CTRL_S);
    s.wait_file(&path, "- раз\n- два\n");
    s.quit();
}

#[test]
fn encoding_and_line_ends_are_kept() {
    let home = Home::new();
    // «Обычный текст\r\n» в CP1251.
    let original = b"\xce\xe1\xfb\xf7\xed\xfb\xe9 \xf2\xe5\xea\xf1\xf2\r\n";
    let path = home.write("a.md", original);
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("Обычный текст");
    s.wait_for("CP1251 | CRLF");
    s.type_text("Ж");
    s.send(CTRL_S);
    let want = [b"\xc6".as_slice(), original].concat();
    s.wait("сохранение", |_| fs::read(&path).unwrap() == want);
    assert_eq!(home.backups(), [original]);
    s.quit();
    assert!(home.backups().is_empty(), "removed after a normal exit");
}

#[test]
fn checkbox_and_link_in_preview() {
    let home = Home::new();
    let path = home.write("a.md", "[файл](b.md)\n\n- [ ] дело\n");
    home.write("b.md", "# Второй\n");
    let mut s = home.open(&["--view", arg(&path)]);
    s.send(TAB);
    s.wait_for("Enter: b.md");
    s.send(ENTER);
    s.wait_for("Второй");
    s.send("\x1b[1;3D");
    s.wait_for("☐ дело");
    s.send(TAB);
    s.send(TAB);
    s.send(" ");
    s.wait_for("☑ дело");
    s.send(CTRL_S);
    s.wait_file(&path, "[файл](b.md)\n\n- [x] дело\n");
    s.quit();
}

#[test]
fn foreign_change_is_noticed() {
    let home = Home::new();
    let path = home.write("a.md", "моё\n");
    let mut s = home.open(&[arg(&path)]);
    fs::write(&path, "чужое, длиннее\n").unwrap();
    s.wait_for("Файл изменён другой программой");
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("чужое, длиннее");
    s.quit();
}

#[test]
fn killed_session_is_restored() {
    let home = Home::new();
    let path = home.write("a.md", "старое\n");
    let mut s = home.open(&[arg(&path)]);
    s.type_text("правка ");
    s.wait("копия записана", |_| home.has_copy());
    s.child.kill().unwrap();
    s.child.wait().unwrap();
    drop(s);
    let mut s = home.start(&[arg(&path)]);
    s.wait_for("Найдены несохранённые правки");
    s.send(ENTER);
    s.wait_for("правка старое");
    assert_eq!(home.read("a.md"), "старое\n");
    s.send(CTRL_S);
    s.wait_file(&path, "правка старое\n");
    s.quit();
    assert_eq!(home.copies(), 0);
}

#[test]
fn directory_is_opened_and_a_file_is_chosen() {
    let home = Home::new();
    let dir = home.path("docs");
    fs::create_dir_all(dir.join("глубже")).unwrap();
    fs::write(dir.join("a.md"), "первый\n").unwrap();
    fs::write(dir.join("глубже").join("b.md"), "второй\n").unwrap();
    let mut s = home.start(&[arg(&dir)]);
    s.wait_for("ФАЙЛЫ");
    s.wait_for("глубже");
    s.send(ENTER);
    s.wait_for("b.md");
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("второй");
    s.type_text("ещё ");
    s.wait_for("ещё второй");
    // Другой файл открывается во вкладке, правки остаются в своей.
    s.send(F4);
    s.wait_for("ФАЙЛЫ");
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("первый");
    s.wait_for("b.md* ×");
    // Ctrl+PageUp: назад к изменённому файлу.
    s.send("\x1b[5;5~");
    s.wait_for("ещё второй");
    s.send(CTRL_S);
    s.wait_file(&dir.join("глубже").join("b.md"), "ещё второй\n");
    s.send(F4);
    s.send(F4);
    s.wait_gone("▾ глубже");
    s.quit();
}

#[test]
fn field_is_split_and_joined_with_keys() {
    let home = Home::new();
    let path = home.write("a.md", "строка\n");
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("строка");
    // Ctrl+\ приходит байтом 0x1c.
    s.send("\x1c");
    s.wait("две половины", |s| {
        s.screen().matches("a.md ×").count() == 2
    });
    s.type_text("новая ");
    s.wait("текст в обеих", |s| {
        s.screen().matches("новая строка").count() == 2
    });
    // Ctrl+W: второй вид закрывается без вопроса.
    s.send("\x17");
    s.wait_gone("a.md ×");
    s.send(CTRL_S);
    s.wait_file(&path, "новая строка\n");
    s.quit();
}

#[test]
fn settings_are_changed_in_the_program() {
    let home = Home::new();
    home.config("# моё\n[editor]\nline_numbers = true # номера\n");
    let path = home.write("a.md", "строка\n");
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("1 строка");
    s.send(F9);
    s.wait_for("Номера строк");
    for _ in 0..4 {
        s.send(DOWN);
    }
    s.send(RIGHT);
    s.send(ENTER);
    s.wait_for("Настройки сохранены");
    s.wait_gone("1 строка");
    assert_eq!(
        home.read("config/vkcode/config.toml"),
        "# моё\n[editor]\nline_numbers = false # номера\n"
    );
    s.quit();
    let mut s = home.open(&[arg(&path)]);
    assert!(!s.screen().contains("1 строка"));
    s.quit();
}

#[test]
fn line_numbers_are_toggled_and_remembered() {
    let home = Home::new();
    let path = home.write("a.md", "строка\n");
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("1 строка");
    s.send(F6);
    s.wait_for("Номера строк: нет");
    s.wait_gone("1 строка");
    s.quit();
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("строка");
    assert!(!s.screen().contains("1 строка"));
    s.send(F6);
    s.wait_for("1 строка");
    s.quit();
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("1 строка");
    s.quit();
}

#[test]
fn without_arguments_the_current_directory_is_shown() {
    let home = Home::new();
    home.write("заметка.md", "текст\n");
    let mut s = home.start(&[]);
    s.wait_for("ФАЙЛЫ");
    s.wait_for("заметка.md");
    // Рядом лежит каталог состояния: к файлу переходит первая буква имени.
    s.type_text("з");
    s.send(ENTER);
    s.wait_for("1 текст");
    s.quit();
}

#[test]
fn files_are_created_renamed_and_moved_to_the_trash() {
    const CTRL_N: &str = "\x0e";
    const F2: &str = "\x1bOQ";
    const DELETE: &str = "\x1b[3~";
    const DOWN: &str = "\x1b[B";
    let home = Home::new();
    home.write("старый.md", "текст\n");
    let mut s = home.start(&[]);
    s.wait_for("старый.md");
    // Рядом с выбранным файлом, а не в каталоге песочницы.
    s.send("с");
    // Новый файл: имя набирается перед готовым расширением и сразу открывается.
    s.send(CTRL_N);
    s.wait_for("Новый файл");
    s.send("новый");
    s.send(ENTER);
    s.wait_for("Создано: новый.md");
    assert!(home.path("новый.md").is_file());
    s.send("строка");
    s.send("\x13");
    s.wait_for("Сохранено");
    assert_eq!(fs::read_to_string(home.path("новый.md")).unwrap(), "строка");
    // Переименование открытого файла: запись идёт под новым именем.
    s.send("\x0f");
    s.wait_for("ФАЙЛЫ");
    s.send(F2);
    s.wait_for("Новое имя");
    s.send("\x7f\x7f\x7f\x7f\x7fпервый");
    s.send(ENTER);
    s.wait_for("Переименовано: первый.md");
    assert!(home.path("первый.md").is_file() && !home.path("новый.md").exists());
    // Удаление: сначала отмена, затем в корзину.
    s.send("с");
    s.send(DELETE);
    s.wait_for("Удалить файл «старый.md»?");
    s.send(ENTER);
    s.wait_gone("Удалить файл");
    assert!(home.path("старый.md").is_file());
    s.send(DELETE);
    s.wait_for("Удалить файл «старый.md»?");
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("Перенесено в корзину: старый.md");
    assert!(!home.path("старый.md").exists());
    if cfg!(target_os = "linux") {
        let kept = home
            .path("data")
            .join("Trash")
            .join("files")
            .join("старый.md");
        assert_eq!(fs::read_to_string(kept).unwrap(), "текст\n");
    }
    s.quit();
}

/// Без корзины удаление насовсем предлагается отдельным вопросом.
#[cfg(target_os = "linux")]
#[test]
fn without_a_trash_deleting_asks_again() {
    const DELETE: &str = "\x1b[3~";
    const DOWN: &str = "\x1b[B";
    let home = Home::new();
    // Каталог данных занят файлом: корзину не создать.
    home.write("data", "");
    home.write("лишний.md", "");
    let mut s = home.start(&[]);
    s.wait_for("лишний.md");
    s.send("л");
    s.send(DELETE);
    s.wait_for("Удалить файл «лишний.md»?");
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("Корзина недоступна");
    assert!(home.path("лишний.md").is_file());
    s.send(DOWN);
    s.send(ENTER);
    s.wait_for("Удалено: лишний.md");
    assert!(!home.path("лишний.md").exists());
    s.quit();
}

#[test]
fn first_start_offers_a_tour_once() {
    let home = Home::fresh();
    fs::create_dir(home.path("дело")).unwrap();
    home.write("дело/a.md", "мой текст\n");
    let mut s = home.start(&[arg(&home.path("дело"))]);
    s.wait_for("Показать основное?");
    s.send(ENTER);
    s.wait_for("Знакомство 1/6: Правка");
    s.wait_for("# Пример");
    s.type_text("x");
    s.wait_for("✓ Напечатайте");
    s.send(CTRL_S);
    s.wait_for("Ctrl+U: дальше");
    for step in 2..=6 {
        s.send("\x15");
        s.wait_for(&format!("Знакомство {step}/6"));
    }
    s.send("\x15");
    s.wait_for("Знакомство: Готово");
    s.send("\x15");
    s.wait_for("Знакомство можно открыть");
    s.quit();
    assert!(!home.path("state/vkcode/guide").exists());
    assert_eq!(home.read("дело/a.md"), "мой текст\n");
    let mut s = home.start(&[arg(&home.path("дело"))]);
    s.wait_for("ФАЙЛЫ");
    s.wait("без вопроса", |s| {
        !s.contains(0, "Добро пожаловать")
    });
    s.quit();
}

#[test]
fn backup_is_removed_after_a_normal_exit() {
    let home = Home::new();
    let path = home.write("a.md", "было\n");
    let mut s = home.open(&[arg(&path)]);
    s.wait_for("1 было");
    s.type_text("x");
    s.send("\x13");
    s.wait_for("Сохранено");
    assert_eq!(home.backups(), ["было\n".as_bytes()]);
    assert!(!home.path("a.md.bak").exists(), "not beside the file");
    s.quit();
    assert!(home.backups().is_empty());
}

#[test]
fn config_changes_keys_theme_and_saving() {
    let home = Home::new();
    home.config(
        "theme = \"light\"\ntypo = 1\n[keys]\ntoggle_mode = [\"f9\"]\n\
         [save]\nautosave = true\nautosave_delay_sec = 1\n",
    );
    let path = home.write("a.md", "старое\n");
    let mut s = home.start(&[arg(&path)]);
    s.wait_for("Конфиг: typo: неизвестный параметр");
    s.send(F9);
    s.wait_for("ПРОСМОТР");
    s.send(F9);
    s.wait_for("ПРАВКА");
    s.type_text("x");
    s.wait_file(&path, "xстарое\n");
    s.quit();
}

#[test]
fn help_and_unknown_options() {
    let run = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_vkcode"))
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        )
    };
    let (code, text) = run(&["--help"]);
    assert_eq!(code, Some(0));
    for option in [
        "--view",
        "--line",
        "--encoding",
        "--lang",
        "--config",
        "--keys",
    ] {
        assert!(text.contains(option), "{option}");
    }
    assert_eq!(
        run(&["--version"]).1.trim(),
        format!("vkcode {}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(run(&["--encoding", "latin1", "x.md"]).0, Some(2));
    assert_eq!(run(&["x.md"]).0, Some(1), "not a terminal");
}

// --- Windows ---

/// Вставка приходит потоком нажатий и не должна запускать помощь при вводе.
#[cfg(windows)]
#[test]
fn windows_paste_is_verbatim() {
    let home = Home::new();
    let path = home.write("a.md", "\n");
    let mut s = home.open(&[arg(&path)]);
    s.send("- раз\r- два\r- три");
    s.wait_for("- три");
    s.send(CTRL_S);
    s.wait_file(&path, "- раз\n- два\n- три\n");
    s.send(CTRL_Z);
    s.wait_gone("- раз");
    s.send(CTRL_S);
    s.wait_file(&path, "\n");
    s.quit();
}

// --- Unix ---

#[cfg(unix)]
mod unix {
    use super::*;

    fn signal(s: &Session, name: &str) {
        let pid = s.child.process_id().unwrap().to_string();
        let status = std::process::Command::new("kill")
            .args([name, &pid])
            .status();
        assert!(status.unwrap().success());
    }

    #[test]
    fn paste_is_verbatim_and_one_undo_step() {
        let home = Home::new();
        let path = home.write("a.md", "\n");
        let mut s = home.open(&[arg(&path)]);
        s.send("\x1b[200~- раз\r- два\x1b[201~");
        s.wait_for("- два");
        s.send(CTRL_S);
        s.wait_file(&path, "- раз\n- два\n");
        s.send(CTRL_Z);
        s.send(CTRL_S);
        s.wait_file(&path, "\n");
        s.quit();
    }

    #[test]
    fn russian_layout_shortcuts() {
        let home = Home::on(Terminal::Kitty);
        let path = home.write("a.md", "текст\n");
        let mut s = home.open(&[arg(&path)]);
        // Ctrl+У, Ctrl+Ы и Ctrl+Й в протоколе Kitty.
        s.send("\x1b[1091;5u");
        s.wait_for("ПРОСМОТР");
        s.send("\x1b[1091;5u");
        s.wait_for("ПРАВКА");
        s.type_text("ж");
        s.send("\x1b[1099;5u");
        s.wait_file(&path, "жтекст\n");
        s.send("\x1b[1081;5u");
        assert_eq!(s.code(), 0);
    }

    #[test]
    fn mouse_selects_text() {
        let home = Home::new();
        let path = home.write("a.md", "раз два\n");
        let mut s = home.open(&[arg(&path)]);
        // Номер строки занимает две колонки.
        s.send("\x1b[<0;3;2M\x1b[<32;7;2M\x1b[<0;7;2m");
        s.send("\x7f");
        s.send(CTRL_S);
        s.wait_file(&path, "два\n");
        s.quit();
    }

    /// Строка экрана с текстом, с единицы, как в событиях мыши.
    fn row_of(s: &Session, text: &str) -> usize {
        s.wait_for(text);
        1 + s.screen().lines().position(|l| l.contains(text)).unwrap()
    }

    #[test]
    fn panel_copies_paths_by_right_click_and_is_resized() {
        let home = Home::new();
        fs::create_dir(home.path("дело")).unwrap();
        home.write("дело/Dockerfile", "FROM alpine\n");
        home.write("дело/Jenkinsfile", "pipeline {}\n");
        home.write("дело/b.yaml", "key: 1\n");
        home.write("дело/z.md", "");
        let mut s = home.start(&[arg(&home.path("дело"))]);
        s.wait_for("ФАЙЛЫ");
        s.wait_for("Jenkinsfile");
        let row = row_of(&s, "b.yaml");
        s.send(&format!("\x1b[<2;5;{row}M\x1b[<2;5;{row}m"));
        s.wait_for("Копировать относительный путь");
        // Меню у указателя, а не посередине экрана.
        let item = row_of(&s, "Копировать абсолютный путь");
        assert_eq!(item, row + 2, "{}", s.screen());
        s.send(&format!("\x1b[<0;10;{item}M\x1b[<0;10;{item}m"));
        s.wait_gone("Копировать абсолютный путь");
        s.wait_for("Скопировано");
        // Файл от этого не открылся; путь вставляется в другой.
        assert!(!s.screen().contains("key: 1"));
        let row = row_of(&s, "z.md");
        s.send(&format!("\x1b[<0;5;{row}M\x1b[<0;5;{row}m"));
        s.wait_gone("ФАЙЛЫ");
        s.send(CTRL_V);
        s.send(CTRL_S);
        s.wait_file(&home.path("дело/z.md"), arg(&home.path("дело/b.yaml")));
        // Граница: тридцатая колонка, тянется до сорок первой.
        let border = |s: &Session, column: u16| {
            let seen = s.seen.lock().unwrap();
            let cell = seen.parser.screen().cell(10, column - 1);
            cell.is_some_and(|c| c.contents() == "│")
        };
        s.wait("граница на месте", |s| border(s, 30));
        s.send("\x1b[<0;30;11M\x1b[<32;41;11M\x1b[<0;41;11m");
        s.wait("граница сдвинулась", |s| {
            border(s, 41) && !border(s, 30)
        });
        s.wait("ширина записана", |_| {
            fs::read_to_string(home.path("config/vkcode/config.toml"))
                .is_ok_and(|t| t.contains("width = 41"))
        });
        s.quit();
    }

    #[test]
    fn inactive_tab_shows_the_new_text_at_once() {
        let home = Home::new();
        fs::create_dir(home.path("дело")).unwrap();
        home.write("дело/a.md", "первый\n");
        home.write("дело/b.md", "второй\n");
        let mut s = home.start(&[arg(&home.path("дело"))]);
        s.wait_for("ФАЙЛЫ");
        for (name, text) in [("a.md", "первый"), ("b.md", "второй")] {
            // На панели, а не в строке вкладок: она выше.
            s.wait_for(name);
            let row = 1 + s
                .screen()
                .lines()
                .position(|l| l.trim_start().starts_with(name))
                .unwrap();
            s.send(&format!("\x1b[<0;5;{row}M\x1b[<0;5;{row}m"));
            s.wait_for(text);
        }
        home.write("дело/a.md", "чужое\n");
        s.send("\x1b[5;5~");
        s.wait_for("чужое");
        thread::sleep(Duration::from_secs(3));
        assert!(!s.screen().contains("другой программой"), "{}", s.screen());
        s.quit();
    }

    #[test]
    fn changed_lines_and_tabs_survive_in_a_repository() {
        let home = Home::new();
        fs::create_dir(home.path("дело")).unwrap();
        home.write("дело/a.rs", "fn a() {\n    b();\n}\n\nfn c() {}\n");
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(home.path("дело"))
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .output();
            done.is_ok_and(|o| o.status.success())
        };
        if !git(&["init", "-q"]) {
            return;
        }
        assert!(git(&["add", "."]) && git(&["commit", "-qm", "1"]));
        home.write("дело/a.rs", "fn a() {\n    b2();\n}\nnew\n\nfn c() {}\n");
        let mut s = home.start(&[arg(&home.path("дело"))]);
        s.wait_for("ФАЙЛЫ");
        s.send("\x10");
        s.type_text("a.rs");
        s.wait_for("1 из 1");
        s.send(ENTER);
        s.wait_for("2▎    b2();");
        s.wait_for("4▎new");
        s.send("\x1bn");
        s.wait_for("Изменение 1 из 2");
        s.send("\x1bz");
        s.wait_for("2     b();");
        s.send(CTRL_Z);
        s.wait_for("2▎    b2();");
        s.send("\x1d");
        s.quit();
        // Следующий запуск в том же каталоге: вкладка и место на месте.
        let mut s = home.start(&[arg(&home.path("дело"))]);
        s.wait_for("4▎new");
        s.wait_for("ПРАВКА | 1:8");
        s.quit();
    }

    #[test]
    fn file_is_opened_by_name_and_project_is_searched() {
        let home = Home::new();
        fs::create_dir_all(home.path("дело/src")).unwrap();
        home.write("дело/.gitignore", "*.log\n");
        home.write("дело/a.log", "искомое\n");
        home.write("дело/src/main.rs", "fn main() {\n    // искомое\n}\n");
        home.write("дело/z.md", "текст\n");
        let mut s = home.start(&[arg(&home.path("дело"))]);
        s.wait_for("ФАЙЛЫ");
        s.send("\x10");
        s.wait_for("src/main.rs");
        assert!(!s.screen().contains("a.log"));
        s.type_text("ьфшт");
        s.wait_for("1 из 2");
        s.send(ENTER);
        s.wait_for("fn main()");
        s.send("\x0c");
        s.wait_for("Найти в проекте");
        s.type_text("искомое");
        s.send(ENTER);
        s.wait_for("main.rs:2: // искомое");
        s.wait_for("1 из 1");
        s.send(ENTER);
        s.wait_for("ПРАВКА | 2:15");
        // Закомментировать клавишей Ctrl+/, как её передаёт терминал.
        s.send("\x1f");
        s.wait_gone("// искомое");
        s.send("\x1bp");
        s.wait_for("Все команды");
        s.type_text("выход");
        s.send(ENTER);
        s.wait_for("несохранённые правки");
        s.send(DOWN);
        s.send(ENTER);
        assert_eq!(s.code(), 0);
    }

    #[test]
    fn file_is_reloaded_while_the_window_is_in_the_background() {
        let home = Home::new();
        let path = home.write("a.md", "первое\n");
        let mut s = home.open(&[arg(&path)]);
        s.send("\x1b[O");
        fs::write(&path, "чужое второе\n").unwrap();
        s.wait_for("чужое второе");
        s.wait_for("перечитан");
        s.send("\x1b[I");
        s.type_text("моё ");
        s.send("\x1b[O");
        fs::write(&path, "чужое третье\n").unwrap();
        // Свои правки: вопрос только по возвращении в окно.
        thread::sleep(Duration::from_secs(3));
        assert!(!s.screen().contains("есть и ваши правки"));
        assert!(s.screen().contains("моё чужое второе"));
        s.send("\x1b[I");
        s.wait_for("есть и ваши правки");
        s.send(DOWN);
        s.send(ENTER);
        s.wait_for("чужое третье");
        s.quit();
        assert_eq!(home.read("a.md"), "чужое третье\n");
    }

    #[test]
    fn wheel_reaches_programs_in_the_console() {
        let mut home = Home::new();
        home.env.push(("SHELL", "/bin/sh"));
        let trace = home.path("trace.log");
        let value: &'static str = Box::leak(trace.to_str().unwrap().to_owned().into_boxed_str());
        home.env.push(("VKCODE_TRACE", value));
        let path = home.write("a.md", "строка\n");
        let mut s = home.open(&[arg(&path)]);
        s.wait_for("строка");
        s.send("\x1b[18;5~");
        s.wait_for("/bin/sh | Ctrl+F7");
        // Программа включает мышь; терминал показывает пришедшее (^[ вместо ESC).
        s.type_text("printf '\\033[?1000h\\033[?1006h'; cat\r");
        thread::sleep(Duration::from_millis(500));
        // Колесо вверх над правой половиной экрана 100×24.
        s.send("\x1b[<64;80;10M");
        s.wait_for("^[[<64;");
        // Журнал: колесо пришло событием мыши и ушло программе.
        let trace = fs::read_to_string(&trace).unwrap();
        assert!(
            trace.contains("event Mouse(MouseEvent { kind: ScrollUp"),
            "{trace}"
        );
        assert!(
            trace.contains("wheel up=true alternate=false mouse=PressRelease/Sgr"),
            "{trace}"
        );
        assert!(trace.contains(r#"console <- "\u{1b}[<64;"#), "{trace}");
        assert!(trace.contains("console mode ?1000h"), "{trace}");
        assert!(trace.contains("console mode ?1006h"), "{trace}");
        // Ctrl+F7 к документу, оттуда выход.
        s.send("\x1b[18;5~");
        s.wait_for("ПРАВКА");
        s.quit();
    }

    #[test]
    fn side_console_takes_the_right_half() {
        let mut home = Home::new();
        home.env.push(("SHELL", "/bin/sh"));
        let path = home.write("a.md", "строка\n");
        let mut s = home.open(&[arg(&path)]);
        s.wait_for("строка");
        // Ctrl+F7 в xterm.
        s.send("\x1b[18;5~");
        s.wait_for("/bin/sh | Ctrl+F7: к документу");
        assert!(!s.screen().contains("Консоль справа"));
        // В выводе то, чего нет в самой команде.
        s.type_text("echo ab$((40+2))");
        s.send(ENTER);
        s.wait_for("ab42");
        let screen = s.screen();
        let rows: Vec<&str> = screen.lines().collect();
        // Документ слева, граница посередине, справа название и консоль.
        assert!(rows[1].starts_with("1 строка"), "{screen}");
        let divider = rows[3].chars().position(|c| c == '│').expect("divider");
        assert!((48..=52).contains(&divider), "{screen}");
        let title = rows[1]
            .find("/bin/sh")
            .map(|b| rows[1][..b].chars().count())
            .unwrap();
        assert!(title > divider, "{screen}");
        // F7 открывает нижнюю консоль слева под документом.
        s.send("\x1b[18~");
        s.wait_for("Консоль: ");
        let screen = s.screen();
        let bottom = screen.lines().find(|l| l.contains("Консоль: ")).unwrap();
        assert!(bottom.starts_with("─"), "{screen}");
        assert!(bottom.contains('│'), "the side console stays: {screen}");
        // Пока ввод в консоли, изменённый файл загружается сам.
        fs::write(&path, "чужая\n").unwrap();
        s.wait_for("чужая");
        s.wait_for("и перечитан");
        assert!(!s.screen().contains("Оставить"), "{}", s.screen());
        fs::write(&path, "строка\n").unwrap();
        s.wait_for("1 строка");
        // Ctrl+F7 к правой, ещё раз к документу.
        s.send("\x1b[18;5~");
        s.send("\x1b[18;5~");
        s.wait_for("ПРАВКА");
        s.type_text("x");
        s.wait_for("xстрока");
        s.send(CTRL_S);
        s.wait_file(&path, "xстрока\n");
        s.quit();
    }

    #[test]
    fn console_runs_commands_beside_the_document() {
        let mut home = Home::new();
        home.env.push(("SHELL", "/bin/sh"));
        let path = home.write("a.md", "документ\n");
        let mut s = home.open(&[arg(&path)]);
        s.send(F7);
        s.wait_for("Консоль: /bin/sh");
        s.type_text("echo консоль-$((2+3))\r");
        s.wait_for("консоль-5");
        // Документ виден над консолью и не изменился.
        assert!(s.screen().contains("1 документ"));
        s.send(F7);
        s.wait_for("F7: в консоль");
        s.type_text("x");
        s.wait_for("1 xдокумент");
        s.send(F7);
        s.type_text("exit\r");
        s.wait_for("Консоль закрыта");
        s.wait_gone("консоль-5");
        s.send(CTRL_S);
        s.wait_file(&path, "xдокумент\n");
        s.quit();
    }

    #[test]
    fn terminal_is_restored_on_exit() {
        let home = Home::on(Terminal::Kitty);
        let path = home.write("a.md", "текст\n");
        let mut s = home.open(&[arg(&path)]);
        for on in ["\x1b[?1049h", "\x1b[?2004h", "\x1b[?1004h", "\x1b[>1u"] {
            assert!(s.contains(0, on), "{on:?}");
        }
        s.quit();
        for off in [
            "\x1b[?1049l",
            "\x1b[?2004l",
            "\x1b[?1004l",
            "\x1b[<1u",
            "\x1b[?25h",
        ] {
            s.wait(off, |s| s.contains(0, off));
        }
        let echo = s.master.as_ref().unwrap().get_termios().unwrap();
        assert!(format!("{:?}", echo.local_flags).contains("ECHO"));
    }

    #[test]
    fn signals_keep_unsaved_text() {
        for name in ["-TERM", "-HUP", "-INT"] {
            let home = Home::new();
            let path = home.write("a.md", "старое\n");
            let mut s = home.open(&[arg(&path)]);
            s.type_text("x");
            s.wait_for("xстарое");
            signal(&s, name);
            s.code();
            drop(s);
            let mut s = home.start(&[arg(&path)]);
            s.wait_for("Найдены несохранённые правки");
            s.send(ENTER);
            s.wait_for("xстарое");
            s.send(CTRL_S);
            s.wait_file(&path, "xстарое\n");
            s.quit();
        }
    }

    /// Терминал исчез вместе с окном: программа не должна зависнуть.
    #[test]
    fn closed_terminal_keeps_unsaved_text() {
        let home = Home::new();
        let path = home.write("a.md", "старое\n");
        let mut s = home.open(&[arg(&path)]);
        s.type_text("x");
        s.wait_for("xстарое");
        // Читающий поток держит терминал открытым, пока не прочтёт что-нибудь.
        s.detach.store(true, Ordering::SeqCst);
        s.send("y");
        s.thread.take().unwrap().join().unwrap();
        s.writer = None;
        s.master = None;
        s.code();
        drop(s);
        let mut s = home.start(&[arg(&path)]);
        s.wait_for("Найдены несохранённые правки");
        s.send(ENTER);
        // Прежний текст виден и под вопросом, ждать надо восстановленный.
        s.wait_for("xyстарое");
        s.send(CTRL_S);
        s.wait("сохранение", |_| {
            home.read("a.md").starts_with("xy")
        });
        s.quit();
    }

    #[test]
    fn silent_terminal_loses_no_keys() {
        let home = Home::on(Terminal::Silent);
        let path = home.path("a.md");
        let mut s = home.open(&[arg(&path)]);
        s.type_text("привет");
        s.send(CTRL_S);
        s.wait_file(&path, "привет");
        s.quit();
    }

    #[test]
    fn key_log_does_not_contain_pasted_text() {
        let home = Home::new();
        let mut s = home.start(&["--keys"]);
        s.wait_for("Проверка клавиш");
        s.send(CTRL_S);
        s.send("\x1b[200~секрет\x1b[201~");
        s.wait_for("вставка, символов 6");
        s.send(ESC);
        s.send(ESC);
        assert_eq!(s.code(), 0);
        s.wait("журнал", |s| s.contains(0, "Ctrl+S -> Сохранить"));
        assert!(!s.contains(0, "секрет"));
    }

    #[test]
    fn files_stay_private_and_links_stay_links() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let home = Home::new();
        let real = home.write("real.md", "тайна\n");
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        symlink("real.md", home.path("a.md")).unwrap();
        let path = home.path("a.md");
        let mut s = home.open(&[arg(&path)]);
        s.type_text("x");
        s.send(CTRL_S);
        s.wait_file(&real, "xтайна\n");
        assert_eq!(home.backups(), ["тайна\n".as_bytes()]);
        let backups = fs::metadata(home.path("state/vkcode/backups")).unwrap();
        assert_eq!(backups.mode() & 0o777, 0o700);
        s.quit();
        assert!(fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(fs::metadata(&real).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn web_link_goes_to_the_system_without_a_shell() {
        use std::os::unix::fs::PermissionsExt;
        let mut home = Home::new();
        let bin = home.path("bin");
        fs::create_dir(&bin).unwrap();
        // Программа открывает адреса через `open` в macOS и `xdg-open` в Linux.
        let opener = bin.join(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        });
        let log = home.path("opened");
        fs::write(&opener, "#!/bin/sh\nprintf '%s' \"$1\" > \"$OPENED_LOG\"\n").unwrap();
        fs::set_permissions(&opener, fs::Permissions::from_mode(0o755)).unwrap();
        let search = format!("{}:/usr/bin:/bin", bin.display());
        home.env.push(("PATH", Box::leak(search.into_boxed_str())));
        home.env.push((
            "OPENED_LOG",
            Box::leak(arg(&log).to_owned().into_boxed_str()),
        ));
        let path = home.write("a.md", "[a](https://example.com/?a=1&b=$(id))\n");
        let mut s = home.open(&["--view", arg(&path)]);
        s.send(TAB);
        s.wait_for("Enter: https://example.com");
        s.send(ENTER);
        s.wait_file(&log, "https://example.com/?a=1&b=$(id)");
        s.quit();
    }

    // --- Картинки ---

    const PICTURE: &str =
        "# Картинка\n\n![Подпись](a.png)\n\n![сеть](https://example.com/x.png)\n\n";

    fn with_picture(home: &Home) -> PathBuf {
        image::DynamicImage::new_rgb8(200, 120)
            .save(home.path("a.png"))
            .unwrap();
        home.write("a.md", format!("{PICTURE}{}", "строка\n\n".repeat(60)))
    }

    #[test]
    fn kitty_picture_is_sent_once() {
        let home = Home::on(Terminal::Kitty);
        let path = with_picture(&home);
        let mut s = home.open(&["--view", arg(&path)]);
        s.wait("картинка", |s| {
            s.contains(0, "U=1") && s.contains(0, "\u{10eeee}")
        });
        s.wait_for("▣ сеть (https://example.com/x.png)");
        let sent = |s: &Session| s.raw().windows(3).filter(|w| *w == b"a=T").count();
        let before = sent(&s);
        s.send("\x1b[6~");
        s.send("\x1b[5~");
        s.wait_for("Подпись");
        assert_eq!(sent(&s), before);
        s.quit();
    }

    #[test]
    fn sixel_picture_leaves_no_traces() {
        let home = Home::on(Terminal::Sixel);
        let path = with_picture(&home);
        let mut s = home.open(&["--view", arg(&path)]);
        s.wait("картинка", |s| s.contains(0, "\x1bP"));
        let from = s.raw_len();
        s.send(DOWN);
        s.wait("перерисовка", |s| {
            s.contains(from, "\x1b[2J") && s.contains(from, "\x1bP")
        });
        let from = s.raw_len();
        s.send(F1);
        s.wait("очистка под справкой", |s| {
            s.contains(from, "\x1b[2J")
        });
        s.send(ESC);
        assert!(
            !s.contains(0, "\x1b[6n"),
            "cursor queries would block input"
        );
        s.quit();
    }

    #[test]
    fn pictures_are_text_without_graphics() {
        let home = Home::new();
        let path = with_picture(&home);
        let mut s = home.open(&["--view", arg(&path)]);
        s.wait_for("▣ Подпись (a.png)");
        assert!(!s.contains(0, "\x1bP") && !s.contains(0, "\u{10eeee}"));
        s.quit();

        let mut home = Home::on(Terminal::Kitty);
        home.env.push(("TMUX", "x"));
        let path = with_picture(&home);
        let mut s = home.open(&["--view", arg(&path)]);
        s.wait_for("▣ Подпись (a.png)");
        assert!(!s.contains(0, "a=q"), "tmux is not asked");
        s.quit();
    }
}

const PANIC_RESULT: &str = "VKCODE_TEST_PANIC_RESULT";

/// Не самостоятельная проверка: её запускает в псевдотерминале следующая.
#[cfg(unix)]
#[test]
#[ignore = "runs inside a pseudoterminal"]
fn panic_in_another_thread_child() {
    use ratatui::crossterm::terminal::is_raw_mode_enabled;

    let Some(result) = std::env::var_os(PANIC_RESULT) else {
        return;
    };
    let mut terminal = vkcode::term::Terminal::enter(false).unwrap();
    terminal.draw(|_| {}).unwrap();
    assert!(thread::spawn(|| panic!("broken picture")).join().is_err());
    let raw = is_raw_mode_enabled().unwrap();
    terminal.draw(|_| {}).unwrap();
    print!("[after panic]");
    std::io::stdout().flush().unwrap();
    drop(terminal);
    fs::write(result, format!("{raw} {}", is_raw_mode_enabled().unwrap())).unwrap();
}

#[cfg(unix)]
#[test]
fn panic_in_another_thread_leaves_the_screen_alone() {
    let home = Home::new();
    let result = home.path("result");
    let mut command = CommandBuilder::new(std::env::current_exe().unwrap());
    command.args([
        "--exact",
        "panic_in_another_thread_child",
        "--ignored",
        "--nocapture",
    ]);
    command.env(PANIC_RESULT, &result);
    let mut session = home.spawn(command);
    assert_eq!(session.code(), 0);
    session.wait_file(&result, "true false");
    session.wait("сообщение о панике", |s| {
        s.contains(0, "broken picture")
    });
    let raw = session.raw();
    let find = |what: &[u8]| raw.windows(what.len()).position(|w| w == what).unwrap();
    let (marker, leave) = (find(b"[after panic]"), find(b"\x1b[?1049l"));
    let message = find(b"broken picture");
    assert!(marker < leave, "the screen was left because of the panic");
    assert!(leave < message, "the message came over the screen");
}
