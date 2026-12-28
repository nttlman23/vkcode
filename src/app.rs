//! Состояние программы и реакция на ввод. Отрисовки и терминала здесь нет.

pub mod browse;
mod find;
mod lines;
mod markup;
mod navigate;
mod pick;
mod preferences;
mod protect;
pub mod shell;
pub mod tabs;
pub mod tour;

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::browse::Browser;
use crate::buffer::{Buffer, Eol};
use crate::clipboard::Clipboard;
use crate::code::{self, SourceColors};
use crate::command::{Command, Mode};
use crate::config::{Config, Warning};
use crate::dialog::{Action, Ask, Dialog, Field, Location, Menu, Outcome, SaveJob, Then};
use crate::encoding::{self, Enc, Format, Unencodable};
use crate::file::{self, Disk, ReadError};
use crate::files;
use crate::graphics::{Graphics, Wanted};
use crate::i18n::Lang;
use crate::input::Input;
use crate::key::{Chord, Key};
use crate::keymap::Keymap;
use crate::links::Opener;
use crate::mdline::States;
use crate::pane::{Pane, Shown};
use crate::recovery::{self, Orphan, Recovery};
use crate::search::{Query, Search};
use crate::session;
use crate::settings::Values;
use crate::style::Theme;
use crate::view::{Place, Viewport};

const WHEEL_LINES: isize = 3;
/// Время на подсветку кода за одну отрисовку.
const HIGHLIGHT_BUDGET: Duration = Duration::from_millis(15);

/// Прямоугольник текста на экране, без номеров строк.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextArea {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

pub struct Options {
    pub path: Option<PathBuf>,
    /// Каталог для панели файлов.
    pub dir: Option<PathBuf>,
    pub mode: Mode,
    pub lang: Lang,
    pub encoding: Option<Enc>,
    /// Номер строки с единицы.
    pub line: Option<usize>,
    pub config: Config,
    /// Куда записывать настройки.
    pub config_path: Option<PathBuf>,
    pub warnings: Vec<Warning>,
    /// Где хранить копии для восстановления. `None`: не хранить.
    pub state_dir: Option<PathBuf>,
}

pub struct App {
    /// Номер файла: у двух видов одного файла он общий.
    file_id: u64,
    pub path: Option<PathBuf>,
    pub buffer: Buffer,
    pub view: Viewport,
    pub pane: Pane,
    /// Состояния строк для подсветки разметки.
    pub states: States,
    /// Подсветка файла исходного текста вместо разметки.
    pub colors: SourceColors,
    /// Видимые строки исходного текста ещё не подсвечены.
    colors_unfinished: bool,
    pub mode: Mode,
    pub lang: Lang,
    pub theme: Theme,
    pub keymap: Keymap,
    pub message: Option<String>,
    pub dialog: Option<Dialog>,
    pub help: bool,
    /// Первая показанная строка справки и сколько их не поместилось.
    pub help_top: usize,
    help_hidden: usize,
    /// Знакомство с программой, пока оно идёт.
    pub guide: Option<crate::guide::Guide>,
    pub should_quit: bool,
    /// Кодировка для следующей записи.
    pub format: Format,
    /// Кодировка файла на диске.
    saved_format: Format,
    /// Отступ из `.editorconfig`.
    indent_rules: crate::indent::Rules,
    /// Отличия от последнего коммита git.
    pub changes: crate::changes::Changes,
    /// Кодировка, заданная пользователем: с ней файл и перечитывается.
    forced: Option<Enc>,
    /// Файл прочитан с потерями, запись в него требует подтверждения.
    lossy: bool,
    /// Файл, каким программа видела его последний раз. `None`: его не было.
    disk: Option<Disk>,
    /// На диске не то, от чего идут правки.
    disk_differs: bool,
    next_check: Instant,
    state_dir: Option<PathBuf>,
    recovery: Option<Recovery>,
    recovery_failed: bool,
    orphan: Option<Orphan>,
    /// О найденных правках спросить, когда документ будет в фокусе.
    ask_later: bool,
    backup: bool,
    backed_up: HashSet<PathBuf>,
    /// Резервные копии этого сеанса и сумма записанного: при штатном выходе
    /// удаляются, если их никто не поменял.
    backups: Vec<(PathBuf, [u8; 32])>,
    autosave: Option<Duration>,
    autosave_state: Option<protect::Autosave>,
    preview_width: usize,
    pub wanted_images: Wanted,
    clipboard: Box<dyn Clipboard>,
    opener: Box<dyn Opener>,
    /// Поиск, совпадения которого подсвечены.
    pub search: Option<Search>,
    query: Query,
    replace_with: String,
    /// Пустое совпадение, на котором стоит курсор.
    last_empty_hit: Option<usize>,
    /// Окно терминала в фокусе. Терминал, который о фокусе не сообщает, всегда
    /// считается в фокусе.
    in_focus: bool,
    /// Откуда приходили по ссылкам.
    history: Vec<Location>,
    area: TextArea,
    /// Колонка, к которой стремится курсор при движении вверх и вниз.
    goal: Option<usize>,
    /// Показать курсор при следующей отрисовке.
    follow: bool,
    dragging: bool,
    /// Настройки, которые меняются в диалоге.
    pub values: Values,
    themes: Vec<(String, Theme)>,
    pub config_path: Option<PathBuf>,
    pub browser: Option<Browser>,
    /// Колонка экрана, с которой начинается просмотр.
    origin: u16,
    /// Текст закрыт панелью.
    covered: bool,
    /// Полоса прокрутки просмотра на экране.
    bar: Option<TextArea>,
    /// Ползунок тянут мышью.
    bar_drag: bool,
    /// Где нажали мышь в просмотре: щелчок или начало выделения.
    view_press: Option<(u16, u16)>,
    /// Консоли внизу и справа, по порядку [`shell::Place`].
    terms: [shell::Term; 2],
    /// В какую консоль идёт ввод.
    term_focus: Option<shell::Place>,
    waker: Option<shell::Waker>,
    /// Обход файлов проекта для окна выбора.
    job: Option<crate::project::Job>,
    last_find: Option<pick::LastFind>,
    /// Где хранятся вкладки каталога, с которым запущена программа.
    session: Option<PathBuf>,
    /// Вкладки не в фокусе и половины поля.
    tabs: tabs::Tabs,
    /// Пункты меню на экране и номер первого из них.
    menu_rows: Option<(TextArea, usize)>,
}

struct Loaded {
    text: String,
    format: Format,
    lossy: bool,
    large: bool,
    disk: Option<Disk>,
}

fn load(path: &Path, forced: Option<Enc>, lang: Lang) -> io::Result<Loaded> {
    let s = lang.strings();
    let fail = |reason: String| io::Error::other(format!("{}: {reason}", path.display()));
    match file::read_with_meta(path) {
        Ok(Some((bytes, meta))) => {
            let decoded = encoding::decode(&bytes, forced);
            Ok(Loaded {
                text: decoded.text,
                format: decoded.format,
                lossy: decoded.lossy,
                large: bytes.len() > file::LARGE,
                disk: Some(Disk::of(&meta, &bytes)),
            })
        }
        Ok(None) => Ok(Loaded {
            text: String::new(),
            format: forced.map_or(Format::UTF8, Format::of),
            lossy: false,
            large: false,
            disk: None,
        }),
        Err(ReadError::Directory) => Err(fail(s.is_directory.into())),
        Err(ReadError::NotRegular) => Err(fail(s.not_regular.into())),
        Err(ReadError::Io(e)) => Err(fail(e.to_string())),
    }
}

impl App {
    pub fn open(
        options: Options,
        clipboard: Box<dyn Clipboard>,
        opener: Box<dyn Opener>,
    ) -> io::Result<Self> {
        let lang = options.lang;
        let loaded = match &options.path {
            Some(path) => load(path, options.encoding, lang)?,
            None => Loaded {
                text: String::new(),
                format: options.encoding.map_or(Format::UTF8, Format::of),
                lossy: false,
                large: false,
                disk: None,
            },
        };
        let config = options.config;
        let values = Values::of(&config);
        let path = options.path;
        let state_dir = options.state_dir;
        let recovery = state_dir
            .clone()
            .map(|dir| Recovery::new(dir, path.as_deref()));
        let mut app = Self {
            file_id: tabs::next_file_id(),
            path,
            buffer: Buffer::new(""),
            view: Viewport::new(config.editor),
            pane: Pane::default(),
            states: States::default(),
            colors: SourceColors::default(),
            colors_unfinished: false,
            mode: options.mode,
            lang,
            theme: config.theme,
            keymap: config.keymap,
            message: None,
            dialog: None,
            help: false,
            help_top: 0,
            help_hidden: 0,
            guide: None,
            should_quit: false,
            format: Format::UTF8,
            saved_format: Format::UTF8,
            indent_rules: crate::indent::Rules::default(),
            changes: crate::changes::Changes::default(),
            forced: options.encoding,
            lossy: false,
            disk: None,
            disk_differs: false,
            next_check: Instant::now(),
            state_dir,
            recovery,
            recovery_failed: false,
            orphan: None,
            ask_later: false,
            backup: config.backup,
            backed_up: HashSet::new(),
            backups: Vec::new(),
            autosave: config.autosave,
            autosave_state: None,
            preview_width: config.preview_width,
            wanted_images: config.images,
            clipboard,
            opener,
            search: None,
            query: Query::default(),
            replace_with: String::new(),
            last_empty_hit: None,
            in_focus: true,
            history: Vec::new(),
            area: TextArea::default(),
            goal: None,
            follow: true,
            dragging: false,
            values,
            themes: config.themes,
            config_path: options.config_path,
            browser: None,
            origin: 0,
            covered: false,
            bar: None,
            bar_drag: false,
            view_press: None,
            terms: Default::default(),
            term_focus: None,
            waker: None,
            job: None,
            last_find: None,
            session: None,
            tabs: tabs::Tabs::default(),
            menu_rows: None,
        };
        app.pane.reset(app.path.clone());
        app.set_content(loaded);
        app.settle_mode();
        if let Some(line) = options.line {
            app.goto_line(line);
        }
        if app.mode == Mode::View {
            app.enter_view();
        }
        if let Some(first) = options.warnings.first() {
            let more = options.warnings.len() - 1;
            app.message = Some(lang.config_warning(first, more));
        }
        if let Some(dir) = &options.dir {
            app.browse(dir);
        }
        app.offer_recovery();
        if let Some(dir) = &app.state_dir {
            recovery::clean(dir);
        }
        if let Some(dir) = app.backup_dir() {
            crate::backup::clean(&dir, std::time::SystemTime::now());
        }
        if let (Some(root), Some(state)) = (&options.dir, &app.state_dir) {
            let dir = state.with_file_name("sessions");
            app.session = Some(session::file(&dir, root));
            app.restore_session();
        }
        Ok(app)
    }

    fn set_content(&mut self, loaded: Loaded) {
        self.buffer = Buffer::new(&loaded.text);
        self.goal = None;
        self.follow = true;
        self.view.clamp(&self.buffer);
        self.accept_file(&loaded);
    }

    /// Запоминает, каким прочитан файл.
    fn accept_file(&mut self, loaded: &Loaded) {
        let s = self.lang.strings();
        self.format = loaded.format;
        self.saved_format = loaded.format;
        self.lossy = loaded.lossy;
        self.disk = loaded.disk;
        self.disk_differs = false;
        self.read_indent_rules();
        if loaded.lossy {
            self.message = Some(s.lossy_warning.into());
        } else if loaded.large {
            self.message = Some(s.large_warning.into());
        }
    }

    pub fn is_modified(&self) -> bool {
        self.buffer.is_modified() || self.format != self.saved_format || self.disk_differs
    }

    /// Строка и колонка курсора с единицы.
    pub fn cursor_line_column(&self) -> (usize, usize) {
        let cursor = self.buffer.cursor();
        let line = self.buffer.line_of(cursor);
        (line + 1, cursor - self.buffer.line_start(line) + 1)
    }

    /// Почему просмотр ещё не показан.
    pub fn preview_note(&self) -> &'static str {
        let s = self.lang.strings();
        if self.pane.is_failed() {
            s.preview_failed
        } else {
            s.preparing
        }
    }

    /// Вызывается перед отрисовкой: область текста и положение курсора в ней.
    pub fn prepare(&mut self, area: TextArea) {
        self.area = area;
        let (width, height) = (area.width as usize, area.height as usize);
        self.changes.update(&self.buffer, self.saved_format.enc);
        self.take_changes();
        self.view.resize(&self.buffer, width, height);
        if self.follow && self.mode == Mode::Edit {
            self.view.reveal(&self.buffer, self.buffer.cursor());
        } else {
            self.view.clamp(&self.buffer);
        }
        self.colors.set_language(self.language());
        // Строк на экране не больше, чем его высота.
        let last = (self.view.top.line + height).min(self.buffer.line_count().saturating_sub(1));
        let buffer = &self.buffer;
        let deadline = Instant::now() + HIGHLIGHT_BUDGET;
        self.colors_unfinished = !self.colors.prepare(last, |n| buffer.line(n), deadline);
    }

    /// Учитывает правку текста в подсветке.
    pub(crate) fn take_changes(&mut self) {
        if let Some(line) = self.buffer.take_changed_line() {
            self.states.invalidate(line);
            self.colors.invalidate(line);
        }
    }

    /// Язык файла исходного текста, если это он.
    pub fn language(&self) -> Option<&'static str> {
        let path = self.path.as_deref()?;
        code::language(path, || first_line(&self.buffer))
    }

    /// Есть ли для документа просмотр. Безымянный документ считается Markdown.
    pub fn has_preview(&self) -> bool {
        let path = self.path.as_deref();
        path.is_none_or(|p| files::has_preview(p, &first_line(&self.buffer)))
    }

    /// Возвращает к правке документ, у которого просмотра нет: режим мог
    /// достаться от другой вкладки или прежнего имени файла.
    pub fn settle_mode(&mut self) {
        if self.mode == Mode::View && !self.has_preview() {
            self.mode = Mode::Edit;
            self.leave_view();
        }
    }

    /// Вызывается перед отрисовкой просмотра.
    pub fn prepare_preview(&mut self, width: usize, height: usize) {
        let width = match self.preview_width {
            0 => width,
            limit => width.min(limit),
        };
        let tab = self.view.settings.tab_width;
        self.pane.prepare(&self.buffer, width, height, tab);
        self.pane.set_search(self.search.as_ref());
        self.pane.highlight(Instant::now() + HIGHLIGHT_BUDGET);
        self.pane.load_images();
    }

    pub fn set_graphics(&mut self, graphics: Option<Graphics>) {
        self.pane.set_graphics(graphics);
    }

    /// Картинки, которые будут на экране. Под окнами они не рисуются.
    pub fn images_on_screen(&self) -> Vec<Shown> {
        let window = matches!(
            self.dialog,
            Some(Dialog::Menu(_) | Dialog::Settings(_) | Dialog::Pick(_))
        );
        let covered = self.help || window || self.covered;
        if self.mode != Mode::View || covered || self.pane.graphics().is_none() {
            return Vec::new();
        }
        let mut shown = self.pane.shown_images();
        shown.retain(|s| self.pane.picture(s.image).is_some());
        shown
    }

    pub fn set_bar(&mut self, bar: Option<TextArea>) {
        self.bar = bar;
    }

    /// Нажатие на полосе прокрутки или протягивание после него. `true`: оно её.
    fn press_bar(&mut self, mouse: MouseEvent) -> bool {
        let pressed = matches!(mouse.kind, MouseEventKind::Down(_));
        let Some(bar) = self.bar.filter(|_| self.mode == Mode::View) else {
            return false;
        };
        let rows = bar.y..bar.y + bar.height;
        let on_bar = mouse.column == bar.x && rows.contains(&mouse.row);
        if !self.bar_drag && !(pressed && on_bar && self.dialog.is_none() && !self.help) {
            return false;
        }
        self.bar_drag = true;
        let row = mouse.row.saturating_sub(bar.y);
        self.pane.scroll_to_bar(row as usize, bar.height as usize);
        true
    }

    /// Колонка экрана, с которой начинается просмотр.
    pub fn origin(&self) -> u16 {
        self.origin
    }

    /// Нужна отрисовка, даже если пользователь ничего не нажимает.
    pub fn is_busy(&self) -> bool {
        self.own_busy() || self.other_busy()
    }

    /// Документ в полях ещё не дорисован.
    pub fn own_busy(&self) -> bool {
        match self.mode {
            Mode::View => self.pane.is_busy(),
            Mode::Edit => self.colors_unfinished,
        }
    }

    pub fn set_origin(&mut self, origin: u16) {
        self.origin = origin;
    }

    // --- Ввод ---

    pub fn handle(&mut self, input: Input) {
        match input {
            Input::Key(chord) => self.key(chord),
            Input::Paste { text, continued } => self.pasted(&text, continued),
            Input::Mouse(mouse) => self.mouse(mouse),
            Input::Resize => {}
            Input::Focus(focus) => self.focus_changed(focus),
        }
        self.watch_guide();
    }

    fn pasted(&mut self, text: &str, continued: bool) {
        self.help = false;
        if self.console_focused() && self.dialog.is_none() {
            return self.console_paste(text);
        }
        let in_files = self.files_focused();
        match &mut self.dialog {
            Some(Dialog::Field(field)) => field.insert(text),
            Some(Dialog::Pick(picker)) => picker.insert(text),
            Some(Dialog::Menu(_) | Dialog::Replace(_) | Dialog::Settings(_)) => {}
            None if in_files => {}
            None if self.mode == Mode::Edit => {
                self.message = None;
                self.buffer.paste(text, continued);
                self.edited();
            }
            None => {}
        }
    }

    fn key(&mut self, chord: Chord) {
        self.message = None;
        if let Some(Dialog::Replace(_)) = &self.dialog {
            return self.replace_key(chord);
        }
        if let Some(Dialog::Settings(_)) = &self.dialog {
            return self.settings_key(chord);
        }
        if let Some(Dialog::Pick(_)) = &self.dialog {
            return self.picker_key(chord);
        }
        if self.find_option(chord) {
            return;
        }
        if let Some(dialog) = &mut self.dialog {
            let outcome = dialog.key(chord);
            return self.dialog_outcome(outcome);
        }
        if self.guide_key(chord) {
            return;
        }
        let command = self.keymap.lookup(self.mode, chord);
        if let Some(place) = self.console_focus() {
            return self.console_key(place, chord, command);
        }
        if self.help && self.help_key(chord) {
            return;
        }
        if self.help && command != Some(Command::Quit) {
            self.help = false;
            return;
        }
        if self.files_focused() {
            return self.files_key(chord, command);
        }
        match (command, self.mode) {
            (Some(command), _) => self.run(command),
            (None, Mode::Edit) => self.edit_key(chord),
            (None, Mode::View) => self.view_key(chord),
        }
    }

    /// Прокрутка справки, которая не поместилась. `true`: клавиша для неё.
    fn help_key(&mut self, chord: Chord) -> bool {
        let delta = match chord.key {
            Key::Up => -1,
            Key::Down => 1,
            Key::PageUp => -self.page(),
            Key::PageDown => self.page(),
            _ => return false,
        };
        self.scroll_help(delta)
    }

    fn scroll_help(&mut self, delta: isize) -> bool {
        let top = self.help_top.saturating_add_signed(delta);
        self.help_top = top.min(self.help_hidden);
        self.help_hidden > 0
    }

    /// Вызывается при отрисовке: сколько строк справки не поместилось.
    pub fn set_help_hidden(&mut self, hidden: usize) {
        self.help_hidden = hidden;
        self.help_top = self.help_top.min(hidden);
    }

    fn view_key(&mut self, chord: Chord) {
        let page = self.page();
        match chord.key {
            Key::Up => self.pane.scroll(-1),
            Key::Down => self.pane.scroll(1),
            Key::PageUp => self.pane.scroll(-page),
            Key::PageDown => self.pane.scroll(page),
            Key::Home => self.pane.scroll_to_start(),
            Key::End => self.pane.scroll_to_end(),
            Key::Esc => {
                self.pane.clear_selection();
                self.pane.clear_pick();
                self.search = None;
            }
            _ => {}
        }
    }

    fn edit_key(&mut self, chord: Chord) {
        let mods = chord.mods;
        if mods.alt {
            return;
        }
        let (select, ctrl) = (mods.shift, mods.ctrl);
        let cursor = self.buffer.cursor();
        match chord.key {
            Key::Char(c) if mods.is_none() => {
                self.buffer.type_text(c.encode_utf8(&mut [0; 4]));
                self.edited();
            }
            Key::Enter => {
                self.enter();
                self.edited();
            }
            Key::Tab if !ctrl => {
                self.tab(mods.shift);
                self.edited();
            }
            Key::Backspace => {
                if ctrl {
                    self.buffer.delete_word_back();
                } else {
                    self.buffer.backspace();
                }
                self.edited();
            }
            Key::Delete => {
                if ctrl {
                    self.buffer.delete_word();
                } else {
                    self.buffer.delete();
                }
                self.edited();
            }
            Key::Left => {
                let to = match self.buffer.selection() {
                    Some(range) if !select && !ctrl => range.start,
                    _ if ctrl => self.buffer.prev_word(cursor),
                    _ => self.buffer.prev_grapheme(cursor),
                };
                self.move_to(to, select);
            }
            Key::Right => {
                let to = match self.buffer.selection() {
                    Some(range) if !select && !ctrl => range.end,
                    _ if ctrl => self.buffer.next_word(cursor),
                    _ => self.buffer.next_grapheme(cursor),
                };
                self.move_to(to, select);
            }
            Key::Up => self.move_rows(-1, select),
            Key::Down => self.move_rows(1, select),
            Key::PageUp => self.move_page(-self.page(), select),
            Key::PageDown => self.move_page(self.page(), select),
            Key::Home if ctrl => self.move_to(0, select),
            Key::End if ctrl => self.move_to(self.buffer.len(), select),
            Key::Home => {
                let to = self.row_start(cursor);
                self.move_to(to, select);
            }
            Key::End => {
                let to = self.row_end(cursor);
                self.move_to(to, select);
            }
            Key::Esc => {
                self.buffer.clear_selection();
                self.search = None;
            }
            _ => {}
        }
    }

    fn mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            _ if self.menu_mouse(mouse) => {}
            _ if self.guide_mouse(mouse) => {}
            _ if self.files_border_mouse(mouse) => {}
            _ if self.console_mouse(mouse) => {}
            _ if self.tabs_mouse(mouse) => {}
            MouseEventKind::ScrollUp => self.wheel(mouse, -WHEEL_LINES),
            MouseEventKind::ScrollDown => self.wheel(mouse, WHEEL_LINES),
            MouseEventKind::Down(MouseButton::Left) if self.press_files(mouse) => {}
            MouseEventKind::Down(MouseButton::Right) => self.files_menu(mouse.column, mouse.row),
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Drag(MouseButton::Left)
                if self.press_bar(mouse) => {}
            MouseEventKind::Down(MouseButton::Left) if self.mode == Mode::View => {
                let y = mouse.row.checked_sub(self.area.y);
                if let Some(y) = y.filter(|y| *y < self.area.height)
                    && self.dialog.is_none()
                    && !self.help
                {
                    let x = mouse.column.saturating_sub(self.origin) as usize;
                    self.pane.pick_from(x, y as usize);
                    self.view_press = Some((mouse.column, mouse.row));
                }
            }
            MouseEventKind::Drag(MouseButton::Left)
                if self.mode == Mode::View && self.view_press.is_some() =>
            {
                let x = mouse.column.saturating_sub(self.origin) as usize;
                let y = mouse.row as isize - self.area.y as isize;
                self.pane.pick_to(x, y);
            }
            MouseEventKind::Up(MouseButton::Left)
                if self.mode == Mode::View && self.view_press.is_some() =>
            {
                let pressed = self.view_press.take();
                // Протянули: выделенное сразу в буфер обмена, как в терминалах.
                if let Some(text) = self.pane.picked_text() {
                    self.copy_text(&text);
                } else if let Some((column, row)) = pressed {
                    // Щелчок: ссылка или чекбокс под ним.
                    let x = column.saturating_sub(self.origin) as usize;
                    let y = row.saturating_sub(self.area.y) as usize;
                    self.pane.clear_pick();
                    if self.pane.select_at(x, y) {
                        self.message = None;
                        self.activate(false);
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let a = self.area;
                let inside = (a.y..a.y + a.height).contains(&mouse.row);
                if self.dialog.is_none() && !self.help && inside {
                    self.message = None;
                    self.dragging = true;
                    let extend = mouse.modifiers.contains(KeyModifiers::SHIFT);
                    self.move_to(self.under(mouse), extend);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                self.move_to(self.under(mouse), true);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.dragging = false;
                self.bar_drag = false;
            }
            _ => {}
        }
    }

    /// Вызывается при отрисовке: где пункты меню, если оно открыто.
    pub fn set_menu_rows(&mut self, rows: Option<(TextArea, usize)>) {
        self.menu_rows = rows;
    }

    /// Мышь, пока открыто меню правой кнопки. `true`: событие его.
    fn menu_mouse(&mut self, mouse: MouseEvent) -> bool {
        if let Some(Dialog::Pick(_)) = &self.dialog {
            self.picker_mouse(mouse);
            return true;
        }
        let Some(Dialog::Menu(menu)) = &mut self.dialog else {
            return false;
        };
        if menu.at.is_none() {
            return false;
        }
        let under = self.menu_rows.and_then(|(a, first)| {
            let inside = (a.x..a.x + a.width).contains(&mouse.column)
                && (a.y..a.y + a.height).contains(&mouse.row);
            let index = first + usize::from(mouse.row.saturating_sub(a.y));
            (inside && index < menu.items.len()).then_some(index)
        });
        match (mouse.kind, under) {
            (MouseEventKind::Moved | MouseEventKind::Drag(_), Some(index)) => {
                menu.selected = index;
            }
            (MouseEventKind::Down(MouseButton::Left), Some(index)) => {
                let action = menu.items[index].1.clone();
                self.dialog_outcome(Outcome::Act(action));
            }
            (MouseEventKind::Down(button), None) => {
                self.dialog = None;
                // Правая кнопка в другом месте открывает меню там.
                return button != MouseButton::Right;
            }
            _ => {}
        }
        true
    }

    fn picker_mouse(&mut self, mouse: MouseEvent) {
        let Some(Dialog::Pick(picker)) = &mut self.dialog else {
            return;
        };
        match mouse.kind {
            MouseEventKind::ScrollUp => picker.move_by(-WHEEL_LINES),
            MouseEventKind::ScrollDown => picker.move_by(WHEEL_LINES),
            MouseEventKind::Down(MouseButton::Left) => {
                let Some((a, first)) = self.menu_rows else {
                    return;
                };
                let inside = (a.x..a.x + a.width).contains(&mouse.column)
                    && (a.y..a.y + a.height).contains(&mouse.row);
                let index = first + usize::from(mouse.row.saturating_sub(a.y));
                if inside && index < picker.shown.len() {
                    picker.selected = index;
                    self.take_pick();
                }
            }
            _ => {}
        }
    }

    fn under(&self, mouse: MouseEvent) -> usize {
        let x = mouse.column as isize - self.area.x as isize;
        let y = mouse.row as isize - self.area.y as isize;
        self.view.hit(&self.buffer, x, y)
    }

    /// Нажатие в панели файлов. Нажатие в тексте возвращает к нему.
    fn press_files(&mut self, mouse: MouseEvent) -> bool {
        if self.dialog.is_some() || self.help {
            return false;
        }
        if self.files_click(mouse.column, mouse.row) {
            return true;
        }
        self.leave_files();
        false
    }

    fn wheel(&mut self, mouse: MouseEvent, delta: isize) {
        if self.help && self.dialog.is_none() {
            self.scroll_help(delta);
            return;
        }
        if self.dialog.is_some() || self.help || self.files_wheel(mouse.column, mouse.row, delta) {
            return;
        }
        if self.tabs_wheel(mouse.column, mouse.row, delta) {
            return;
        }
        self.scroll_by(delta);
    }

    /// Прокручивает текст или просмотр, не двигая курсор.
    fn scroll_by(&mut self, delta: isize) {
        match self.mode {
            Mode::View => self.pane.scroll(delta),
            Mode::Edit => {
                self.view.scroll(&self.buffer, delta);
                self.follow = false;
            }
        }
    }

    // --- Курсор ---

    fn page(&self) -> isize {
        self.view.height.saturating_sub(1).max(1) as isize
    }

    fn move_to(&mut self, pos: usize, select: bool) {
        self.buffer.move_to(pos, select);
        self.goal = None;
        self.follow = true;
    }

    fn edited(&mut self) {
        self.goal = None;
        self.follow = true;
    }

    fn move_rows(&mut self, delta: isize, select: bool) {
        let (place, column) = self.view.locate(&self.buffer, self.buffer.cursor());
        let goal = self.goal.unwrap_or(column);
        let target = self.view.advance(&self.buffer, place, delta);
        // На первой и последней строке движение ведёт к краю документа.
        let pos = match target == place {
            true if delta < 0 => 0,
            true => self.buffer.len(),
            false => self.view.position(&self.buffer, target, goal),
        };
        self.move_to(pos, select);
        self.goal = Some(goal);
    }

    fn move_page(&mut self, delta: isize, select: bool) {
        self.view.scroll(&self.buffer, delta);
        self.move_rows(delta, select);
    }

    /// Начало экранной строки, а с него начало строки текста.
    fn row_start(&self, pos: usize) -> usize {
        let (place, _) = self.view.locate(&self.buffer, pos);
        let start = self.view.position(&self.buffer, place, 0);
        if start == pos {
            self.buffer.line_start(place.line)
        } else {
            start
        }
    }

    /// Конец экранной строки, а с него конец строки текста.
    fn row_end(&self, pos: usize) -> usize {
        let (place, _) = self.view.locate(&self.buffer, pos);
        let end = self.view.position(&self.buffer, place, usize::MAX);
        if end == pos {
            self.buffer.line_end(place.line)
        } else {
            end
        }
    }

    fn goto_line(&mut self, line: usize) {
        let line = line.clamp(1, self.buffer.line_count()) - 1;
        self.move_to(self.buffer.line_start(line), false);
        self.view.top = Place { line, row: 0 };
        let back = self.view.height as isize / 2;
        self.view.scroll(&self.buffer, -back);
        if self.mode == Mode::View {
            self.enter_view();
        }
    }

    // --- Команды ---

    fn run(&mut self, command: Command) {
        let s = self.lang.strings();
        match command {
            Command::ToggleMode => self.toggle_mode(),
            Command::Help => {
                self.help = true;
                self.help_top = 0;
            }
            Command::Guide => self.start_guide(),
            Command::Quit => {
                self.stop_guide();
                self.quit();
            }
            Command::QuickOpen => self.ask_file(),
            Command::Commands => self.ask_command(),
            Command::FindInFiles => self.ask_find(Ask::FindInFiles),
            Command::Split => self.split_or_switch(),
            Command::NextTab => self.next_tab(true),
            Command::PrevTab => self.next_tab(false),
            Command::CloseTab => self.close_tab(),
            Command::Files => self.toggle_files(),
            Command::Settings => self.ask_settings(),
            Command::LineNumbers => self.toggle_line_numbers(),
            Command::Console => self.toggle_console(shell::Place::Bottom),
            Command::SideConsole => self.toggle_console(shell::Place::Side),
            Command::CloseConsole => self.close_console(),
            Command::Save => self.save(Then::Stay),
            Command::SaveAs => self.ask_path(Then::Stay),
            Command::Undo => {
                if self.buffer.undo() {
                    self.edited();
                } else {
                    self.message = Some(s.nothing_to_undo.into());
                }
            }
            Command::Redo => {
                if self.buffer.redo() {
                    self.edited();
                } else {
                    self.message = Some(s.nothing_to_redo.into());
                }
            }
            Command::Copy if self.mode == Mode::Edit => {
                let text = self.buffer.slice(self.copy_range());
                self.copy_text(&text);
            }
            Command::Copy => match self.pane.picked_text() {
                Some(text) => self.copy_text(&text),
                None => self.message = Some(s.select_first.into()),
            },
            Command::Cut => {
                let range = self.copy_range();
                self.copy_text(&self.buffer.slice(range.clone()));
                self.buffer.delete_range(range);
                self.edited();
            }
            Command::Paste => match self.clipboard.get() {
                Some(text) if !text.is_empty() => {
                    self.buffer.paste(&text, false);
                    self.edited();
                }
                _ => self.message = Some(s.clipboard_empty.into()),
            },
            Command::SelectAll if self.mode == Mode::Edit => self.buffer.select_all(),
            Command::ToggleComment => self.toggle_comment(),
            Command::LineUp => self.move_lines(false),
            Command::LineDown => self.move_lines(true),
            Command::DuplicateLine => self.duplicate_lines(),
            Command::GotoBracket => self.goto_bracket(),
            Command::NextChange => self.goto_change(true),
            Command::PrevChange => self.goto_change(false),
            Command::RevertChange => self.revert_change(),
            Command::GotoLine => {
                let field = Field::new(Ask::GotoLine, s.ask_line, String::new());
                self.dialog = Some(Dialog::Field(field));
            }
            Command::Encoding => self.ask_encoding(),
            Command::Find => self.ask_find(Ask::Find),
            Command::FindNext => self.find(true),
            Command::FindPrev => self.find(false),
            Command::Replace => self.ask_find(Ask::ReplaceFind),
            Command::Outline => self.ask_outline(),
            Command::Bold | Command::Italic | Command::Link => {
                match command {
                    Command::Bold => self.emphasis(2),
                    Command::Italic => self.emphasis(1),
                    _ => self.insert_link(),
                }
                self.edited();
            }
            Command::NextItem => self.select_item(true),
            Command::PrevItem => self.select_item(false),
            Command::OpenItem => self.activate(false),
            Command::ToggleCheckbox => self.activate(true),
            Command::Back => self.go_back(),
            // В просмотре выделяют мышью.
            Command::SelectAll => {}
        }
    }

    /// Кладёт текст в буфер обмена и говорит, дошёл ли он до системного.
    pub(super) fn copy_text(&mut self, text: &str) {
        let s = self.lang.strings();
        self.message = Some(match self.clipboard.set(text) {
            Ok(()) => s.copied.to_owned(),
            Err(e) => format!("{}: {e}", s.copied_local),
        });
    }

    /// Выделение, а без него вся строка вместе с переводом.
    fn copy_range(&self) -> std::ops::Range<usize> {
        self.buffer.selection().unwrap_or_else(|| {
            let line = self.buffer.line_of(self.buffer.cursor());
            self.buffer.line_start(line)..self.buffer.line_start(line + 1)
        })
    }

    fn toggle_mode(&mut self) {
        if self.mode == Mode::Edit && !self.has_preview() {
            return;
        }
        self.mode = self.mode.toggled();
        match self.mode {
            Mode::View => self.enter_view(),
            Mode::Edit => self.leave_view(),
        }
    }

    /// Просмотр открывается на том же блоке и на той же высоте экрана.
    fn enter_view(&mut self) {
        let cursor = self.buffer.cursor();
        let (pos, row) = if self.view.is_visible(&self.buffer, cursor) {
            let (place, _) = self.view.locate(&self.buffer, cursor);
            (cursor, self.view.rows_between(&self.buffer, place))
        } else {
            (self.view.position(&self.buffer, self.view.top, 0), 0)
        };
        self.pane.show(self.buffer.byte_of(pos), row);
    }

    /// Без прокрутки всё остаётся как было, после неё редактор следует за просмотром.
    fn leave_view(&mut self) {
        self.follow = false;
        if !self.pane.is_scrolled() {
            return;
        }
        let focus = self.pane.focus();
        let src = focus.unwrap_or_else(|| self.pane.source_at_top());
        let pos = self.buffer.pos_of_byte(src);
        self.view.top = self.view.locate(&self.buffer, pos).0;
        self.view.clamp(&self.buffer);
        if focus.is_some() || !self.view.is_visible(&self.buffer, self.buffer.cursor()) {
            self.move_to(pos, false);
            self.follow = false;
        }
    }

    // --- Запросы ---

    fn menu(&mut self, title: &str, items: Vec<(String, Action)>) {
        self.dialog = Some(Dialog::Menu(Menu::new(title, items)));
    }

    fn ask_unsaved(&mut self, then: Then) {
        let s = self.lang.strings();
        self.menu(
            s.ask_quit,
            vec![
                (s.save.into(), Action::SaveThen(then.clone())),
                (s.dont_save.into(), Action::Discard(then)),
                (s.cancel.into(), Action::Cancel),
            ],
        );
    }

    fn ask_path(&mut self, then: Then) {
        let path = self.path.as_ref();
        let text = match (path, self.new_file_dir()) {
            (Some(path), _) => path.display().to_string(),
            // Новый файл создаётся в показанном каталоге.
            (None, Some(dir)) => format!("{}", dir.join("").display()),
            (None, None) => String::new(),
        };
        let title = self.lang.strings().ask_path;
        let field = Field::new(Ask::SavePath(then), title, text);
        self.dialog = Some(Dialog::Field(field));
    }

    fn ask_encoding(&mut self) {
        let s = self.lang.strings();
        let mut items = Vec::new();
        for (eol, name) in [(Eol::Lf, "LF"), (Eol::Crlf, "CRLF")] {
            items.push((format!("{} {name}", s.line_ends), Action::SetEol(eol)));
        }
        let mut formats: Vec<Format> = Enc::ALL.into_iter().map(Format::of).collect();
        let utf8_bom = Format {
            enc: Enc::Utf8,
            bom: true,
        };
        formats.insert(1, utf8_bom);
        for format in formats {
            items.push((format!("{} {format}", s.save_in), Action::SetFormat(format)));
        }
        if self.path.is_some() {
            for enc in Enc::ALL {
                items.push((format!("{} {}", s.read_as, enc.name()), Action::Reload(enc)));
            }
        }
        self.menu(self.lang.command(Command::Encoding), items);
    }

    fn dialog_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Open => {}
            Outcome::Close => self.dialog = None,
            Outcome::Submit(ask, text) => {
                self.dialog = None;
                self.submit(ask, text);
            }
            Outcome::Act(action) => {
                self.dialog = None;
                self.act(action);
            }
        }
    }

    fn submit(&mut self, ask: Ask, text: String) {
        let trimmed = text.trim();
        match ask {
            Ask::Find => self.submit_find(text),
            Ask::FindInFiles => self.find_in_project(text),
            Ask::ReplaceFind => self.submit_replace_find(text),
            Ask::ReplaceWith => self.submit_replace_with(text),
            Ask::NewName(dir) => self.create_entry(&dir, &text),
            Ask::Rename(old) => self.rename_entry(&old, &text),
            Ask::GotoLine => match trimmed.parse() {
                Ok(line) => self.goto_line(line),
                Err(_) => self.message = Some(self.lang.strings().bad_number.into()),
            },
            Ask::SavePath(_) if trimmed.is_empty() => {}
            Ask::SavePath(_) if Path::new(trimmed).is_dir() => {
                self.message = Some(format!("{trimmed}: {}", self.lang.strings().is_directory));
            }
            Ask::SavePath(then) => self.write(SaveJob {
                path: PathBuf::from(trimmed),
                format: self.format,
                then,
                overwrite: false,
                allow_lossy: false,
                ignore_disk: false,
            }),
        }
    }

    fn act(&mut self, action: Action) {
        let s = self.lang.strings();
        match action {
            Action::Cancel => {}
            Action::Save(job) => self.write(job),
            Action::SaveThen(then) => self.save(then),
            Action::Discard(then) => {
                if then == Then::Quit {
                    self.discard_on_quit();
                }
                self.proceed(then);
            }
            Action::GotoSrc(src) => self.goto_src(src),
            Action::Restore => self.restore(),
            Action::DropCopy => self.drop_copy(),
            Action::TakeDisk => self.take_disk(),
            Action::StartGuide => self.start_guide(),
            Action::SkipGuide => self.message = Some(self.guide_hint()),
            Action::StopGuide => self.stop_guide(),
            Action::SaveAs => self.ask_path(Then::Stay),
            Action::CopyPath(text) => self.copy_text(&text),
            Action::Delete { path, trash } => self.delete_entry(&path, trash),
            Action::Reload(_) if self.is_modified() => {
                self.message = Some(s.save_first.into());
            }
            Action::Reload(enc) => {
                let Some(path) = self.path.clone() else {
                    return;
                };
                match load(&path, Some(enc), self.lang) {
                    Ok(loaded) => {
                        self.set_content(loaded);
                        self.forced = Some(enc);
                    }
                    Err(e) => self.message = Some(e.to_string()),
                }
            }
            Action::SetFormat(format) => self.format = format,
            Action::SetEol(eol) => {
                self.buffer.convert_eol(eol);
                self.edited();
            }
        }
    }

    // --- Запись ---

    /// Продолжает то, ради чего спрашивали о сохранении.
    fn proceed(&mut self, then: Then) {
        match then {
            Then::Stay => {}
            Then::Quit => self.quit_next(),
            Then::CloseTab => self.close_tab_now(),
        }
    }

    fn save(&mut self, then: Then) {
        match self.path.clone() {
            Some(path) => self.write(SaveJob {
                path,
                format: self.format,
                then,
                overwrite: true,
                allow_lossy: false,
                ignore_disk: false,
            }),
            None => self.ask_path(then),
        }
    }

    /// Ведёт ли путь к открытому файлу. Один файл можно записать по-разному:
    /// `a.md`, `./a.md`, символическая ссылка.
    fn is_own_file(&self, path: &Path) -> bool {
        let Some(own) = &self.path else { return false };
        own == path || matches!((own.canonicalize(), path.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }

    fn write(&mut self, job: SaveJob) {
        let s = self.lang.strings();
        let same = self.is_own_file(&job.path);
        if !same && !job.overwrite && job.path.symlink_metadata().is_ok() {
            let title = format!("{}: {}", job.path.display(), s.ask_overwrite);
            let yes = SaveJob {
                overwrite: true,
                ..job
            };
            let items = vec![
                (s.cancel.into(), Action::Cancel),
                (s.overwrite.into(), Action::Save(yes)),
            ];
            return self.menu(&title, items);
        }
        if same && self.lossy && !job.allow_lossy {
            let yes = SaveJob {
                allow_lossy: true,
                ..job
            };
            let items = vec![
                (s.cancel.into(), Action::Cancel),
                (s.save_anyway.into(), Action::Save(yes)),
            ];
            return self.menu(s.ask_lossy, items);
        }
        if same && !job.ignore_disk && self.ask_about_disk(&job) {
            return;
        }
        let bytes = match encoding::encode(&self.buffer.text(), job.format) {
            Ok(bytes) => bytes,
            Err(Unencodable(c)) => {
                let name = job.format.enc.name();
                let title = format!("{name}: {} «{c}» U+{:04X}", s.ask_unencodable, c as u32);
                let utf8 = SaveJob {
                    format: Format::UTF8,
                    ..job
                };
                let items = vec![
                    (s.save_utf8.into(), Action::Save(utf8)),
                    (s.cancel.into(), Action::Cancel),
                ];
                return self.menu(&title, items);
            }
        };
        let backup = self.back_up(&job.path, &bytes);
        match file::write(&job.path, &bytes) {
            Ok(()) => {
                let mut message = format!("{}: {}", s.saved, job.path.display());
                if let Err(e) = backup {
                    message = format!("{message} ({}: {e})", s.no_backup);
                }
                self.message = Some(message);
                self.after_write(&job.path, &bytes);
                self.format = job.format;
                self.saved_format = job.format;
                self.forced = self.forced.map(|_| job.format.enc);
                self.lossy = false;
                self.buffer.mark_saved();
                self.proceed(job.then);
            }
            Err(e) => {
                self.message = Some(format!("{} {}: {e}", s.not_saved, job.path.display()));
            }
        }
    }
}

/// Начало первой строки: в нём ищется `#!`.
pub(crate) fn first_line(buffer: &Buffer) -> String {
    let head = buffer.line_heads(0, 256).next();
    head.map(|h| h.into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Local;
    use std::fs;

    /// Вместо системного приложения записывает адреса.
    #[derive(Default)]
    struct Opened;

    thread_local! {
        static URLS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    impl Opener for Opened {
        fn open(&mut self, url: &str) -> io::Result<()> {
            URLS.with_borrow_mut(|u| u.push(url.to_owned()));
            Ok(())
        }
    }

    fn open(path: Option<PathBuf>, encoding: Option<Enc>) -> App {
        let options = Options {
            path,
            dir: None,
            mode: Mode::Edit,
            lang: Lang::En,
            encoding,
            line: None,
            config: Config::default(),
            config_path: None,
            warnings: Vec::new(),
            state_dir: None,
        };
        let mut app =
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap();
        draw(&mut app);
        app
    }

    fn with_text(text: &str) -> App {
        let mut app = open(None, None);
        app.buffer = Buffer::new(text);
        // В Windows у текста без переводов строк был бы CRLF.
        if !text.contains('\n') {
            app.buffer.ends.eol = Eol::Lf;
        }
        draw(&mut app);
        app
    }

    fn draw(app: &mut App) {
        app.settle_mode();
        app.prepare(TextArea {
            x: 4,
            y: 1,
            width: 41,
            height: 10,
        });
        if app.mode == Mode::View {
            app.prepare_preview(44, 10);
        }
    }

    fn press(app: &mut App, chords: &str) {
        for chord in chords.split(' ') {
            app.handle(Input::Key(chord.parse().unwrap()));
            draw(app);
        }
    }

    fn type_in(app: &mut App, text: &str) {
        for c in text.chars() {
            let key = if c == '\n' { Key::Enter } else { Key::Char(c) };
            app.handle(Input::Key(Chord::plain(key)));
            draw(app);
        }
    }

    fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
        app.handle(Input::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }));
        draw(app);
    }

    fn click(app: &mut App, column: u16, row: u16) {
        mouse(app, DOWN, column, row);
        mouse(app, UP, column, row);
    }

    fn menu_title(app: &App) -> &str {
        match &app.dialog {
            Some(Dialog::Menu(m)) => &m.title,
            other => panic!("expected a menu, got {other:?}"),
        }
    }

    const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
    const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
    const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

    #[test]
    fn edit_save_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        let mut app = open(Some(path.clone()), None);
        type_in(&mut app, "# Заметка\nтекст");
        assert!(app.is_modified());
        press(&mut app, "ctrl+ы");
        assert!(!app.is_modified());
        let eol = Eol::PLATFORM.as_str();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("# Заметка{eol}текст")
        );
        press(&mut app, "ctrl+q");
        assert!(app.should_quit);
    }

    #[test]
    fn untouched_files_are_saved_byte_for_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        for text in [
            "",
            "текст",
            "а\nб\r\nв\r\n",
            "а\rб\u{2028}в\u{0}\n\n",
            "\r\n",
        ] {
            for enc in Enc::ALL {
                let Ok(bytes) = encoding::encode(text, Format::of(enc)) else {
                    continue;
                };
                fs::write(&path, &bytes).unwrap();
                let mut app = open(Some(path.clone()), Some(enc));
                press(&mut app, "ctrl+s");
                assert_eq!(fs::read(&path).unwrap(), bytes, "{text:?} {}", enc.name());
                type_in(&mut app, "x");
                press(&mut app, "ctrl+z ctrl+s");
                assert_eq!(fs::read(&path).unwrap(), bytes);
            }
        }
    }

    #[test]
    fn edits_keep_encoding_bom_and_line_ends() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        let cp1251 = Format::of(Enc::Cp1251);
        let original = encoding::encode("Обычный текст\r\nзаметки\r\n", cp1251).unwrap();
        fs::write(&path, original).unwrap();
        let mut app = open(Some(path.clone()), None);
        assert_eq!(app.format, cp1251);
        type_in(&mut app, "Ж\n");
        press(&mut app, "ctrl+s");
        let expected = encoding::encode("Ж\r\nОбычный текст\r\nзаметки\r\n", cp1251).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
    }

    #[test]
    fn unencodable_text_is_never_replaced_silently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        let original = encoding::encode("Обычный текст\n", Format::of(Enc::Cp866)).unwrap();
        fs::write(&path, &original).unwrap();
        let mut app = open(Some(path.clone()), None);
        type_in(&mut app, "😀");
        press(&mut app, "ctrl+s");
        assert!(menu_title(&app).contains("CP866"));
        press(&mut app, "esc");
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(app.is_modified());
        press(&mut app, "ctrl+s enter");
        assert_eq!(fs::read_to_string(&path).unwrap(), "😀Обычный текст\n");
        assert_eq!(app.format, Format::UTF8);
        assert!(!app.is_modified());
    }

    #[test]
    fn damaged_file_needs_confirmation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        fs::write(&path, b"abc\xff").unwrap();
        let mut app = open(Some(path.clone()), Some(Enc::Utf8));
        assert!(app.message.is_some());
        press(&mut app, "ctrl+s enter");
        assert_eq!(
            fs::read(&path).unwrap(),
            b"abc\xff",
            "cancel is the default"
        );
        press(&mut app, "ctrl+s down enter");
        assert_eq!(fs::read(&path).unwrap(), "abc\u{fffd}".as_bytes());
    }

    #[test]
    fn quit_asks_about_unsaved_text() {
        let mut app = with_text("");
        type_in(&mut app, "x");
        press(&mut app, "ctrl+q");
        assert!(!app.should_quit);
        press(&mut app, "esc ctrl+q down down enter");
        assert!(!app.should_quit && app.dialog.is_none());
        press(&mut app, "ctrl+q down enter");
        assert!(app.should_quit);
    }

    #[test]
    fn quit_with_saving_an_unnamed_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("новый.md");
        let mut app = with_text("");
        type_in(&mut app, "x");
        press(&mut app, "ctrl+q enter");
        assert!(matches!(app.dialog, Some(Dialog::Field(_))));
        app.handle(Input::Paste {
            text: path.display().to_string(),
            continued: false,
        });
        press(&mut app, "enter");
        assert!(app.should_quit);
        assert_eq!(fs::read_to_string(&path).unwrap(), "x");
    }

    #[test]
    fn failed_save_does_not_quit_or_lose_text() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = open(Some(dir.path().join("none/a.md")), None);
        type_in(&mut app, "x");
        press(&mut app, "ctrl+q enter");
        assert!(!app.should_quit && app.is_modified());
        assert!(app.message.is_some());
        assert_eq!(app.buffer.text(), "x");
    }

    #[test]
    fn save_as_asks_before_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        fs::write(&path, "old").unwrap();
        let mut app = with_text("new");
        press(&mut app, "f12");
        app.handle(Input::Paste {
            text: path.display().to_string(),
            continued: false,
        });
        press(&mut app, "enter enter");
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "old",
            "cancel is the default"
        );
        assert!(app.path.is_none());
        press(&mut app, "f12");
        app.handle(Input::Paste {
            text: path.display().to_string(),
            continued: false,
        });
        press(&mut app, "enter down enter");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(app.path.as_ref(), Some(&path));
    }

    #[test]
    fn encoding_menu_rereads_and_converts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        fs::write(&path, "Привет\n").unwrap();
        let mut app = open(Some(path.clone()), None);
        app.act(Action::Reload(Enc::Cp1251));
        assert_ne!(app.buffer.text(), "Привет\n");
        app.act(Action::Reload(Enc::Utf8));
        app.act(Action::SetFormat(Format::of(Enc::Cp866)));
        assert!(app.is_modified());
        app.act(Action::Reload(Enc::Utf8));
        assert_eq!(
            app.format.enc,
            Enc::Cp866,
            "unsaved changes block rereading"
        );
        app.act(Action::SetEol(Eol::Crlf));
        press(&mut app, "ctrl+s");
        let expected = encoding::encode("Привет\r\n", Format::of(Enc::Cp866)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), expected);
        press(&mut app, "f8 up enter");
        assert_eq!(app.format.enc, Enc::Koi8R);
    }

    #[test]
    fn clipboard_copies_selection_or_line() {
        let mut app = with_text("один\nдва\n");
        press(&mut app, "ctrl+c ctrl+v");
        assert_eq!(app.buffer.text(), "один\nодин\nдва\n");
        press(&mut app, "shift+right shift+right ctrl+x ctrl+end ctrl+v");
        assert_eq!(app.buffer.text(), "один\nин\nдва\nод");
        press(&mut app, "ctrl+z ctrl+z ctrl+z");
        assert_eq!(app.buffer.text(), "один\nдва\n");
    }

    #[test]
    fn vertical_movement_keeps_the_column() {
        let mut app = with_text("длинная строка\nx\nдлинная строка\n");
        press(&mut app, "end down down");
        assert_eq!(app.cursor_line_column(), (3, 15));
        press(&mut app, "down down");
        assert_eq!(app.buffer.cursor(), app.buffer.len());
        press(&mut app, "ctrl+home up");
        assert_eq!(app.buffer.cursor(), 0);
    }

    #[test]
    fn home_and_end_work_by_screen_rows_first() {
        let mut app = with_text(&"слово ".repeat(20));
        press(&mut app, "down end");
        let first = app.buffer.cursor();
        press(&mut app, "end");
        assert_eq!(app.buffer.cursor(), app.buffer.len());
        assert!(first < app.buffer.len());
        press(&mut app, "home");
        assert!(app.buffer.cursor() > 0);
        press(&mut app, "home");
        assert_eq!(app.buffer.cursor(), 0);
    }

    #[test]
    fn arrows_collapse_the_selection() {
        let mut app = with_text("abcd");
        press(&mut app, "shift+right shift+right left");
        assert_eq!((app.buffer.cursor(), app.buffer.selection()), (0, None));
        press(&mut app, "shift+right shift+right right");
        assert_eq!(app.buffer.cursor(), 2);
        press(&mut app, "ctrl+a delete");
        assert!(app.buffer.is_empty());
    }

    #[test]
    fn mouse_places_the_cursor_selects_and_scrolls() {
        let text: String = (0..100).map(|i| format!("строка {i}\n")).collect();
        let mut app = with_text(&text);
        mouse(&mut app, DOWN, 4 + 3, 1 + 2);
        assert_eq!(app.cursor_line_column(), (3, 4));
        mouse(&mut app, DRAG, 4 + 1, 1 + 3);
        mouse(&mut app, UP, 4 + 1, 1 + 3);
        assert_eq!(app.buffer.selected_text().unwrap(), "ока 2\nс");
        mouse(&mut app, MouseEventKind::Moved, 30, 8);
        mouse(&mut app, MouseEventKind::ScrollDown, 5, 5);
        assert_eq!(app.view.top.line, 3);
        mouse(&mut app, MouseEventKind::ScrollDown, 5, 5);
        assert_eq!(
            app.view.top.line, 6,
            "wheel is not pulled back to the cursor"
        );
        type_in(&mut app, "x");
        assert!(app.view.is_visible(&app.buffer, app.buffer.cursor()));
    }

    #[test]
    fn dragging_past_the_edge_scrolls() {
        let mut app = with_text(&"x\n".repeat(100));
        mouse(&mut app, DOWN, 4, 1);
        for _ in 0..5 {
            mouse(&mut app, DRAG, 4, 11);
        }
        assert_eq!(app.view.top.line, 5);
    }

    #[test]
    fn mode_toggle_keeps_position_and_cursor() {
        let mut app = with_text(&"x\n\n".repeat(100));
        press(&mut app, "pagedown pagedown");
        let (top, cursor) = (app.view.top, app.buffer.cursor());
        press(&mut app, "f5 ctrl+у");
        assert_eq!((app.view.top, app.buffer.cursor()), (top, cursor));
    }

    #[test]
    fn scrolled_preview_moves_the_editor() {
        let text: String = (0..100).map(|i| format!("## Глава {i}\n\n")).collect();
        let mut app = with_text(&text);
        press(&mut app, "f5 end f5");
        let (line, _) = app.cursor_line_column();
        assert!(line > 190, "{line}");
        assert!(app.view.is_visible(&app.buffer, app.buffer.cursor()));
    }

    #[test]
    fn preview_opens_at_the_cursor_row() {
        let text: String = (0..100).map(|i| format!("абзац {i}\n\n")).collect();
        let mut app = with_text(&text);
        press(&mut app, "ctrl+g");
        type_in(&mut app, "101\n");
        let (place, _) = app.view.locate(&app.buffer, app.buffer.cursor());
        let row = app.view.rows_between(&app.buffer, place);
        press(&mut app, "f5");
        let line = &app.pane.visible()[row];
        assert_eq!(line.spans[0].text, "абзац 50");
        press(&mut app, "f5");
        assert_eq!(app.cursor_line_column().0, 101);
    }

    #[test]
    fn goto_line_works_in_preview() {
        let text: String = (0..100).map(|i| format!("абзац {i}\n\n")).collect();
        let mut app = with_text(&text);
        press(&mut app, "f5 ctrl+g");
        type_in(&mut app, "101\n");
        let shown = app.pane.visible().iter().flat_map(|l| &l.spans);
        assert!(shown.into_iter().any(|s| s.text == "абзац 50"));
    }

    #[test]
    fn view_mode_does_not_change_text() {
        let mut app = with_text("abc\n");
        press(&mut app, "f5");
        type_in(&mut app, "x\n y");
        press(&mut app, "backspace delete ctrl+x ctrl+z ctrl+v");
        app.handle(Input::Paste {
            text: "zzz".into(),
            continued: false,
        });
        assert_eq!(app.buffer.text(), "abc\n");
        assert!(!app.is_modified());
    }

    #[test]
    fn goto_line() {
        let mut app = with_text(&"x\n".repeat(100));
        press(&mut app, "ctrl+g");
        type_in(&mut app, "50\n");
        assert_eq!(app.cursor_line_column().0, 50);
        press(&mut app, "ctrl+g");
        type_in(&mut app, "9999\n");
        assert_eq!(app.cursor_line_column().0, 101);
        press(&mut app, "ctrl+g");
        type_in(&mut app, "abc\n");
        assert!(app.message.is_some());
    }

    #[test]
    fn tab_aligns_with_spaces() {
        let mut app = with_text("");
        type_in(&mut app, "ab");
        press(&mut app, "tab");
        assert_eq!(app.buffer.text(), "ab  ");
    }

    #[test]
    fn help_closes_on_any_key() {
        let mut app = with_text("");
        press(&mut app, "f1 f5");
        assert!(!app.help);
        assert_eq!(app.mode, Mode::Edit);
    }

    // --- Помощь при вводе ---

    #[test]
    fn enter_continues_and_finishes_lists() {
        let mut app = with_text("");
        type_in(&mut app, "1. один\nдва\n\nтекст");
        assert_eq!(app.buffer.text(), "1. один\n2. два\nтекст");
        let mut app = with_text("");
        type_in(&mut app, "> - [x] а\nб");
        assert_eq!(app.buffer.text(), "> - [x] а\n> - [ ] б");
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "> - [x] а\n> - [ ] ");
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "> - [x] а");
    }

    #[test]
    fn enter_does_not_help_in_code_and_paste_is_verbatim() {
        let mut app = with_text("```\n- a\n```\n");
        press(&mut app, "down end enter");
        assert_eq!(app.buffer.text(), "```\n- a\n\n```\n");
        let mut app = with_text("- a");
        press(&mut app, "end");
        app.handle(Input::Paste {
            text: "\n- b\n".into(),
            continued: false,
        });
        assert_eq!(app.buffer.text(), "- a\n- b\n");
    }

    #[test]
    fn enter_in_source_code_only_keeps_the_indent() {
        let mut app = with_text("");
        app.path = Some("a.py".into());
        type_in(&mut app, "def f():\n    - x\n");
        assert_eq!(app.buffer.text(), "def f():\n    - x\n    ");
        // Правка видна подсветке сразу, строки выше не меняются.
        for _ in 0..1000 {
            draw(&mut app);
            if !app.is_busy() {
                break;
            }
        }
        assert!(app.colors.is_active() && !app.is_busy());
        let first = app.colors.marks(0, 3);
        assert_ne!(first, Vec::new());
        type_in(&mut app, "'да'");
        draw(&mut app);
        assert_eq!(app.colors.marks(0, 3), first);
        let line = app.buffer.line(2);
        let marks = app.colors.marks(2, line.len());
        assert_eq!(
            marks[line.find('д').unwrap()],
            crate::style::Mark::tone(crate::style::Tone::String)
        );
    }

    #[test]
    fn enter_keeps_crlf() {
        let mut app = with_text("- a\r\n- b\r\n");
        press(&mut app, "end enter");
        assert_eq!(app.buffer.text(), "- a\r\n- \r\n- b\r\n");
        press(&mut app, "enter");
        assert_eq!(app.buffer.text(), "- a\r\n\r\n- b\r\n");
    }

    #[test]
    fn tab_nests_list_items_and_selected_lines() {
        let mut app = with_text("- a\n- b\n1. c\n");
        press(&mut app, "down end tab");
        assert_eq!(app.buffer.text(), "- a\n  - b\n1. c\n");
        assert_eq!(app.cursor_line_column(), (2, 6));
        press(&mut app, "shift+tab shift+tab");
        assert_eq!(app.buffer.text(), "- a\n- b\n1. c\n");
        press(&mut app, "ctrl+a tab");
        assert_eq!(app.buffer.text(), "  - a\n  - b\n   1. c\n");
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "- a\n- b\n1. c\n");
    }

    #[test]
    fn lines_are_moved_and_duplicated() {
        for eol in ["\n", "\r\n"] {
            let text = |t: &str| t.replace('\n', eol);
            let mut app = with_text(&text("a\nб1\nв\nг"));
            press(&mut app, "down right alt+down");
            assert_eq!(app.buffer.text(), text("a\nв\nб1\nг"));
            assert_eq!(app.cursor_line_column(), (3, 2));
            press(&mut app, "alt+down alt+down");
            assert_eq!(app.buffer.text(), text("a\nв\nг\nб1"));
            assert_eq!(app.cursor_line_column(), (4, 2));
            press(&mut app, "alt+up alt+up alt+up alt+up");
            assert_eq!(app.buffer.text(), text("б1\na\nв\nг"));
            assert_eq!(app.cursor_line_column(), (1, 2));
            press(&mut app, "ctrl+z");
            assert_eq!(app.buffer.text(), text("a\nб1\nв\nг"));
            // Выделенные строки едут вместе.
            press(&mut app, "ctrl+home shift+down shift+right alt+down");
            assert_eq!(app.buffer.text(), text("в\na\nб1\nг"));
            assert_eq!(app.buffer.selected_text(), Some(text("a\nб")));
            press(&mut app, "ctrl+d");
            assert_eq!(app.buffer.text(), text("в\na\nб1\na\nб1\nг"));
            assert_eq!(app.buffer.selected_text(), Some(text("a\nб")));
            assert_eq!(app.cursor_line_column(), (5, 2));
        }
        // Пустая последняя строка: конец файла.
        let mut app = with_text("a\nb\n");
        press(&mut app, "down alt+down");
        assert_eq!(app.buffer.text(), "a\nb\n");
        press(&mut app, "down alt+up");
        assert_eq!(app.buffer.text(), "a\nb\n");
        press(&mut app, "up ctrl+d");
        assert_eq!(app.buffer.text(), "a\nb\nb\n");
    }

    fn with_file(name: &str, text: &str) -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        // Чужой `.editorconfig` выше временного каталога не мешает.
        fs::write(dir.path().join(".editorconfig"), "root = true\n").unwrap();
        let app = open(Some(path), None);
        (dir, app)
    }

    #[test]
    fn comment_is_toggled_by_the_language() {
        let (_dir, mut app) = with_file("a.py", "def f():\n    a\n\n    b\n");
        press(&mut app, "down shift+down shift+down shift+down ctrl+/");
        assert_eq!(app.buffer.text(), "def f():\n    # a\n\n    # b\n");
        press(&mut app, "ctrl+7");
        assert_eq!(app.buffer.text(), "def f():\n    a\n\n    b\n");
        // Русская раскладка.
        press(&mut app, "ctrl+home alt+с");
        assert_eq!(app.buffer.line(0), "# def f():");
        let (_dir, mut app) = with_file("a.json", "{}\n");
        press(&mut app, "ctrl+/");
        assert_eq!(app.buffer.text(), "{}\n");
        assert!(app.message.is_some());
        let (_dir, mut app) = with_file("a.txt", "a\n");
        press(&mut app, "ctrl+/");
        assert_eq!(app.buffer.text(), "a\n");
    }

    #[test]
    fn tab_follows_the_file() {
        let (_dir, mut app) = with_file("Makefile", "all:\n\tcc\n");
        press(&mut app, "ctrl+end tab");
        assert_eq!(app.buffer.text(), "all:\n\tcc\n\t");
        let (_dir, mut app) = with_file("a.yaml", "a:\n  - b: 1\n  - c: 2\n");
        press(&mut app, "down end tab");
        // Пункт YAML не список Markdown: Tab не сдвигает строку.
        assert_eq!(app.buffer.line(1), "  - b: 1  ");
        press(&mut app, "ctrl+a tab");
        assert_eq!(app.buffer.line(2), "    - c: 2");
        press(&mut app, "shift+tab");
        assert_eq!(app.buffer.line(2), "  - c: 2");
        // Правила файла важнее текста.
        let (dir, _) = with_file("a.py", "if a:\n    b\n");
        let rules = "root = true\n[*.py]\nindent_style = tab\n";
        fs::write(dir.path().join(".editorconfig"), rules).unwrap();
        let mut app = open(Some(dir.path().join("a.py")), None);
        press(&mut app, "tab");
        assert_eq!(app.buffer.line(0), "\tif a:");
    }

    /// Ждёт, пока обход файлов закончится.
    fn wait_picker(app: &mut App) -> Vec<String> {
        for _ in 0..500 {
            app.tick(Instant::now());
            match &app.dialog {
                Some(Dialog::Pick(p)) if !p.loading => {
                    let text = |s: &crate::picker::Shown| p.items[s.item].text.replace('\\', "/");
                    return p.shown.iter().map(text).collect();
                }
                Some(Dialog::Pick(_)) => std::thread::sleep(Duration::from_millis(10)),
                other => panic!("expected a list, got {other:?}"),
            }
        }
        panic!("the list is not ready");
    }

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        fs::write(
            dir.path().join("src/main.rs"),
            "fn main() {\n    run();\n}\n",
        )
        .unwrap();
        fs::write(dir.path().join("src/run.rs"), "// про run\nfn run() {}\n").unwrap();
        fs::write(dir.path().join("readme.md"), "# Run\n").unwrap();
        dir
    }

    #[test]
    fn file_is_opened_by_a_part_of_its_name() {
        let dir = project();
        let mut app = open(None, None);
        app.browse(dir.path());
        press(&mut app, "ctrl+p");
        assert_eq!(wait_picker(&mut app).len(), 3);
        type_in(&mut app, "main:2");
        assert_eq!(wait_picker(&mut app), ["src/main.rs"]);
        press(&mut app, "enter");
        assert!(app.dialog.is_none() && !app.files_focused());
        assert!(app.path.as_ref().unwrap().ends_with("main.rs"));
        assert_eq!(app.cursor_line_column().0, 2);
        // Уже открытый файл не открывается второй раз.
        press(&mut app, "ctrl+p");
        wait_picker(&mut app);
        type_in(&mut app, "main\n");
        assert!(!app.tab_bar_shown());
        press(&mut app, "ctrl+p esc");
        assert!(app.dialog.is_none() && app.job.is_none());
    }

    #[test]
    fn project_is_searched_with_unsaved_text() {
        let dir = project();
        let mut app = open(Some(dir.path().join("readme.md")), None);
        app.browse(dir.path());
        app.leave_files();
        type_in(&mut app, "run ");
        press(&mut app, "ctrl+l");
        press(&mut app, "ctrl+a");
        if let Some(Dialog::Field(field)) = &mut app.dialog {
            field.text = "run".into();
        }
        press(&mut app, "enter");
        assert_eq!(
            wait_picker(&mut app),
            [
                "readme.md:1: run # Run",
                "src/main.rs:2: run();",
                "src/run.rs:1: // про run",
                "src/run.rs:2: fn run() {}",
            ]
        );
        // Отбор среди найденного, переход с выделением совпадения.
        type_in(&mut app, "fn");
        press(&mut app, "enter");
        assert!(app.path.as_ref().unwrap().ends_with("run.rs"));
        assert_eq!(app.cursor_line_column(), (2, 7));
        assert_eq!(app.buffer.selected_text().as_deref(), Some("run"));
        assert!(app.search.is_some());
        // Тот же поиск ещё раз продолжает с прежнего места.
        press(&mut app, "ctrl+l enter");
        wait_picker(&mut app);
        let Some(Dialog::Pick(p)) = &app.dialog else {
            panic!("no list");
        };
        assert_eq!(p.selected, 3);
    }

    #[test]
    fn command_is_found_by_name() {
        let mut app = with_text("a\nb\n");
        press(&mut app, "alt+p");
        type_in(&mut app, "duplicate\n");
        assert_eq!(app.buffer.text(), "a\na\nb\n");
        // `>` в открытии файла ведёт туда же; команд просмотра в правке нет.
        press(&mut app, "ctrl+p");
        type_in(&mut app, ">");
        let Some(Dialog::Pick(p)) = &app.dialog else {
            panic!("no list");
        };
        let has = |name: &str| p.items.iter().any(|i| i.text == name);
        assert!(has("Undo") && !has("Toggle task") && !has("All commands"));
    }

    #[test]
    fn differences_from_the_last_commit_are_found_and_reverted() {
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let done = std::process::Command::new("git")
                .arg("-C")
                .arg(dir.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        let path = dir.path().join("a b.md");
        fs::write(&path, "1\n2\n3\n4\n5\n").unwrap();
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "1"]);
        let wait = |app: &mut App, ready: &dyn Fn(&App) -> bool| {
            for _ in 0..500 {
                app.changes.hurry();
                app.tick(Instant::now());
                draw(app);
                if ready(app) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("git has not answered");
        };
        let mut app = open(Some(path.clone()), None);
        wait(&mut app, &|a| a.changes.is_known());
        press(&mut app, "alt+n");
        assert!(app.message.as_deref().unwrap().contains("No differences"));
        press(&mut app, "down delete");
        type_in(&mut app, "два");
        press(&mut app, "down down down ctrl+x");
        assert_eq!(app.buffer.text(), "1\nдва\n3\n4\n");
        press(&mut app, "ctrl+home alt+n");
        assert_eq!(app.cursor_line_column().0, 2);
        assert_eq!(app.message.as_deref(), Some("Change 1 of 2"));
        press(&mut app, "alt+n");
        assert_eq!(app.cursor_line_column().0, 4);
        press(&mut app, "alt+z");
        assert_eq!(app.buffer.text(), "1\nдва\n3\n4\n5\n");
        press(&mut app, "alt+b alt+z");
        assert_eq!(app.buffer.text(), "1\n2\n3\n4\n5\n");
        assert!(app.changes.hunks().is_empty());
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "1\nдва\n3\n4\n5\n");
        press(&mut app, "ctrl+home alt+z");
        assert!(app.message.as_deref().unwrap().contains("No change on"));
        // Новый коммит: отличий снова нет.
        press(&mut app, "ctrl+s");
        assert_eq!(app.changes.hunks().len(), 1);
        git(&["commit", "-qam", "2"]);
        wait(&mut app, &|a| a.changes.hunks().is_empty());
        // Неотслеживаемый файл.
        let new = dir.path().join("new.md");
        fs::write(&new, "a\n").unwrap();
        let mut app = open(Some(new), None);
        app.tick(Instant::now());
        press(&mut app, "alt+n");
        assert!(app.message.as_deref().unwrap().contains("not in the last"));
    }

    #[test]
    fn tour_is_done_by_using_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("a.md"), "own\n").unwrap();
        let mut app = launch(&root, &dir.path().join("state/vkcode"));
        app.open_path(&root.join("a.md"));
        app.offer_guide();
        press(&mut app, "enter");
        let at = |app: &App| app.guide.as_ref().map(|g| (g.step, g.done));
        assert_eq!(at(&app), Some((0, 0)));
        assert_eq!(app.own_path(), None);
        type_in(&mut app, "x");
        assert_eq!(at(&app), Some((0, 1)));
        for (keys, want) in [
            ("ctrl+s", (0, 2)),
            ("ctrl+u f5", (1, 1)),
            ("f5", (1, 2)),
            ("ctrl+u f4", (2, 1)),
            ("f4", (2, 2)),
            ("ctrl+u ctrl+p", (3, 1)),
            ("esc", (3, 2)),
            // Шаг можно пропустить.
            ("ctrl+u ctrl+u alt+p", (5, 1)),
            ("esc", (5, 2)),
        ] {
            press(&mut app, keys);
            draw(&mut app);
            assert_eq!(at(&app), Some(want), "{keys}");
        }
        // Вкладки примера в запомненном сеансе нет.
        app.emergency_save();
        let mut other = launch(&root, &dir.path().join("state/vkcode"));
        assert_eq!(tab_names(&other), ["[a.md]"]);
        other.finish();
        // Esc переспрашивает; по умолчанию знакомство продолжается.
        press(&mut app, "esc enter");
        assert!(app.guide.is_some());
        type_in(&mut app, "y");
        press(&mut app, "esc down enter");
        assert!(app.guide.is_none() && app.dialog.is_none());
        assert_eq!(tab_names(&app), ["[a.md]"]);
        assert!(app.browser.as_ref().unwrap().shown, "the panel is back");
        assert!(!dir.path().join("state/vkcode/guide").exists());
        // Выход посреди знакомства о примере не спрашивает.
        app.start_guide();
        type_in(&mut app, "z");
        press(&mut app, "ctrl+q");
        assert!(app.should_quit);
        assert_eq!(fs::read_to_string(root.join("a.md")).unwrap(), "own\n");
    }

    /// Программа, запущенная в каталоге, со своим местом для состояния.
    fn launch(root: &Path, state: &Path) -> App {
        let options = Options {
            path: None,
            dir: Some(root.to_owned()),
            mode: Mode::Edit,
            lang: Lang::En,
            encoding: None,
            line: None,
            config: Config::default(),
            config_path: None,
            warnings: Vec::new(),
            state_dir: Some(state.join("recovery")),
        };
        let mut app =
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap();
        draw(&mut app);
        app
    }

    fn tab_names(app: &App) -> Vec<String> {
        (0..app.group_count())
            .map(|g| {
                let name = |t: &tabs::TabTitle| match t.active {
                    true => format!("[{}]", t.name),
                    false => t.name.clone(),
                };
                let names: Vec<_> = app.tab_titles(g).iter().map(name).collect();
                names.join(" ")
            })
            .collect()
    }

    #[test]
    fn tabs_come_back_on_the_next_start() {
        let dir = project();
        let state = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        let mut app = launch(dir.path(), state.path());
        assert!(app.files_focused());
        for name in ["readme.md", "src/main.rs", "src/run.rs"] {
            assert!(app.open_path(&file(name)));
        }
        app.leave_files();
        draw(&mut app);
        press(
            &mut app,
            "down right right ctrl+pageup down end ctrl+\\ ctrl+home",
        );
        let names = tab_names(&app);
        assert_eq!(names, ["readme.md [main.rs] run.rs", "[main.rs]"]);
        app.finish();

        let mut app = launch(dir.path(), state.path());
        assert_eq!(tab_names(&app), names);
        assert_eq!(app.focused_group(), 1);
        assert!(!app.files_focused() && app.dialog.is_none() && !app.is_modified());
        assert_eq!(app.cursor_line_column(), (1, 1));
        press(&mut app, "ctrl+\\");
        assert_eq!(app.cursor_line_column(), (2, 11));
        press(&mut app, "ctrl+pagedown");
        assert_eq!(app.cursor_line_column(), (2, 3));
        app.finish();

        // Файлов больше нет: вкладки пропускаются, пустой половины не остаётся.
        fs::remove_file(file("src/main.rs")).unwrap();
        let mut app = launch(dir.path(), state.path());
        assert_eq!(tab_names(&app), ["readme.md [run.rs]"]);
        // Отказ от восстановления.
        app.finish();
        press(&mut app, "ctrl+w ctrl+w");
        app.values.restore_tabs = false;
        app.restore_session();
        assert_eq!(tab_names(&app), ["[untitled]"]);
        app.values.restore_tabs = true;
        app.restore_session();
        assert_eq!(tab_names(&app), ["readme.md [run.rs]"]);
        // В другом каталоге своё.
        let app = launch(&dir.path().join("src"), state.path());
        assert_eq!(tab_names(&app), ["[untitled]"]);
    }

    #[test]
    fn unsaved_text_is_offered_tab_by_tab_after_a_crash() {
        let dir = project();
        let state = tempfile::tempdir().unwrap();
        let mut app = launch(dir.path(), state.path());
        for name in ["readme.md", "src/main.rs"] {
            assert!(app.open_path(&dir.path().join(name)));
            app.leave_files();
            type_in(&mut app, "my ");
        }
        app.emergency_save().unwrap();
        drop(app);

        let mut app = launch(dir.path(), state.path());
        assert_eq!(tab_names(&app), ["readme.md [main.rs]"]);
        assert!(menu_title(&app).contains("Unsaved changes found"));
        press(&mut app, "enter");
        assert!(app.buffer.text().starts_with("my fn main"));
        press(&mut app, "ctrl+pageup");
        assert!(menu_title(&app).contains("Unsaved changes found"));
        // «Не сейчас»: при возвращении вопрос не повторяется.
        press(&mut app, "down enter ctrl+pagedown");
        assert!(app.dialog.is_none());
        press(&mut app, "ctrl+pageup");
        assert!(app.dialog.is_none());
        assert!(app.buffer.text().starts_with("# Run"));
    }

    #[test]
    fn cursor_jumps_between_brackets() {
        let (_dir, mut app) = with_file("a.rs", "fn f(a: &str) {\n    g(\")\", a);\n}\n");
        assert_eq!(app.bracket_pair(), None);
        press(&mut app, "right right right right right");
        // Курсор за скобкой: пара у той, что перед ним.
        assert_eq!(app.bracket_pair(), Some((4, 12)));
        press(&mut app, "ctrl+]");
        assert_eq!(app.buffer.cursor(), 12);
        press(&mut app, "ctrl+5");
        assert_eq!(app.buffer.cursor(), 4);
        // Скобка в строке не считается, вне скобок переход к открывающей.
        press(&mut app, "down end left left ctrl+]");
        assert_eq!(app.cursor_line_column(), (2, 6));
        press(&mut app, "home ctrl+]");
        assert_eq!(app.cursor_line_column(), (1, 15));
        press(&mut app, "ctrl+home ctrl+]");
        assert!(app.message.is_some());
    }

    #[test]
    fn bold_and_italic_toggle() {
        let mut app = with_text("слово тут");
        press(&mut app, "ctrl+shift+right ctrl+b");
        assert_eq!(app.buffer.text(), "**слово** тут");
        press(&mut app, "alt+i");
        assert_eq!(app.buffer.text(), "***слово*** тут");
        press(&mut app, "ctrl+b");
        assert_eq!(app.buffer.text(), "*слово* тут");
        press(&mut app, "alt+i");
        assert_eq!(app.buffer.text(), "слово тут");
        press(&mut app, "ctrl+z ctrl+z ctrl+z ctrl+z");
        assert!(!app.buffer.is_modified());
    }

    #[test]
    fn bold_without_selection_and_inside_one() {
        let mut app = with_text("");
        press(&mut app, "ctrl+b");
        type_in(&mut app, "x");
        assert_eq!(app.buffer.text(), "**x**");
        let mut app = with_text("");
        press(&mut app, "ctrl+b ctrl+b");
        assert_eq!(app.buffer.text(), "");
        let mut app = with_text("**x**");
        press(&mut app, "ctrl+a ctrl+b");
        assert_eq!(app.buffer.text(), "x");
        let mut app = with_text("   ");
        press(&mut app, "ctrl+a ctrl+b");
        assert_eq!(app.buffer.text(), "   ");
    }

    #[test]
    fn link_insertion() {
        let mut app = with_text("имя");
        press(&mut app, "ctrl+a ctrl+k");
        type_in(&mut app, "url");
        assert_eq!(app.buffer.text(), "[имя](url)");
        let mut app = with_text("https://a.ru");
        press(&mut app, "ctrl+a ctrl+k");
        type_in(&mut app, "имя");
        assert_eq!(app.buffer.text(), "[имя](https://a.ru)");
    }

    // --- Поиск и замена ---

    fn search_for(app: &mut App, key: &str, text: &str) {
        press(app, key);
        press(app, "home");
        for _ in 0..40 {
            press(app, "delete");
        }
        type_in(app, text);
        press(app, "enter");
    }

    #[test]
    fn find_goes_around_in_both_directions() {
        let mut app = with_text("Кот и кот\nКОТ");
        search_for(&mut app, "ctrl+f", "кот");
        assert_eq!(app.buffer.selection(), Some(0..3));
        assert_eq!(app.message.as_deref(), Some("1 of 3"));
        press(&mut app, "f3 f3");
        assert_eq!(app.buffer.selection(), Some(10..13));
        press(&mut app, "f3");
        assert_eq!(app.message.as_deref(), Some("1 of 3 (wrapped)"));
        press(&mut app, "shift+f3");
        assert_eq!(app.message.as_deref(), Some("3 of 3 (wrapped)"));
        press(&mut app, "ctrl+f alt+c enter");
        assert_eq!(app.message.as_deref(), Some("1 of 1 (wrapped)"));
    }

    #[test]
    fn find_options_work_in_russian_layout() {
        let mut app = with_text("a1 a2");
        press(&mut app, "ctrl+f alt+к");
        type_in(&mut app, "a\\d");
        press(&mut app, "enter");
        assert_eq!(app.message.as_deref(), Some("1 of 2"));
        search_for(&mut app, "ctrl+f", "(");
        assert!(matches!(&app.dialog, Some(Dialog::Field(f)) if f.title.contains("unclosed")));
    }

    #[test]
    fn empty_matches_do_not_stop_the_search() {
        let mut app = with_text("a\nb\nc");
        press(&mut app, "ctrl+f alt+r");
        type_in(&mut app, "^");
        press(&mut app, "enter");
        assert_eq!(app.cursor_line_column().0, 1);
        press(&mut app, "f3");
        assert_eq!(app.cursor_line_column().0, 2);
        press(&mut app, "f3 f3");
        assert_eq!(app.cursor_line_column().0, 1);
    }

    #[test]
    fn replace_one_skip_and_rest() {
        let mut app = with_text("a a a a a");
        press(&mut app, "right right");
        search_for(&mut app, "ctrl+r", "a");
        type_in(&mut app, "aa");
        press(&mut app, "enter enter space");
        assert_eq!(app.buffer.text(), "a aa a a a");
        app.handle(Input::Key(Chord::plain(Key::Char('ф'))));
        // Пропущенное не тронуто, первое заменено на втором круге, вставленное нет.
        assert_eq!(app.buffer.text(), "aa aa a aa aa");
        assert_eq!(app.message.as_deref(), Some("Replaced: 4"));
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "a aa a a a");
    }

    #[test]
    fn replace_stops_after_one_circle() {
        let mut app = with_text("x x x");
        press(&mut app, "right right");
        search_for(&mut app, "ctrl+r", "x");
        type_in(&mut app, "xx");
        press(&mut app, "enter enter enter enter");
        assert_eq!(app.buffer.text(), "xx xx xx");
        assert!(app.dialog.is_none());
        assert_eq!(app.message.as_deref(), Some("Replaced: 3"));
    }

    #[test]
    fn replace_with_groups_empty_matches_and_crlf() {
        let mut app = with_text("a=1\r\nb=2\r\n");
        press(&mut app, "ctrl+r alt+r");
        type_in(&mut app, "(\\w)=(\\d)");
        press(&mut app, "enter");
        type_in(&mut app, "$2\\n$1");
        press(&mut app, "enter");
        app.handle(Input::Key(Chord::plain(Key::Char('A'))));
        assert_eq!(app.buffer.text(), "1\r\na\r\n2\r\nb\r\n");

        let mut app = with_text("a\nb");
        press(&mut app, "ctrl+r alt+r");
        type_in(&mut app, "^");
        press(&mut app, "enter");
        type_in(&mut app, "> ");
        press(&mut app, "enter enter enter");
        assert_eq!(app.buffer.text(), "> a\n> b");
        assert!(app.dialog.is_none());
    }

    const MIXED: &str = "cat\r\none\ntwo\r\nlone\rcr\ncat\n";

    #[test]
    fn replacing_all_keeps_mixed_line_ends() {
        let mut app = with_text(MIXED);
        search_for(&mut app, "ctrl+r", "cat");
        type_in(&mut app, "dog");
        press(&mut app, "enter");
        app.handle(Input::Key(Chord::plain(Key::Char('a'))));
        assert_eq!(app.buffer.text(), MIXED.replace("cat", "dog"));
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), MIXED);
    }

    #[test]
    fn replacing_one_keeps_line_ends_of_groups() {
        let mut app = with_text("a\r\nb\nc\n");
        press(&mut app, "ctrl+r alt+r");
        type_in(&mut app, "(a\\s+b)");
        press(&mut app, "enter");
        type_in(&mut app, "<$1>\\n");
        press(&mut app, "enter enter");
        // Группа как в документе, новый перевод строки как у большинства.
        assert_eq!(app.buffer.text(), "<a\r\nb>\n\nc\n");
    }

    #[test]
    fn markup_keeps_mixed_line_ends_of_the_selection() {
        for (keys, new) in [
            ("ctrl+b", format!("**{}**\n", MIXED.trim())),
            ("ctrl+b ctrl+b", MIXED.to_owned()),
            ("alt+i", format!("*{}*\n", MIXED.trim())),
            ("ctrl+k", format!("[{MIXED}]()")),
        ] {
            let mut app = with_text(MIXED);
            press(&mut app, "ctrl+a");
            press(&mut app, keys);
            assert_eq!(app.buffer.text(), new, "{keys}");
        }
    }

    #[test]
    fn replace_reports_nothing_found() {
        let mut app = with_text("a");
        search_for(&mut app, "ctrl+r", "z");
        press(&mut app, "enter");
        assert_eq!(app.message.as_deref(), Some("Not found"));
        assert!(app.dialog.is_none() && !app.is_modified());
    }

    #[test]
    fn preview_search_finds_rendered_text_across_wrapping() {
        let text = format!(
            "{}**найди** меня тут\n\n{}",
            "слово ".repeat(12),
            "x\n\n".repeat(50)
        );
        let mut app = with_text(&text);
        press(&mut app, "f5");
        search_for(&mut app, "ctrl+f", "слово найди меня");
        assert_eq!(app.message.as_deref(), Some("1 of 1"));
        assert!((0..10).any(|row| !app.pane.hits(row).is_empty()));
        search_for(&mut app, "ctrl+f", "**");
        assert_eq!(app.message.as_deref(), Some("Not found"));
        press(&mut app, "esc");
        assert!(app.search.is_none());
    }

    #[test]
    fn preview_search_scrolls_to_matches_and_code() {
        let text = format!("{}```\nцель\n```\n", "x\n\n".repeat(50));
        let mut app = with_text(&text);
        press(&mut app, "f5");
        search_for(&mut app, "ctrl+f", "цель");
        assert!((0..10).any(|row| app.pane.hits(row).iter().any(|(_, current)| *current)));
    }

    // --- Просмотр: выбор, ссылки, оглавление ---

    #[test]
    fn checkbox_is_toggled_from_preview() {
        let text = format!("{}- [ ] дело\r\n- [X] ещё\r\n", "x\r\n\r\n".repeat(30));
        let mut app = with_text(&text);
        press(&mut app, "f5 end tab space");
        assert!(app.buffer.text().contains("- [x] дело\r\n"));
        let top = app.pane.source_at_top();
        press(&mut app, "tab space");
        assert!(app.buffer.text().ends_with("- [ ] ещё\r\n"));
        assert_eq!(app.pane.source_at_top(), top, "the screen does not move");
        press(&mut app, "space");
        assert!(app.buffer.text().ends_with("- [x] ещё\r\n"));
        press(&mut app, "f5 ctrl+z ctrl+z ctrl+z");
        assert_eq!(app.buffer.text(), text);
    }

    #[test]
    fn scrollbar_is_clicked_and_dragged() {
        let text: String = (0..100).map(|i| format!("абзац {i}\n\n")).collect();
        let mut app = with_text(&text);
        press(&mut app, "f5");
        let bar = TextArea {
            x: 44,
            y: 1,
            width: 1,
            height: 10,
        };
        app.set_bar(Some(bar));
        let top = |app: &App| app.pane.position().0;
        mouse(&mut app, DOWN, 44, 10);
        assert_eq!(app.pane.percent(), Some(100));
        // Протягивание идёт за мышью и за пределами полосы.
        mouse(&mut app, DRAG, 20, 1);
        assert_eq!(top(&app), 0);
        mouse(&mut app, DRAG, 0, 6);
        assert!((80..120).contains(&top(&app)), "{}", top(&app));
        mouse(&mut app, UP, 0, 6);
        let before = top(&app);
        mouse(&mut app, DRAG, 44, 1);
        assert_eq!(top(&app), before, "no longer dragged");
        // Рядом с полосой: обычное нажатие.
        mouse(&mut app, DOWN, 43, 1);
        assert_eq!(top(&app), before);
        // Под окнами полоса не работает.
        press(&mut app, "f1");
        mouse(&mut app, DOWN, 44, 1);
        assert_eq!(top(&app), before);
        press(&mut app, "esc f5");
        mouse(&mut app, DOWN, 44, 1);
        assert_eq!(app.mode, Mode::Edit);
        assert!(!app.bar_drag);
    }

    /// Документ с консолью, в которой обычная оболочка.
    #[cfg(unix)]
    fn with_console(dir: &Path) -> App {
        let options = Options {
            path: Some(dir.join("a.md")),
            dir: None,
            mode: Mode::Edit,
            lang: Lang::En,
            encoding: None,
            line: None,
            config: Config::default(),
            config_path: Some(dir.join("config.toml")),
            warnings: Vec::new(),
            state_dir: None,
        };
        fs::write(dir.join("a.md"), "текст\n").unwrap();
        let mut app =
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap();
        app.values.console_shell = "/bin/sh".into();
        let divider = TextArea {
            x: 0,
            y: 11,
            width: 60,
            height: 1,
        };
        app.prepare_console(
            shell::Place::Bottom,
            Some(shell::Split {
                whole: TextArea {
                    x: 0,
                    y: 1,
                    width: 60,
                    height: 20,
                },
                divider,
                title: divider,
                console: TextArea {
                    x: 0,
                    y: 12,
                    width: 60,
                    height: 9,
                },
            }),
        );
        draw(&mut app);
        app
    }

    #[cfg(unix)]
    fn console_shows(app: &mut App, text: &str) {
        let start = std::time::Instant::now();
        loop {
            app.tick(Instant::now());
            let console = app.console(shell::Place::Bottom).expect("console is open");
            if console.screen().screen().contents().contains(text) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn until_closed(app: &mut App) {
        let start = std::time::Instant::now();
        while app.has_console() {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            app.tick(Instant::now());
        }
    }

    #[cfg(unix)]
    #[test]
    fn console_gets_keys_and_gives_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        assert!(app.console_focused());
        // Всё, кроме F7, уходит оболочке: и буквы, и вставка, и Ctrl+S с Ctrl+Q
        // (они останавливают и возобновляют вывод, а программу не сохраняют и
        // не закрывают).
        type_in(&mut app, "pwd");
        press(&mut app, "ctrl+s ctrl+q enter");
        assert!(!app.should_quit);
        app.handle(Input::Paste {
            // Кавычки внутри слова: ждём вывода, а не набранной команды.
            text: "echo встав''ка\n".into(),
            continued: false,
        });
        console_shows(&mut app, "вставка");
        let real = dir.path().canonicalize().unwrap();
        let shown = app
            .console(shell::Place::Bottom)
            .unwrap()
            .screen()
            .screen()
            .contents();
        assert!(shown.contains(real.to_str().unwrap()), "{shown}");
        assert_eq!(app.buffer.text(), "текст\n");
        assert!(!app.is_modified());
        // F7: к документу, консоль остаётся.
        press(&mut app, "f7");
        assert!(!app.console_focused() && app.has_console());
        type_in(&mut app, "x");
        assert_eq!(app.buffer.text(), "xтекст\n");
        press(&mut app, "f7");
        assert!(app.console_focused());
        // В просмотре консоль та же.
        press(&mut app, "f7 f5");
        assert!(app.has_console() && app.mode == Mode::View);
        press(&mut app, "shift+f7");
        assert!(!app.has_console() && !app.console_focused());
    }

    #[cfg(unix)]
    #[test]
    fn programs_in_the_console_copy_to_the_clipboard() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        app.console_paste("printf '\\033]52;c;0LrQvtC0\\007'; echo гото''во\n");
        console_shows(&mut app, "готово");
        app.tick(Instant::now());
        assert_eq!(app.clipboard.get().as_deref(), Some("код"));
        assert_eq!(app.message.as_deref(), Some("Copied"));
    }

    #[cfg(unix)]
    #[test]
    fn ctrl_v_pastes_at_the_prompt_and_goes_to_full_screen_programs() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        app.clipboard.set("echo встав''лено").unwrap();
        press(&mut app, "ctrl+v enter");
        console_shows(&mut app, "вставлено");
        // Буфер без текста: клавиша уходит программе.
        app.console_paste("stty raw -echo; echo гото''во; cat -v\n");
        console_shows(&mut app, "готово");
        app.clipboard.set("").unwrap();
        press(&mut app, "ctrl+v");
        console_shows(&mut app, "^V");
        press(&mut app, "shift+f7 f7");
        // Полноэкранной программе она уходит и при буфере с текстом.
        app.console_paste("stty raw -echo; printf '\\033[?1049hэк''ран '; cat -v\n");
        console_shows(&mut app, "экран");
        app.clipboard.set("текст").unwrap();
        press(&mut app, "ctrl+v");
        console_shows(&mut app, "экран ^V");
        press(&mut app, "ctrl+shift+v");
        console_shows(&mut app, "экран ^VM-Q");
    }

    #[cfg(unix)]
    #[test]
    fn console_output_is_copied_with_the_mouse() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        app.handle(Input::Paste {
            text: "echo вы''вод\n".into(),
            continued: false,
        });
        console_shows(&mut app, "вывод");
        let contents = app
            .console(shell::Place::Bottom)
            .unwrap()
            .screen()
            .screen()
            .contents();
        let row = contents.lines().position(|l| l.ends_with("вывод")).unwrap() as u16;
        let line = contents.lines().nth(row as usize).unwrap();
        let col = line[..line.find("вывод").unwrap()].chars().count() as u16;
        // Консоль начинается с колонки 0 и строки 12.
        mouse(&mut app, DOWN, col, 12 + row);
        mouse(&mut app, DRAG, col + 5, 12 + row);
        mouse(&mut app, UP, col + 5, 12 + row);
        assert_eq!(app.message.as_deref(), Some("Copied"));
        assert_eq!(app.clipboard.get().as_deref(), Some("вывод"));
        // Ctrl+Shift+C копирует выделенное, Ctrl+Shift+V вставляет в консоль, а
        // Ctrl+C уходит оболочке.
        app.clipboard.set("иное").unwrap();
        press(&mut app, "ctrl+shift+c");
        assert_eq!(app.clipboard.get().as_deref(), Some("вывод"));
        app.clipboard.set("echo встав''лено").unwrap();
        press(&mut app, "ctrl+shift+v enter");
        console_shows(&mut app, "вставлено");
        press(&mut app, "ctrl+c");
        assert_eq!(app.clipboard.get().as_deref(), Some("echo встав''лено"));
        // Щелчок без протягивания ничего не копирует.
        app.clipboard.set("прежнее").unwrap();
        mouse(&mut app, DOWN, 2, 12);
        mouse(&mut app, UP, 2, 12);
        assert_eq!(app.clipboard.get().as_deref(), Some("прежнее"));
        assert!(app.console_focused());
    }

    #[cfg(unix)]
    #[test]
    fn console_links_are_opened_with_a_click() {
        let dir = tempfile::tempdir().unwrap();
        let link = |url, text| format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\\r\n");
        let output = [
            "\x1b[2J\x1b[H".to_owned(),
            link("https://a.ru/x", "схема"),
            link("file:///etc/passwd", "файл"),
            "https://b.ru/y готово\r\n".to_owned(),
        ];
        fs::write(dir.path().join("out"), output.concat()).unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        app.handle(Input::Paste {
            text: "cat out\n".into(),
            continued: false,
        });
        console_shows(&mut app, "готово");
        // Вывод стёр набранное и начинается с первой строки консоли.
        let urls = || URLS.with_borrow(Vec::clone);
        mouse(&mut app, DOWN, 2, 12);
        assert!(urls().is_empty());
        mouse(&mut app, UP, 2, 12);
        assert_eq!(urls(), ["https://a.ru/x"]);
        assert_eq!(app.message.as_deref(), Some("Opening: https://a.ru/x"));
        assert!(app.console_focused());
        // Другие схемы не открываются, мимо ссылки ничего не происходит.
        click(&mut app, 1, 13);
        assert_eq!(
            app.message.as_deref(),
            Some("This kind of link is not opened")
        );
        click(&mut app, 30, 12);
        assert_eq!(urls().len(), 1);
        // Адрес, написанный в тексте.
        click(&mut app, 3, 14);
        assert_eq!(urls()[1..], ["https://b.ru/y"]);
        // Протягивание по ссылке копирует текст без меток и её не открывает.
        mouse(&mut app, DOWN, 0, 12);
        mouse(&mut app, DRAG, 5, 12);
        mouse(&mut app, UP, 5, 12);
        assert_eq!(app.clipboard.get().as_deref(), Some("схема"));
        assert_eq!(urls().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn exit_closes_the_console() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        type_in(&mut app, "exit");
        press(&mut app, "enter");
        until_closed(&mut app);
        assert_eq!(app.message.as_deref(), Some("The console is closed"));
        type_in(&mut app, "y");
        assert_eq!(app.buffer.text(), "yтекст\n");
    }

    #[cfg(unix)]
    #[test]
    fn console_is_resized_and_clicked_with_the_mouse() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7 f7");
        assert_eq!(app.console_share(shell::Place::Bottom), 50);
        // Граница: строка 11. Тянем вверх, консоль растёт.
        mouse(&mut app, DOWN, 30, 11);
        mouse(&mut app, DRAG, 30, 5);
        assert_eq!(app.console_share(shell::Place::Bottom), 80);
        mouse(&mut app, DRAG, 30, 0);
        assert_eq!(
            app.console_share(shell::Place::Bottom),
            90,
            "the document keeps its share"
        );
        mouse(&mut app, DRAG, 30, 30);
        assert_eq!(app.console_share(shell::Place::Bottom), 10);
        mouse(&mut app, DRAG, 30, 17);
        mouse(&mut app, UP, 30, 17);
        assert_eq!(app.console_share(shell::Place::Bottom), 20);
        let saved = fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert_eq!(saved.trim(), "[console]\nheight = 20");
        // Щелчок в консоли передаёт ей ввод, в документе возвращает.
        assert!(!app.console_focused());
        mouse(&mut app, DOWN, 5, 15);
        assert!(app.console_focused());
        mouse(&mut app, UP, 5, 15);
        mouse(&mut app, DOWN, 8, 3);
        assert!(!app.console_focused());
        // Колесо над консолью прокручивает её, а не документ.
        let long: String = (0..100).map(|i| format!("строка {i}\n")).collect();
        app.buffer = Buffer::new(&long);
        mouse(&mut app, MouseEventKind::ScrollDown, 5, 15);
        assert_eq!(app.view.top.line, 0);
        mouse(&mut app, MouseEventKind::ScrollDown, 5, 3);
        assert_eq!(app.view.top.line, 3, "above it is the document");
    }

    /// Правая консоль на месте, как её ставит отрисовка: граница в колонке
    /// 30, название в строке 1, консоль ниже.
    #[cfg(unix)]
    fn place_side(app: &mut App) {
        app.prepare_console(
            shell::Place::Side,
            Some(shell::Split {
                whole: TextArea {
                    x: 0,
                    y: 1,
                    width: 60,
                    height: 20,
                },
                divider: TextArea {
                    x: 30,
                    y: 1,
                    width: 1,
                    height: 20,
                },
                title: TextArea {
                    x: 31,
                    y: 1,
                    width: 29,
                    height: 1,
                },
                console: TextArea {
                    x: 31,
                    y: 2,
                    width: 29,
                    height: 19,
                },
            }),
        );
    }

    #[cfg(unix)]
    #[test]
    fn side_console_is_separate_from_the_bottom_one() {
        use shell::Place::{Bottom, Side};
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "ctrl+f7");
        assert!(app.has(Side) && !app.has(Bottom));
        assert_eq!(app.console_focus(), Some(Side));
        type_in(&mut app, "echo справа");
        press(&mut app, "enter");
        // F7 из правой открывает нижнюю, Ctrl+F7 возвращает в правую.
        press(&mut app, "f7");
        assert_eq!(app.console_focus(), Some(Bottom));
        assert!(app.has(Side));
        press(&mut app, "ctrl+f7");
        assert_eq!(app.console_focus(), Some(Side));
        let shown = |app: &App, place| {
            app.console(place)
                .unwrap()
                .screen()
                .screen()
                .contents()
                .contains("справа")
        };
        let start = std::time::Instant::now();
        while !shown(&app, Side) {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!shown(&app, Bottom), "each console has its own shell");
        // Своя клавиша возвращает к документу.
        press(&mut app, "ctrl+f7");
        assert!(!app.console_focused());
        type_in(&mut app, "y");
        assert_eq!(app.buffer.text(), "yтекст\n");
        // Shift+F7 вне консолей закрывает нижнюю, в консоли закрывает её.
        press(&mut app, "shift+f7");
        assert!(!app.has(Bottom) && app.has(Side));
        press(&mut app, "f7 ctrl+f7 shift+f7");
        assert!(app.has(Bottom) && !app.has(Side));
        assert!(!app.console_focused());
        // exit закрывает правую консоль.
        press(&mut app, "ctrl+f7");
        type_in(&mut app, "exit");
        press(&mut app, "enter");
        let start = std::time::Instant::now();
        while app.has(Side) {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(20));
            app.tick(Instant::now());
        }
        assert!(app.has(Bottom) && !app.console_focused());
    }

    #[cfg(unix)]
    #[test]
    fn side_console_is_resized_and_clicked_with_the_mouse() {
        use shell::Place::Side;
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        place_side(&mut app);
        press(&mut app, "ctrl+f7 ctrl+f7");
        assert_eq!(app.console_share(Side), 50);
        // Граница: колонка 30. Влево: консоль шире.
        mouse(&mut app, DOWN, 30, 5);
        mouse(&mut app, DRAG, 11, 5);
        assert_eq!(app.console_share(Side), 80);
        mouse(&mut app, DRAG, 0, 5);
        assert_eq!(app.console_share(Side), 90, "the document keeps its share");
        mouse(&mut app, DRAG, 59, 5);
        assert_eq!(app.console_share(Side), 10);
        mouse(&mut app, DRAG, 41, 5);
        mouse(&mut app, UP, 41, 5);
        assert_eq!(app.console_share(Side), 30);
        let saved = fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert_eq!(saved.trim(), "[console]\nwidth = 30");
        // Щелчок по названию или в консоли передаёт ей ввод, в документе
        // возвращает.
        assert!(!app.console_focused());
        mouse(&mut app, DOWN, 40, 1);
        assert_eq!(app.console_focus(), Some(Side));
        mouse(&mut app, DOWN, 5, 3);
        assert!(!app.console_focused());
        mouse(&mut app, DOWN, 40, 10);
        mouse(&mut app, UP, 40, 10);
        assert_eq!(app.console_focus(), Some(Side));
    }

    #[cfg(unix)]
    #[test]
    fn changes_are_taken_while_a_console_has_the_input() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        let path = dir.path().join("a.md");
        let later = |seconds| Instant::now() + Duration::from_secs(seconds);
        for (step, key) in [(1, "f7"), (2, "ctrl+f7")] {
            press(&mut app, key);
            assert!(app.console_focused());
            let text = format!("от {key}\n");
            fs::write(&path, &text).unwrap();
            app.tick(later(3 * step));
            assert!(app.dialog.is_none(), "{key}");
            assert_eq!(app.buffer.text(), text);
            press(&mut app, key);
            assert!(!app.console_focused());
        }
        // В тексте по-прежнему вопрос.
        fs::write(&path, "в тексте\n").unwrap();
        app.tick(later(9));
        assert_eq!(menu_title(&app), Lang::En.strings().changed_on_disk);
    }

    #[cfg(unix)]
    #[test]
    fn console_and_file_panel_share_the_focus() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        press(&mut app, "f7");
        press(&mut app, "f7 f4");
        assert!(app.files_focused() && !app.console_focused());
        press(&mut app, "f7");
        assert!(app.console_focused() && !app.files_focused());
        // Из консоли F4 уходит оболочке.
        press(&mut app, "f4");
        assert!(app.console_focused());
    }

    #[cfg(unix)]
    #[test]
    fn missing_shell_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = with_console(dir.path());
        // Пустая строка: оболочка по умолчанию.
        app.values.console_shell = String::new();
        press(&mut app, "f7");
        assert!(app.has_console());
        press(&mut app, "shift+f7");
        app.values.console_shell = "/nonexistent/shell".into();
        press(&mut app, "f7");
        until_closed(&mut app);
        assert!(app.message.is_some() && !app.console_focused());
    }

    /// Буфер обмена, который не может писать в системный.
    #[derive(Default)]
    struct Broken;

    impl Clipboard for Broken {
        fn set(&mut self, _: &str) -> Result<(), String> {
            Err("busy".into())
        }

        fn get(&mut self) -> Option<String> {
            None
        }
    }

    #[test]
    fn preview_text_is_picked_and_copied() {
        let mut app = with_text("# Заголовок\n\nпервый абзац\n\n[ссылка](https://a.ru) после\n");
        press(&mut app, "f5");
        // Строки: заголовок, черта, пусто, абзац, пусто, ссылка.
        mouse(&mut app, DOWN, 1 + 7, 1 + 3);
        mouse(&mut app, DRAG, 1 + 12, 1 + 3);
        mouse(&mut app, UP, 1 + 12, 1 + 3);
        assert_eq!(app.message.as_deref(), Some("Copied"));
        assert_eq!(app.clipboard.get().as_deref(), Some("абзац"));
        // Ctrl+C копирует то же; Esc снимает выделение.
        app.clipboard.set("другое").unwrap();
        press(&mut app, "ctrl+c");
        assert_eq!(app.clipboard.get().as_deref(), Some("абзац"));
        press(&mut app, "esc ctrl+c");
        assert_eq!(
            app.message.as_deref(),
            Some(Lang::En.strings().select_first)
        );
        // Выделение, начатое на ссылке, её не открывает.
        let before = URLS.with_borrow(Vec::len);
        mouse(&mut app, DOWN, 1, 1 + 5);
        mouse(&mut app, DRAG, 1 + 16, 1 + 5);
        mouse(&mut app, UP, 1 + 16, 1 + 5);
        assert_eq!(URLS.with_borrow(Vec::len), before);
        assert_eq!(app.clipboard.get().as_deref(), Some("ссылка после"));
        // Щелчок по ссылке открывает её.
        click(&mut app, 2, 1 + 5);
        assert_eq!(URLS.with_borrow(Vec::len), before + 1);
    }

    #[test]
    fn terminal_style_copy_and_paste_keys_work_in_the_editor() {
        let mut app = with_text("раз\nдва\n");
        press(&mut app, "ctrl+shift+c");
        assert_eq!(app.clipboard.get().as_deref(), Some("раз\n"));
        press(&mut app, "down ctrl+shift+v");
        assert_eq!(app.buffer.text(), "раз\nраз\nдва\n");
        // В русской раскладке так же.
        let mods = crate::key::Mods {
            ctrl: true,
            shift: true,
            ..crate::key::Mods::NONE
        };
        app.handle(Input::Key(Chord::shortcut('М', mods)));
        assert_eq!(app.buffer.text(), "раз\nраз\nраз\nдва\n");
    }

    #[test]
    fn failed_system_clipboard_is_reported() {
        let mut app = with_text("строка\n");
        app.clipboard = Box::<Broken>::default();
        press(&mut app, "ctrl+c");
        let message = app.message.as_deref().unwrap();
        assert!(message.starts_with("Copied inside the program only") && message.ends_with("busy"));
    }

    #[test]
    fn mouse_toggles_a_checkbox_in_preview() {
        let mut app = with_text("текст\n\n- [ ] дело\n");
        press(&mut app, "f5");
        click(&mut app, 10, 1);
        assert!(!app.is_modified());
        // Срабатывает щелчок, а не нажатие: с нажатия может начаться выделение.
        mouse(&mut app, DOWN, 1, 3);
        assert!(!app.is_modified());
        mouse(&mut app, UP, 1, 3);
        assert_eq!(app.buffer.text(), "текст\n\n- [x] дело\n");
        // Протянули с чекбокса: это выделение, чекбокс тот же.
        mouse(&mut app, DOWN, 1, 3);
        mouse(&mut app, DRAG, 8, 3);
        mouse(&mut app, UP, 8, 3);
        assert_eq!(app.buffer.text(), "текст\n\n- [x] дело\n");
    }

    #[test]
    fn web_links_go_to_the_system_and_others_do_not() {
        let mut app = with_text("[a](https://a.ru) [b](file:///etc/passwd) [c](run.sh)");
        press(&mut app, "f5 tab enter");
        URLS.with_borrow(|u| assert_eq!(*u, ["https://a.ru"]));
        press(&mut app, "tab enter");
        press(&mut app, "tab enter");
        assert!(app.message.as_deref().unwrap().contains("not opened"));
        URLS.with_borrow(|u| assert_eq!(u.len(), 1));
        press(&mut app, "space");
        assert!(!app.is_modified());
    }

    #[test]
    fn anchors_and_back() {
        let chapters: String = (0..40)
            .map(|i| format!("## Глава {i}\n\nтекст\n\n"))
            .collect();
        let mut app = with_text(&format!("[туда](#глава-30) [нет](#нет)\n\n{chapters}"));
        press(&mut app, "f5");
        let before = app.pane.source_at_top();
        press(&mut app, "tab enter");
        assert_eq!(app.pane.visible()[0].spans[0].text, "Глава 30");
        press(&mut app, "alt+left");
        assert_eq!(app.pane.source_at_top(), before);
        press(&mut app, "alt+left");
        assert_eq!(app.message.as_deref(), Some("Nowhere to go back"));
        press(&mut app, "tab tab enter");
        assert_eq!(app.message.as_deref(), Some("No such section"));
        press(&mut app, "tab enter f5");
        assert!(
            app.buffer
                .line(app.cursor_line_column().0 - 1)
                .contains("30")
        );
    }

    #[test]
    fn links_between_files() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        fs::write(&a, "[b](b.md#два) [нет](none.md)").unwrap();
        fs::write(&b, format!("# Один\n\n{}## Два\n", "x\n\n".repeat(30))).unwrap();
        let mut app = open(Some(a.clone()), None);
        press(&mut app, "f5 tab enter");
        assert_eq!(app.path.as_ref(), Some(&b));
        assert!(
            app.pane
                .visible()
                .iter()
                .any(|l| l.spans.iter().any(|s| s.text == "Два"))
        );
        press(&mut app, "alt+left");
        assert_eq!(app.path.as_ref(), Some(&a));
        press(&mut app, "tab tab enter");
        assert!(app.message.as_deref().unwrap().contains("no such file"));
        assert!(!dir.path().join("none.md").exists());
        assert_eq!(app.path.as_ref(), Some(&a));
    }

    #[test]
    fn other_files_open_in_tabs_and_keep_edits() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        fs::write(&a, "[b](b.md)").unwrap();
        fs::write(&b, "текст").unwrap();
        let mut app = open(Some(a.clone()), None);
        assert!(!app.tab_bar_shown());
        press(&mut app, "ctrl+end");
        type_in(&mut app, "!");
        press(&mut app, "f5 tab enter");
        assert_eq!(app.path.as_ref(), Some(&b));
        assert!(app.dialog.is_none());
        assert!(app.tab_bar_shown());
        let titles: Vec<_> = app
            .tab_titles(0)
            .into_iter()
            .map(|t| (t.name, t.modified, t.active))
            .collect();
        assert_eq!(
            titles,
            [("a.md".into(), true, false), ("b.md".into(), false, true)]
        );
        press(&mut app, "f5");
        type_in(&mut app, "z");
        press(&mut app, "f5 alt+left");
        assert_eq!(app.path.as_ref(), Some(&a));
        assert_eq!(app.buffer.text(), "[b](b.md)!");
        // Выход спрашивает о каждом изменённом файле по очереди.
        let ask = Lang::En.strings().ask_quit;
        press(&mut app, "ctrl+q");
        assert_eq!(menu_title(&app), ask);
        press(&mut app, "enter");
        assert_eq!(fs::read_to_string(&a).unwrap(), "[b](b.md)!");
        assert!(!app.should_quit);
        assert_eq!(app.path.as_ref(), Some(&b));
        assert_eq!(menu_title(&app), ask);
        press(&mut app, "down enter");
        assert!(app.should_quit);
        assert_eq!(fs::read_to_string(&b).unwrap(), "текст", "discarded");
    }

    #[test]
    fn closing_tabs_and_quitting_can_be_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.md"), dir.path().join("b.md"));
        fs::write(&a, "[b](b.md)").unwrap();
        fs::write(&b, "текст").unwrap();
        let mut app = open(Some(a.clone()), None);
        press(&mut app, "f5 tab enter f5");
        type_in(&mut app, "z");
        // Отказ от выхода: всё остаётся.
        press(&mut app, "ctrl+q esc");
        assert!(!app.should_quit && app.is_modified());
        // Ctrl+W спрашивает; без сохранения вкладка закрывается.
        press(&mut app, "ctrl+w");
        assert_eq!(menu_title(&app), Lang::En.strings().ask_quit);
        press(&mut app, "down enter");
        assert_eq!(app.path.as_ref(), Some(&a));
        assert_eq!(app.tab_titles(0).len(), 1);
        assert_eq!(fs::read_to_string(&b).unwrap(), "текст");
        // Последняя вкладка: остаётся пустой документ.
        press(&mut app, "ctrl+w");
        assert_eq!(
            (app.path.as_ref(), app.buffer.text()),
            (None, String::new())
        );
        press(&mut app, "ctrl+q");
        assert!(app.should_quit);
    }

    #[test]
    fn one_file_in_two_halves_shares_the_text() {
        let mut app = with_text("один\nдва\n");
        press(&mut app, "ctrl+end");
        press(&mut app, "ctrl+\\");
        assert_eq!((app.group_count(), app.focused_group()), (2, 1));
        // Тот же курсор, своя прокрутка.
        assert_eq!(app.buffer.cursor(), app.buffer.len());
        press(&mut app, "ctrl+home");
        type_in(&mut app, "Х");
        press(&mut app, "ctrl+\\");
        assert_eq!(app.focused_group(), 0);
        assert_eq!(app.buffer.text(), "Ходин\nдва\n");
        // Свой курсор: на том же номере символа, правки другой половины его не
        // сдвигают.
        assert_eq!(app.buffer.cursor(), 9, "own cursor");
        // Отмена общая: правка сделана в другой половине.
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "один\nдва\n");
        type_in(&mut app, "!");
        // Закрыть один из видов можно без вопросов, текст остаётся.
        press(&mut app, "ctrl+w");
        assert!(app.dialog.is_none());
        assert_eq!(app.group_count(), 1);
        assert_eq!(app.buffer.text(), "!один\nдва\n");
        assert!(app.is_modified());
        // Тот же файл открывается в другой половине, а не второй раз в этой.
        press(&mut app, "ctrl+\\ ctrl+\\");
        assert_eq!(app.tab_titles(0).len(), 1);
        assert_eq!(app.tab_titles(1).len(), 1);
    }

    #[test]
    fn tabs_are_switched_in_turn() {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = ["a.md", "b.md", "c.md"]
            .iter()
            .map(|n| {
                let p = dir.path().join(n);
                fs::write(&p, *n).unwrap();
                p
            })
            .collect();
        let mut app = open(Some(paths[0].clone()), None);
        for p in &paths[1..] {
            assert!(app.open_path(p));
        }
        assert_eq!(app.path.as_ref(), Some(&paths[2]));
        press(&mut app, "ctrl+pagedown");
        assert_eq!(app.path.as_ref(), Some(&paths[0]));
        press(&mut app, "alt+pageup alt+pageup");
        assert_eq!(app.path.as_ref(), Some(&paths[1]));
        // Уже открытый файл не открывается второй раз.
        assert!(app.open_path(&dir.path().join(".").join("c.md")));
        assert_eq!(app.tab_titles(0).len(), 3);
        assert_eq!(app.path.as_ref(), Some(&paths[2]));
        assert!(!app.open_path(&dir.path().join("нет.md")));
        assert_eq!(app.tab_titles(0).len(), 3);
    }

    #[test]
    fn outline_works_in_both_modes() {
        let chapters: String = (0..40)
            .map(|i| format!("## Глава {i}\n\nтекст\n\n"))
            .collect();
        let mut app = with_text(&chapters);
        press(&mut app, "ctrl+t pagedown enter");
        assert_eq!(app.cursor_line_column().0, 41);
        press(&mut app, "ctrl+t down enter");
        assert_eq!(
            app.cursor_line_column().0,
            45,
            "opens at the current heading"
        );
        press(&mut app, "f5 ctrl+t end enter f5");
        assert_eq!(app.cursor_line_column().0, 157);
        let mut app = with_text("текст");
        press(&mut app, "ctrl+t");
        assert!(app.dialog.is_none() && app.message.is_some());
    }

    // --- Защита данных ---

    struct Session {
        dir: tempfile::TempDir,
        path: PathBuf,
        now: Instant,
        config: Config,
    }

    impl Session {
        fn new(text: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("a.md");
            fs::write(&path, text).unwrap();
            Self {
                dir,
                path,
                now: Instant::now(),
                config: Config::default(),
            }
        }

        fn open(&self) -> App {
            let options = Options {
                path: Some(self.path.clone()),
                dir: None,
                mode: Mode::Edit,
                lang: Lang::En,
                encoding: None,
                line: None,
                config: self.config.clone(),
                config_path: None,
                warnings: Vec::new(),
                state_dir: Some(self.state()),
            };
            let mut app =
                App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap();
            draw(&mut app);
            app
        }

        fn state(&self) -> PathBuf {
            self.dir.path().join("state")
        }

        /// Место резервной копии.
        fn backup(&self) -> PathBuf {
            let real = self.path.canonicalize().unwrap();
            crate::backup::file(&self.dir.path().join("backups"), &real)
        }

        fn copies(&self) -> usize {
            fs::read_dir(self.state()).map_or(0, Iterator::count)
        }

        /// Проходит столько секунд, по одной.
        fn pass(&mut self, app: &mut App, seconds: u64) {
            for _ in 0..seconds {
                self.now += Duration::from_secs(1);
                app.tick(self.now);
                draw(app);
            }
        }

        fn disk(&self) -> String {
            fs::read_to_string(&self.path).unwrap()
        }
    }

    #[test]
    fn lost_session_is_restored() {
        let mut s = Session::new("старое\n");
        let mut app = s.open();
        type_in(&mut app, "правка ");
        s.pass(&mut app, 8);
        // Фоновая запись могла ещё не закончиться.
        app.emergency_save().unwrap();
        drop(app);

        let mut app = s.open();
        assert!(menu_title(&app).contains("Unsaved changes found"));
        assert!(!menu_title(&app).contains("changed since"));
        press(&mut app, "enter");
        assert_eq!(app.buffer.text(), "правка старое\n");
        assert!(app.is_modified());
        assert_eq!(s.disk(), "старое\n", "restoring does not write the file");
        assert_eq!(s.copies(), 2, "own copy and lock, the old ones are gone");
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "старое\n");
        press(&mut app, "ctrl+y ctrl+s");
        s.pass(&mut app, 1);
        assert_eq!(s.disk(), "правка старое\n");
        assert_eq!(s.copies(), 0);
        app.finish();
        assert!(s.open().dialog.is_none());
    }

    /// Копию правок получает каждая изменённая вкладка, а штатный выход их
    /// все убирает.
    #[test]
    fn every_tab_keeps_its_unsaved_text() {
        let s = Session::new("первый\n");
        let b = s.dir.path().join("b.md");
        fs::write(&b, "второй\n").unwrap();
        let mut app = s.open();
        type_in(&mut app, "1");
        // Уходя в фон, вкладка записывает копию сразу.
        assert!(app.open_path(&b));
        let recs = || {
            fs::read_dir(s.state())
                .unwrap()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "rec"))
                .count()
        };
        assert_eq!(recs(), 1);
        type_in(&mut app, "2");
        assert!(app.emergency_save().is_some());
        assert_eq!(recs(), 2);
        drop(app);

        // Каждая копия предлагается при открытии своего файла.
        let mut app = s.open();
        assert!(menu_title(&app).contains("Unsaved changes found"));
        press(&mut app, "enter");
        assert_eq!(app.buffer.text(), "1первый\n");
        assert!(app.open_path(&b));
        assert!(menu_title(&app).contains("Unsaved changes found"));
        press(&mut app, "enter");
        assert_eq!(app.buffer.text(), "2второй\n");
        app.finish();
        assert_eq!(recs(), 0);
    }

    #[test]
    fn postponed_and_dropped_copies() {
        let s = Session::new("старое\n");
        let mut app = s.open();
        type_in(&mut app, "x");
        app.emergency_save().unwrap();
        drop(app);
        fs::write(&s.path, "чужое\n").unwrap();
        let mut app = s.open();
        assert!(menu_title(&app).contains("changed since"));
        press(&mut app, "down enter");
        assert_eq!(app.buffer.text(), "чужое\n");
        app.finish();
        drop(app);
        let mut app = s.open();
        assert!(app.dialog.is_some(), "offered again");
        press(&mut app, "down down enter");
        assert_eq!(s.copies(), 0);
        assert_eq!(app.buffer.text(), "чужое\n");
    }

    #[test]
    fn restored_text_keeps_encoding_and_line_ends() {
        let s = Session::new("");
        let cp866 = Format::of(Enc::Cp866);
        fs::write(
            &s.path,
            encoding::encode("Обычный текст\r\nзаметки\r\n", cp866).unwrap(),
        )
        .unwrap();
        let mut app = s.open();
        type_in(&mut app, "Ж");
        app.emergency_save().unwrap();
        drop(app);
        let mut app = s.open();
        press(&mut app, "enter ctrl+s");
        let want = encoding::encode("ЖОбычный текст\r\nзаметки\r\n", cp866).unwrap();
        assert_eq!(fs::read(&s.path).unwrap(), want);
    }

    #[test]
    fn two_windows_do_not_steal_each_others_copies() {
        let mut s = Session::new("текст\n");
        let mut first = s.open();
        type_in(&mut first, "x");
        first.emergency_save().unwrap();
        let mut second = s.open();
        assert!(second.dialog.is_none());
        assert!(
            second
                .message
                .as_deref()
                .unwrap()
                .contains("Another window")
        );
        second.finish();
        assert_eq!(s.copies(), 2, "the copy of the first window is intact");
        press(&mut first, "ctrl+z");
        s.pass(&mut first, 1);
        assert_eq!(s.copies(), 0);
    }

    #[test]
    fn foreign_change_is_reported_and_can_be_taken() {
        let mut s = Session::new("а\nб\nв\n");
        let mut app = s.open();
        press(&mut app, "down");
        type_in(&mut app, "моё ");
        fs::write(&s.path, "чужое\nб\r\nв\n").unwrap();
        s.pass(&mut app, 3);
        assert!(menu_title(&app).contains("another program"));
        press(&mut app, "down enter");
        assert_eq!(app.buffer.text(), "чужое\nб\r\nв\n");
        assert!(!app.is_modified());
        assert_eq!(app.cursor_line_column().0, 2);
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "а\nмоё б\nв\n", "reload can be undone");
        s.pass(&mut app, 5);
        assert!(app.dialog.is_none());
    }

    #[test]
    fn foreign_change_is_not_overwritten_silently() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        type_in(&mut app, "моё ");
        fs::write(&s.path, "чужое, длиннее\n").unwrap();
        press(&mut app, "ctrl+s");
        assert!(menu_title(&app).contains("another program"));
        press(&mut app, "enter");
        assert_eq!(s.disk(), "чужое, длиннее\n", "cancel is the default");
        s.pass(&mut app, 3);
        press(&mut app, "esc");
        assert!(app.is_modified(), "own version is kept as unsaved");
        s.pass(&mut app, 5);
        assert!(app.dialog.is_none(), "asked once");
        press(&mut app, "ctrl+s");
        assert_eq!(s.disk(), "моё а\n");
        let backup = s.backup();
        assert_eq!(fs::read_to_string(backup).unwrap(), "чужое, длиннее\n");
    }

    fn focus(app: &mut App, focus: bool) {
        app.handle(Input::Focus(focus));
        draw(app);
    }

    #[test]
    fn background_changes_are_taken_by_themselves() {
        let lines: String = (0..100).map(|i| format!("строка {i}\n")).collect();
        let mut s = Session::new(&lines);
        let mut app = s.open();
        mouse(&mut app, MouseEventKind::ScrollDown, 5, 5);
        let top = app.view.top;
        focus(&mut app, false);
        for text in ["раз\n", "два, длиннее\n"] {
            fs::write(&s.path, format!("{lines}{text}")).unwrap();
            s.pass(&mut app, 3);
            assert!(app.dialog.is_none() && !app.is_modified());
            assert!(app.buffer.text().ends_with(text));
            assert!(app.message.as_deref().unwrap().contains("reloaded"));
        }
        assert_eq!(app.view.top, top, "the scroll position stays");
        // Изменение перед самым возвращением тоже фоновое.
        fs::write(&s.path, "три\n").unwrap();
        focus(&mut app, true);
        assert!(app.dialog.is_none());
        assert_eq!(app.buffer.text(), "три\n");
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), lines, "all reloads are one step");
        // В фокусе по-прежнему вопрос.
        press(&mut app, "ctrl+y");
        fs::write(&s.path, "четыре\n").unwrap();
        s.pass(&mut app, 3);
        assert_eq!(menu_title(&app), Lang::En.strings().changed_on_disk);
        assert_eq!(app.buffer.text(), "три\n");
    }

    #[test]
    fn inactive_tabs_follow_the_disk_without_questions() {
        let mut s = Session::new("а\n");
        let other = s.dir.path().join("b.md");
        fs::write(&other, "другой\n").unwrap();
        let mut app = s.open();
        assert!(app.open_path(&other));
        type_in(&mut app, "x");
        // Пока вкладка не выбрана, она обновляется сама.
        fs::write(&s.path, "чужое\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none() && app.message.is_none());
        assert_eq!(app.buffer.text(), "xдругой\n");
        let mut texts = Vec::new();
        app.each_file(|app| texts.push(app.buffer.text()));
        assert_eq!(texts, ["xдругой\n", "чужое\n"]);
        // Изменение перед самым переходом тоже берётся без вопроса.
        fs::write(&s.path, "чужое, длиннее\n").unwrap();
        press(&mut app, "ctrl+pagedown");
        assert_eq!(app.buffer.text(), "чужое, длиннее\n");
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none() && !app.is_modified());
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "а\n", "the reload can be undone");
        // Свои правки в неактивной вкладке не теряются: о них спрашивают.
        press(&mut app, "ctrl+pagedown");
        fs::write(&s.path, "третье\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none());
        press(&mut app, "ctrl+pagedown");
        assert_eq!(app.buffer.text(), "а\n");
        s.pass(&mut app, 3);
        assert_eq!(menu_title(&app), Lang::En.strings().changed_on_both_sides);
    }

    #[test]
    fn own_edits_are_never_replaced_in_the_background() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        type_in(&mut app, "моё ");
        focus(&mut app, false);
        fs::write(&s.path, "чужое\n").unwrap();
        s.pass(&mut app, 3);
        // Вопрос только в тексте: ждёт возвращения.
        assert!(app.dialog.is_none());
        assert_eq!(app.buffer.text(), "моё а\n");
        focus(&mut app, true);
        assert_eq!(menu_title(&app), Lang::En.strings().changed_on_both_sides);
        assert_eq!(app.buffer.text(), "моё а\n");
        // Оставили свою версию: и следующее чужое изменение не берётся само.
        press(&mut app, "enter");
        press(&mut app, "ctrl+z");
        assert!(!app.buffer.is_modified());
        focus(&mut app, false);
        fs::write(&s.path, "чужое, длиннее\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none());
        assert_eq!(app.buffer.text(), "а\n");
        focus(&mut app, true);
        assert!(app.dialog.is_some());
        press(&mut app, "down enter");
        assert_eq!(app.buffer.text(), "чужое, длиннее\n");
        // Выбранная, но не записанная кодировка тоже правка.
        app.act(Action::SetFormat(Format::of(Enc::Cp1251)));
        fs::write(&s.path, "ещё\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_some());
    }

    #[test]
    fn changes_are_taken_while_the_file_panel_has_the_input() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        press(&mut app, "f4");
        assert!(app.files_focused());
        fs::write(&s.path, "чужое\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none() && !app.is_modified());
        assert_eq!(app.buffer.text(), "чужое\n");
        assert!(app.message.as_deref().unwrap().contains("reloaded"));
        // Со своими правками вопрос ждёт возвращения в текст.
        press(&mut app, "esc");
        type_in(&mut app, "моё ");
        press(&mut app, "f4");
        fs::write(&s.path, "третье\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none());
        assert_eq!(app.buffer.text(), "моё чужое\n");
        press(&mut app, "esc");
        s.pass(&mut app, 3);
        assert_eq!(menu_title(&app), Lang::En.strings().changed_on_both_sides);
    }

    #[test]
    fn file_replaced_through_deletion_is_taken_too() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        focus(&mut app, false);
        fs::remove_file(&s.path).unwrap();
        s.pass(&mut app, 3);
        assert!(app.is_modified() && app.buffer.text() == "а\n");
        fs::write(&s.path, "новое\n").unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none() && !app.is_modified());
        assert_eq!(app.buffer.text(), "новое\n");
    }

    #[test]
    fn chosen_encoding_is_used_for_rereading() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        let koi = |text| encoding::encode(text, Format::of(Enc::Koi8R)).unwrap();
        fs::write(&s.path, koi("ПРИВЕТ\n")).unwrap();
        app.act(Action::Reload(Enc::Koi8R));
        focus(&mut app, false);
        // Определение выбрало бы другую кодировку.
        fs::write(&s.path, koi("аб\n")).unwrap();
        assert_ne!(encoding::decode(&koi("аб\n"), None).text, "аб\n");
        s.pass(&mut app, 3);
        assert_eq!(app.buffer.text(), "аб\n");
    }

    #[test]
    fn preview_follows_background_changes() {
        let mut s = Session::new("# Раз\n");
        let mut app = s.open();
        press(&mut app, "f5");
        focus(&mut app, false);
        fs::write(&s.path, "# Другое\n").unwrap();
        s.pass(&mut app, 3);
        let shown: String = app.pane.visible()[0]
            .spans
            .iter()
            .map(|s| &*s.text)
            .collect();
        assert_eq!(shown, "Другое");
    }

    #[test]
    fn another_spelling_of_the_path_does_not_skip_checks() {
        let mut s = Session::new("а\n");
        let root = s.dir.path().to_owned();
        fs::create_dir(root.join("sub")).unwrap();
        let aliases = [
            root.join("sub").join("..").join("a.md"),
            #[cfg(unix)]
            root.join("link.md"),
        ];
        #[cfg(unix)]
        std::os::unix::fs::symlink(&s.path, root.join("link.md")).unwrap();
        for alias in aliases {
            fs::write(&s.path, "а\n").unwrap();
            let mut app = s.open();
            type_in(&mut app, "x");
            fs::write(&s.path, "чужое, длиннее\n").unwrap();
            let alias = alias.to_str().unwrap();
            app.submit(Ask::SavePath(Then::Stay), alias.into());
            assert_eq!(
                menu_title(&app),
                Lang::En.strings().changed_on_disk,
                "{alias}"
            );
            assert_eq!(s.disk(), "чужое, длиннее\n");
            app.finish();

            // Повреждённый файл тоже не записывается без вопроса.
            fs::write(&s.path, b"\xef\xbb\xbfabc\xff").unwrap();
            let mut app = s.open();
            type_in(&mut app, "x");
            app.submit(Ask::SavePath(Then::Stay), alias.into());
            assert_eq!(menu_title(&app), Lang::En.strings().ask_lossy, "{alias}");
            app.finish();

            // Когда спрашивать не о чем, файл просто сохраняется.
            fs::write(&s.path, "а\n").unwrap();
            let mut app = s.open();
            type_in(&mut app, "x");
            app.submit(Ask::SavePath(Then::Stay), alias.into());
            assert!(app.dialog.is_none() && !app.is_modified(), "{alias}");
            assert_eq!(s.disk(), "xа\n");
            s.pass(&mut app, 3);
            assert!(app.dialog.is_none(), "own save is not a foreign change");
            app.finish();
        }
    }

    /// Каталог с документами, открытый в панели.
    fn in_directory(dir: &Path) -> App {
        fs::create_dir(dir.join("sub")).unwrap();
        fs::write(dir.join("a.md"), "первый\n").unwrap();
        fs::write(dir.join("b.md"), "второй\n").unwrap();
        fs::write(dir.join("sub").join("c.md"), "третий\n").unwrap();
        let options = Options {
            path: None,
            dir: Some(dir.to_owned()),
            mode: Mode::Edit,
            lang: Lang::En,
            encoding: None,
            line: None,
            config: Config::default(),
            config_path: Some(dir.join("cfg").join("config.toml")),
            warnings: Vec::new(),
            state_dir: None,
        };
        let mut app =
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap();
        app.prepare_files(Some(PANEL), PANEL.width, false, 100);
        draw(&mut app);
        app
    }

    const PANEL: TextArea = TextArea {
        x: 0,
        y: 1,
        width: 4,
        height: 10,
    };

    fn chosen(app: &App) -> String {
        let tree = &app.browser.as_ref().unwrap().tree;
        tree.selected().unwrap().name.clone()
    }

    #[test]
    fn file_is_chosen_in_the_panel() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        assert!(app.files_focused() && !app.is_modified());
        assert_eq!(chosen(&app), "sub");
        // Печать в панели ищет имя, а не правит текст.
        type_in(&mut app, "b");
        assert_eq!(chosen(&app), "b.md");
        press(&mut app, "ctrl+x ctrl+v ctrl+b ctrl+z ctrl+r");
        app.handle(Input::Paste {
            text: "x".into(),
            continued: false,
        });
        assert!(!app.is_modified() && app.dialog.is_none());
        press(&mut app, "enter");
        assert!(!app.files_focused());
        assert_eq!(app.buffer.text(), "второй\n");
        assert_eq!(app.path, Some(dir.path().join("b.md")));
        // Обратно в панель: выбран открытый файл.
        press(&mut app, "f4");
        assert!(app.files_focused());
        press(&mut app, "home down right right enter");
        assert_eq!(app.buffer.text(), "третий\n");
        // Тот же файл открывать незачем, курсор на месте.
        press(&mut app, "end ctrl+o enter");
        assert!(!app.files_focused());
        assert_eq!(app.cursor_line_column(), (1, 7));
        press(&mut app, "f4 f4");
        assert!(!app.files_focused() && !app.browser.as_ref().unwrap().shown);
    }

    #[test]
    fn panel_opens_files_in_tabs() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        type_in(&mut app, "a");
        press(&mut app, "enter");
        type_in(&mut app, "x");
        press(&mut app, "f4 down enter");
        assert!(app.dialog.is_none());
        assert_eq!(app.buffer.text(), "второй\n");
        assert_eq!(
            app.tab_titles(0).len(),
            2,
            "the empty document was replaced"
        );
        press(&mut app, "ctrl+pageup");
        assert_eq!(app.buffer.text(), "xпервый\n");
        // Уже открытый файл из панели: его вкладка.
        press(&mut app, "ctrl+pagedown f4 up enter");
        assert_eq!(app.buffer.text(), "xпервый\n");
        assert_eq!(app.tab_titles(0).len(), 2);
        press(&mut app, "ctrl+w");
        assert_eq!(menu_title(&app), Lang::En.strings().ask_quit);
        press(&mut app, "enter");
        let saved = fs::read_to_string(dir.path().join("a.md")).unwrap();
        assert_eq!(saved, "xпервый\n");
        assert_eq!(app.buffer.text(), "второй\n");
        assert_eq!(app.tab_titles(0).len(), 1);
    }

    #[test]
    fn panel_starts_in_the_directory_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "").unwrap();
        fs::write(dir.path().join("b.md"), "").unwrap();
        let mut app = open(Some(dir.path().join("b.md")), None);
        assert!(app.browser.is_none());
        press(&mut app, "ctrl+o");
        assert_eq!(app.browser.as_ref().unwrap().tree.root(), dir.path());
        assert_eq!(chosen(&app), "b.md");
        press(&mut app, "esc");
        type_in(&mut app, "y");
        assert_eq!(app.buffer.text(), "y");
        // Команды текста из панели сначала возвращают к нему.
        press(&mut app, "ctrl+o ctrl+f");
        assert!(!app.files_focused() && matches!(app.dialog, Some(Dialog::Field(_))));
    }

    fn field_text(app: &App) -> (String, usize) {
        match &app.dialog {
            Some(Dialog::Field(f)) => (f.text.clone(), f.cursor),
            other => panic!("expected a field, got {other:?}"),
        }
    }

    #[test]
    fn panel_creates_files_and_directories() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        assert_eq!(chosen(&app), "sub");
        // В выбранный каталог; курсор перед готовым расширением.
        press(&mut app, "ctrl+n");
        assert_eq!(field_text(&app), (".md".into(), 0));
        type_in(&mut app, "новый\n");
        let created = dir.path().join("sub").join("новый.md");
        assert!(created.is_file());
        assert_eq!(app.path, Some(created));
        assert!(!app.files_focused() && app.message.as_deref() == Some("Created: новый.md"));
        // Рядом с выбранным файлом, каталог по разделителю в конце.
        press(&mut app, "f4");
        type_in(&mut app, "a");
        press(&mut app, "ctrl+n end backspace backspace backspace");
        assert_eq!(chosen(&app), "a.md");
        type_in(&mut app, "заметки/\n");
        assert!(dir.path().join("заметки").is_dir());
        assert_eq!(chosen(&app), "заметки");
        assert!(app.files_focused(), "a directory is not opened");
        // Ошибки ничего не трогают.
        for (name, reason) in [
            ("a.md", "this name is already taken"),
            ("x/y", "a name without directories"),
            ("..", "are taken"),
            ("", "the name is empty"),
        ] {
            type_in(&mut app, "a");
            press(&mut app, "ctrl+n end backspace backspace backspace");
            type_in(&mut app, &format!("{name}\n"));
            let message = app.message.clone().unwrap();
            assert!(
                message.starts_with("Failed: ") && message.contains(reason),
                "{message}"
            );
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("a.md")).unwrap(),
            "первый\n"
        );
        press(&mut app, "ctrl+n esc");
        assert!(app.dialog.is_none());
    }

    #[test]
    fn panel_renames_and_the_open_file_follows() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "right down enter");
        assert_eq!(app.path, Some(dir.path().join("sub").join("c.md")));
        type_in(&mut app, "x");
        // F2 в панели переименовывает, а не сохраняет; курсор перед расширением.
        press(&mut app, "f4 left f2");
        assert_eq!(chosen(&app), "sub");
        assert_eq!(field_text(&app), ("sub".into(), 3));
        press(&mut app, "backspace backspace backspace");
        type_in(&mut app, "раздел\n");
        let moved = dir.path().join("раздел").join("c.md");
        assert_eq!(app.path, Some(moved.clone()));
        assert_eq!(chosen(&app), "раздел");
        assert_eq!(app.message.as_deref(), Some("Renamed: раздел"));
        press(&mut app, "ctrl+s");
        assert_eq!(fs::read_to_string(&moved).unwrap(), "xтретий\n");
        assert!(!dir.path().join("sub").exists());
        // Чужое имя не занимается.
        type_in(&mut app, "a");
        press(&mut app, "f2");
        assert_eq!(field_text(&app), ("a.md".into(), 1));
        press(&mut app, "home delete");
        type_in(&mut app, "b\n");
        assert!(app.message.as_deref().unwrap().contains("already taken"));
        assert_eq!(
            fs::read_to_string(dir.path().join("b.md")).unwrap(),
            "второй\n"
        );
        // У `..` нет действий.
        press(&mut app, "home f2 delete ctrl+n");
        assert!(
            matches!(&app.dialog, Some(Dialog::Field(f)) if f.ask == Ask::NewName(dir.path().to_owned()))
        );
    }

    #[test]
    fn panel_deletes_after_asking() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        type_in(&mut app, "a");
        press(&mut app, "enter");
        assert_eq!(app.path, Some(dir.path().join("a.md")));
        press(&mut app, "f4 delete");
        assert_eq!(menu_title(&app), "Delete the file «a.md»?");
        // По умолчанию отмена.
        press(&mut app, "enter");
        assert!(dir.path().join("a.md").is_file());
        press(&mut app, "delete down");
        let Some(Dialog::Menu(menu)) = &app.dialog else {
            panic!()
        };
        let path = dir.path().join("a.md");
        assert_eq!(
            menu.items[1].1,
            Action::Delete {
                path: path.clone(),
                trash: true
            }
        );
        // Корзину тест не трогает: удаление насовсем, как после отказа корзины.
        app.dialog = None;
        app.act(Action::Delete {
            path: path.clone(),
            trash: false,
        });
        assert!(!path.exists());
        assert_eq!(app.message.as_deref(), Some("Deleted: a.md"));
        assert!(
            app.is_modified(),
            "the text of the open file stays and can be saved"
        );
        assert_ne!(chosen(&app), "a.md");
        // Каталог удаляется со всем содержимым.
        press(&mut app, "home down delete");
        assert_eq!(
            menu_title(&app),
            "Delete the directory with all its contents «sub»?"
        );
        app.dialog = None;
        app.act(Action::Delete {
            path: dir.path().join("sub"),
            trash: false,
        });
        assert!(!dir.path().join("sub").exists());
        app.act(Action::Delete {
            path: dir.path().join("sub"),
            trash: false,
        });
        assert!(app.message.as_deref().unwrap().starts_with("Failed: "));
    }

    #[test]
    fn new_file_is_saved_in_the_shown_directory() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "esc");
        type_in(&mut app, "новый");
        press(&mut app, "ctrl+s enter");
        assert!(app.message.as_deref().unwrap().contains("is a directory"));
        press(&mut app, "ctrl+s");
        type_in(&mut app, "n.md");
        press(&mut app, "enter");
        let saved = fs::read_to_string(dir.path().join("n.md")).unwrap();
        assert_eq!(saved, "новый");
    }

    #[test]
    fn mouse_works_in_the_panel() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "esc");
        // Строки: корень, `..`, sub, a.md, b.md.
        mouse(&mut app, DOWN, 1, 4);
        assert_eq!(app.buffer.text(), "первый\n");
        assert!(!app.files_focused());
        mouse(&mut app, DOWN, 1, 3);
        assert!(app.files_focused());
        mouse(&mut app, MouseEventKind::ScrollDown, 1, 4);
        assert_eq!(app.buffer.cursor(), 0);
        mouse(&mut app, DOWN, 6, 1);
        assert!(!app.files_focused());
        assert_eq!(app.cursor_line_column(), (1, 3));
        // Протягивание из текста панель не задевает.
        mouse(&mut app, DRAG, 1, 4);
        assert!(!app.files_focused());
    }

    #[test]
    fn right_click_in_the_panel_copies_a_path() {
        const RIGHT: MouseEventKind = MouseEventKind::Down(MouseButton::Right);
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "right esc");
        // Строки: корень, `..`, sub, c.md, a.md, b.md.
        mouse(&mut app, RIGHT, 1, 4);
        assert!(app.files_focused() && app.path.is_none(), "nothing opened");
        assert_eq!((menu_title(&app), chosen(&app).as_str()), ("c.md", "c.md"));
        press(&mut app, "enter");
        let short = Path::new("sub").join("c.md").display().to_string();
        assert_eq!(app.clipboard.get(), Some(short));
        assert_eq!(app.message.as_deref(), Some("Copied"));
        // Второй пункт мышью, на каталоге.
        mouse(&mut app, RIGHT, 1, 3);
        app.set_menu_rows(Some((
            TextArea {
                x: 2,
                y: 4,
                width: 20,
                height: 2,
            },
            0,
        )));
        click(&mut app, 5, 5);
        assert!(app.dialog.is_none());
        let full = dir.path().join("sub").display().to_string();
        assert_eq!(app.clipboard.get(), Some(full));
        // Нажатие мимо закрывает меню и больше ничего не делает, а правое
        // открывает его на другом файле.
        mouse(&mut app, RIGHT, 1, 5);
        mouse(&mut app, RIGHT, 1, 6);
        assert_eq!(menu_title(&app), "b.md");
        click(&mut app, 1, 8);
        assert!(app.dialog.is_none() && app.path.is_none());
        // У корня, `..` и пустого места меню нет.
        for row in [1, 2, 9] {
            mouse(&mut app, RIGHT, 1, row);
            assert!(app.dialog.is_none(), "{row}");
        }
    }

    #[test]
    fn panel_border_is_dragged_and_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "esc");
        // Граница: последняя колонка панели.
        mouse(&mut app, DOWN, 3, 5);
        assert!(!app.files_focused() && app.path.is_none());
        for (column, width) in [(40, 41), (2, 16), (99, 70), (34, 35)] {
            mouse(&mut app, DRAG, column, 5);
            assert_eq!(app.values.files_width, width, "{column}");
            assert_ne!(app.panel_place(100), browse::PanelPlace::Full);
        }
        mouse(&mut app, UP, 34, 5);
        let config = dir.path().join("cfg").join("config.toml");
        let text = fs::read_to_string(config).unwrap();
        assert!(text.contains("width = 35"), "{text}");
        mouse(&mut app, DRAG, 50, 5);
        assert_eq!(app.values.files_width, 35, "no longer dragged");
    }

    #[test]
    fn preview_clicks_count_from_the_panel() {
        let mut app = with_text("- [ ] дело\n");
        press(&mut app, "f5");
        app.prepare_files(None, 20, false, 100);
        click(&mut app, 1, 1);
        assert!(!app.is_modified());
        click(&mut app, 21, 1);
        assert_eq!(app.buffer.text(), "- [x] дело\n");
    }

    #[test]
    fn settings_apply_at_once_and_can_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "esc f9 right");
        assert_eq!(app.lang, Lang::Ru);
        press(&mut app, "down right down right down space down left");
        assert_eq!(app.theme, Theme::LIGHT);
        assert_eq!(app.view.settings.tab_width, 5);
        assert!(!app.view.settings.wrap && !app.view.settings.line_numbers);
        press(&mut app, "esc");
        assert_eq!(app.theme, Theme::DARK);
        assert_eq!(app.view.settings, crate::view::Settings::default());
        assert!(!dir.path().join("cfg").exists());
        assert!(!app.is_modified());
    }

    #[test]
    fn settings_are_saved_to_the_config() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        let path = dir.path().join("cfg").join("config.toml");
        press(&mut app, "f9 down right enter");
        assert!(app.dialog.is_none());
        assert!(app.message.as_deref().unwrap().contains("config.toml"));
        assert_eq!(
            fs::read_to_string(&path).unwrap().trim(),
            "theme = \"light\""
        );
        press(&mut app, "f9 enter");
        assert!(app.message.is_none(), "nothing to save");
        // Испорченный файл не переписывается.
        fs::write(&path, "[oops").unwrap();
        press(&mut app, "f9 down right enter");
        assert!(app.message.as_deref().unwrap().contains("by hand"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "[oops");
        // Следующая после светлой: действует до конца сеанса.
        let next = Theme::named("vscode-dark").unwrap();
        assert_eq!(app.theme, next, "works until the end of the session");
    }

    #[test]
    fn other_files_are_shown_as_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let text = "# раз\n\n- [ ] дело\n[a](b.md)\n";
        let shown = |app: &App| -> Vec<String> {
            let lines = app.pane.visible().iter();
            let text = |l: &crate::preview::Line| l.spans.iter().map(|s| &*s.text).collect();
            lines.map(text).collect()
        };
        for name in ["a.txt", "LICENSE", "a.log"] {
            let path = dir.path().join(name);
            fs::write(&path, text).unwrap();
            let mut app = open(Some(path), None);
            press(&mut app, "f5");
            assert_eq!(shown(&app).join("\n") + "\n", text, "{name}");
            // Отмечать, выбирать и оглавлять нечего.
            press(&mut app, "tab space ctrl+t");
            assert!(!app.is_modified() && app.dialog.is_none());
            search_for(&mut app, "ctrl+f", "дело");
            assert_eq!(app.message.as_deref(), Some("1 of 1"));
            press(&mut app, "f5");
            assert_eq!(app.buffer.text(), text);
        }
        // Тот же текст под именем Markdown оформляется.
        let mut app = open(Some(dir.path().join("a.txt")), None);
        press(&mut app, "f5");
        let md = dir.path().join("A.MD");
        app.submit(Ask::SavePath(Then::Stay), md.to_str().unwrap().into());
        draw(&mut app);
        assert!(shown(&app)[0] == "раз" && !shown(&app).join("").contains("[ ]"));
        press(&mut app, "ctrl+t");
        assert!(app.dialog.is_some());
        // И безымянный документ тоже.
        let mut app = with_text(text);
        press(&mut app, "f5");
        assert_eq!(shown(&app)[0], "раз");
    }

    #[test]
    fn source_files_have_no_preview() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| dir.path().join(name);
        for name in ["a.rs", "b.py", "c.ini"] {
            fs::write(file(name), "раз\nдва\nцель\n").unwrap();
        }
        fs::write(file("a.md"), "# раз\n").unwrap();
        let mut app = open(Some(file("a.rs")), None);
        for key in ["f5", "ctrl+e"] {
            press(&mut app, key);
            assert_eq!(app.mode, Mode::Edit);
            assert!(app.message.is_none(), "nothing happens");
        }
        // В списке команд переключения тоже нет.
        let offered = |app: &mut App| {
            app.ask_command();
            let Some(Dialog::Pick(p)) = app.dialog.take() else {
                panic!("no command list")
            };
            let toggle = crate::picker::Pick::Command(Command::ToggleMode);
            p.items.iter().any(|i| i.pick == toggle)
        };
        assert!(!offered(&mut app));

        // Код, открытый из просмотра, открывается в правке, а текст в просмотре
        // остаётся в нём.
        assert!(app.open_path(&file("a.md")));
        press(&mut app, "f5");
        assert_eq!(app.mode, Mode::View);
        assert!(offered(&mut app));
        assert!(app.open_path(&file("b.py")));
        assert_eq!(app.mode, Mode::Edit);
        app.goto_line(3);
        assert_eq!(app.cursor_line_column(), (3, 1));
        assert!(app.open_path(&file("a.md")));
        assert_eq!(app.mode, Mode::View);
        // И уже открытый файл во второй половине.
        press(&mut app, "ctrl+\\");
        assert_eq!((app.group_count(), app.mode), (2, Mode::View));
        assert!(app.open_path(&file("a.rs")));
        assert_eq!(app.mode, Mode::Edit);
    }

    #[test]
    fn a_text_that_becomes_source_leaves_the_preview() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        fs::write(&path, "раз\n").unwrap();
        let mut app = open(Some(path.clone()), None);
        press(&mut app, "f5");
        app.rename_entry(&path, "a.py");
        assert_eq!(app.mode, Mode::Edit);
        app.rename_entry(&dir.path().join("a.py"), "a.txt");
        press(&mut app, "f5");
        assert_eq!(app.mode, Mode::View);
        let source = dir.path().join("b.rs");
        app.submit(Ask::SavePath(Then::Stay), source.to_str().unwrap().into());
        assert_eq!(app.mode, Mode::Edit);
        assert!(app.message.as_deref().unwrap().contains("b.rs"), "saved");
    }

    #[test]
    fn view_option_opens_source_for_editing() {
        let dir = tempfile::tempdir().unwrap();
        let start = |name: &str| {
            let path = dir.path().join(name);
            fs::write(&path, "раз\nдва\n").unwrap();
            let options = Options {
                path: Some(path),
                dir: None,
                mode: Mode::View,
                lang: Lang::En,
                encoding: None,
                line: Some(2),
                config: Config::default(),
                config_path: None,
                warnings: Vec::new(),
                state_dir: None,
            };
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap()
        };
        assert_eq!(start("a.txt").mode, Mode::View);
        let app = start("a.rs");
        assert_eq!((app.mode, app.cursor_line_column()), (Mode::Edit, (2, 1)));
        assert!(app.message.is_none());
    }

    #[test]
    fn mode_switch_keeps_the_place_in_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let text: String = (0..200).map(|i| format!("строка {i}\n\n")).collect();
        fs::write(&path, &text).unwrap();
        let mut app = open(Some(path), None);
        app.goto_line(101);
        draw(&mut app);
        let top = app.view.top.line;
        press(&mut app, "f5");
        let src = app.pane.source_at_top();
        assert_eq!(app.buffer.line_of(app.buffer.pos_of_byte(src)), top);
        press(&mut app, "down f5");
        assert_eq!(app.view.top.line, top + 1, "blank lines count too");
    }

    #[test]
    fn line_numbers_key_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        let path = dir.path().join("cfg").join("config.toml");
        fs::create_dir(dir.path().join("cfg")).unwrap();
        let text = "# моё\n[editor]\nwrap = false # так\nline_numbers = true # номера\n";
        fs::write(&path, text).unwrap();
        // Клавиша действует и из панели, и в просмотре.
        assert!(app.files_focused());
        press(&mut app, "f6");
        assert!(app.files_focused() && !app.view.settings.line_numbers);
        assert_eq!(app.message.as_deref(), Some("Line numbers: no"));
        let hidden = text.replace("numbers = true", "numbers = false");
        assert_eq!(fs::read_to_string(&path).unwrap(), hidden);
        let saved = crate::config::parse(&hidden).0;
        assert!(!saved.editor.line_numbers, "the next session starts so");
        press(&mut app, "esc f5 f6");
        assert_eq!(app.message.as_deref(), Some("Line numbers: yes"));
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        // В диалоге то же значение, и Esc его не отменяет.
        press(&mut app, "f6 f9 esc");
        assert!(!app.view.settings.line_numbers);
        assert!(!app.is_modified());
        // Не записалось: действует, но об этом сказано.
        fs::write(&path, "[oops").unwrap();
        press(&mut app, "f6");
        assert!(app.view.settings.line_numbers);
        assert!(app.message.as_deref().unwrap().contains("by hand"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "[oops");
        app.config_path = None;
        press(&mut app, "f6");
        assert!(!app.view.settings.line_numbers);
        assert!(app.message.as_deref().unwrap().contains("No place"));
    }

    #[test]
    fn settings_file_is_created_and_opened() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        press(&mut app, "f9 end enter");
        assert!(app.path.as_ref().unwrap().ends_with("config.toml"));
        assert!(app.buffer.text().contains("[keys]"));
        assert!(!app.files_focused() && !app.is_modified());
    }

    #[test]
    fn autosave_and_panel_settings_work_live() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        fs::write(dir.path().join("x.png"), "").unwrap();
        press(&mut app, "f9 end up up up up up right");
        assert!(!app.values.files_git, "git is switched off");
        press(&mut app, "right up up right");
        let tree = &app.browser.as_ref().unwrap().tree;
        assert!(tree.visible().any(|(row, _)| row.name == "x.png"));
        press(&mut app, "up up right");
        assert_eq!(app.autosave, Some(Duration::from_secs(5)));
        press(&mut app, "down right");
        assert_eq!(app.autosave, Some(Duration::from_secs(10)));
    }

    #[test]
    fn narrow_screens_give_the_panel_everything_or_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = in_directory(dir.path());
        use browse::PanelPlace::*;
        assert_eq!(app.panel_place(100), Side(30));
        assert_eq!(app.panel_place(60), Side(30));
        assert_eq!(app.panel_place(59), Full);
        press(&mut app, "esc");
        assert_eq!(app.panel_place(59), Hidden);
        assert_eq!(app.panel_place(100), Side(30));
    }

    #[test]
    fn own_saves_touching_and_deleting() {
        let mut s = Session::new("а\n");
        let mut app = s.open();
        for _ in 0..3 {
            type_in(&mut app, "x");
            press(&mut app, "ctrl+s");
            s.pass(&mut app, 3);
            assert!(app.dialog.is_none(), "own save is not a foreign change");
        }
        fs::write(&s.path, s.disk()).unwrap();
        s.pass(&mut app, 3);
        assert!(app.dialog.is_none(), "same content is not a change");
        fs::remove_file(&s.path).unwrap();
        s.pass(&mut app, 3);
        assert!(app.is_modified() && app.message.as_deref().unwrap().contains("deleted"));
        press(&mut app, "ctrl+s");
        assert_eq!(s.disk(), "xxxа\n");
    }

    #[test]
    fn backup_is_made_once_per_session() {
        let mut s = Session::new("первое");
        let backup = s.backup();
        let mut app = s.open();
        press(&mut app, "ctrl+s");
        assert!(!backup.exists(), "nothing changed, nothing to back up");
        type_in(&mut app, "1");
        press(&mut app, "ctrl+s");
        type_in(&mut app, "2");
        press(&mut app, "ctrl+s");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "первое");
        assert!(!s.dir.path().join("a.md.bak").exists());
        // Штатный выход убирает копию сеанса.
        app.finish();
        assert!(!backup.exists());
        // Аварийное завершение без правок её оставляет.
        let mut app = s.open();
        type_in(&mut app, "3");
        press(&mut app, "ctrl+s");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "12первое");
        assert_eq!(app.emergency_save(), None);
        assert!(backup.exists());
        // Чужая копия не удаляется: ни прежняя, ни переписанная после нас.
        let mut app = s.open();
        app.finish();
        assert!(backup.exists(), "a copy from an earlier session stays");
        let mut app = s.open();
        type_in(&mut app, "4");
        press(&mut app, "ctrl+s");
        fs::write(&backup, "чужое").unwrap();
        app.finish();
        assert_eq!(fs::read_to_string(&backup).unwrap(), "чужое");
        fs::remove_file(&backup).unwrap();
        s.config.backup = false;
        let mut app = s.open();
        type_in(&mut app, "5");
        press(&mut app, "ctrl+s");
        assert!(!backup.exists());
    }

    #[test]
    fn failed_backup_is_reported_but_text_is_saved() {
        let s = Session::new("а");
        fs::create_dir_all(s.backup()).unwrap();
        let mut app = s.open();
        type_in(&mut app, "x");
        press(&mut app, "ctrl+s");
        assert_eq!(s.disk(), "xа");
        assert!(app.message.as_deref().unwrap().contains("no backup copy"));
    }

    #[cfg(unix)]
    #[test]
    fn backup_is_private_and_does_not_follow_links() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let s = Session::new("тайна");
        fs::set_permissions(&s.path, fs::Permissions::from_mode(0o644)).unwrap();
        let (backup, victim) = (s.backup(), s.dir.path().join("victim"));
        fs::write(&victim, "не трогать").unwrap();
        fs::create_dir(backup.parent().unwrap()).unwrap();
        symlink(&victim, &backup).unwrap();
        let mut app = s.open();
        type_in(&mut app, "x");
        press(&mut app, "ctrl+s");
        assert_eq!(fs::read_to_string(&victim).unwrap(), "не трогать");
        let meta = fs::symlink_metadata(&backup).unwrap();
        assert!(meta.is_file());
        assert_eq!(meta.mode() & 0o777, 0o600);
    }

    #[test]
    fn autosave_waits_for_a_pause() {
        let mut s = Session::new("а");
        s.config.autosave = Some(Duration::from_secs(3));
        let mut app = s.open();
        type_in(&mut app, "1");
        s.pass(&mut app, 3);
        type_in(&mut app, "2");
        s.pass(&mut app, 3);
        assert_eq!(s.disk(), "а");
        s.pass(&mut app, 2);
        assert_eq!(s.disk(), "12а");
        assert!(!app.is_modified() && app.message.is_none());
        press(&mut app, "ctrl+z");
        assert_eq!(app.buffer.text(), "а", "undo works after autosave");
    }

    #[test]
    fn autosave_stops_on_conflict_and_bad_encoding() {
        let mut s = Session::new("а");
        s.config.autosave = Some(Duration::from_secs(3));
        let mut app = s.open();
        type_in(&mut app, "x");
        fs::write(&s.path, "чужое, длиннее").unwrap();
        s.pass(&mut app, 4);
        press(&mut app, "esc");
        s.pass(&mut app, 10);
        assert_eq!(s.disk(), "чужое, длиннее");
        press(&mut app, "ctrl+s");
        assert_eq!(s.disk(), "xа");

        app.act(Action::SetFormat(Format::of(Enc::Cp866)));
        type_in(&mut app, "😀");
        s.pass(&mut app, 6);
        assert!(app.dialog.is_none() && app.is_modified());
        assert!(app.message.as_deref().unwrap().contains("Autosave"));
        assert_eq!(s.disk(), "xа");
    }

    #[test]
    fn unnamed_text_is_restored_too() {
        let dir = tempfile::tempdir().unwrap();
        let start = || {
            let options = Options {
                path: None,
                dir: None,
                mode: Mode::Edit,
                lang: Lang::En,
                encoding: None,
                line: None,
                config: Config::default(),
                config_path: None,
                warnings: Vec::new(),
                state_dir: Some(dir.path().into()),
            };
            App::open(options, Box::<Local>::default(), Box::<Opened>::default()).unwrap()
        };
        let mut app = start();
        type_in(&mut app, "x");
        app.emergency_save().unwrap();
        drop(app);
        let mut app = start();
        press(&mut app, "enter");
        assert_eq!(app.buffer.text(), "x");
    }

    #[test]
    fn config_is_applied() {
        let mut s = Session::new("a\tb");
        let text = "theme = \"light\"\n[editor]\ntab_width = 8\n[keys]\ntoggle_mode = [\"f9\"]\n";
        s.config = crate::config::parse(text).0;
        let mut app = s.open();
        assert_eq!(app.view.settings.tab_width, 8);
        assert_eq!(app.theme, Theme::LIGHT);
        press(&mut app, "f5");
        assert_eq!(app.mode, Mode::Edit);
        press(&mut app, "f9");
        assert_eq!(app.mode, Mode::View);
    }

    #[test]
    fn directory_is_an_error() {
        let options = Options {
            path: Some(std::env::temp_dir()),
            dir: None,
            mode: Mode::Edit,
            lang: Lang::En,
            encoding: None,
            line: None,
            config: Config::default(),
            config_path: None,
            warnings: Vec::new(),
            state_dir: None,
        };
        assert!(App::open(options, Box::<Local>::default(), Box::<Opened>::default()).is_err());
    }
}
