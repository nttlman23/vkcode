//! Панель файлов: показ, клавиши, мышь, открытие выбранного.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::{App, TextArea};
use crate::command::Command;
use crate::config::FILES_WIDTH;
use crate::dialog::{Action, Ask, Dialog, Field, Location, Menu, Spot};
use crate::fileops::{self, BadName, Failure};
use crate::files::{Kind, Row, Tree};
use crate::i18n::Strings;
use crate::key::{Chord, Key};
use crate::settings::Values;
use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

/// Как часто искать изменения в показанных каталогах.
const REFRESH: Duration = Duration::from_secs(2);
/// Меньше этого тексту рядом с панелью не оставляется.
const MIN_TEXT: u16 = 30;
/// Чем заполнено поле имени нового файла; курсор стоит перед ним.
const NEW_EXTENSION: &str = ".md";

pub struct Browser {
    pub tree: Tree,
    /// Состояние git для показанного корня.
    pub git: crate::git::Watcher,
    pub shown: bool,
    /// Клавиши получает панель, а не текст.
    focused: bool,
    next_refresh: Instant,
    /// Где панель на экране.
    area: TextArea,
    /// Ширина, которую панель делит с текстом.
    whole: u16,
    /// Границу тянут мышью; настройки до этого.
    drag: Option<Values>,
}

/// Место панели в рабочей области.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelPlace {
    Hidden,
    /// Слева от текста, столько колонок.
    Side(u16),
    /// Вместо текста: экран слишком узкий.
    Full,
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

impl App {
    /// Показывает каталог, с которым запущена программа.
    pub(super) fn browse(&mut self, dir: &Path) {
        self.browser = Some(Browser {
            tree: Tree::new(dir, self.values.files_all),
            git: crate::git::Watcher::default(),
            shown: true,
            focused: true,
            next_refresh: Instant::now() + REFRESH,
            area: TextArea::default(),
            whole: 0,
            drag: None,
        });
        self.read_git();
    }

    /// Начинает чтение состояния git для корня панели.
    pub(super) fn read_git(&mut self) {
        let waker = self.waker.clone();
        let Some(b) = &mut self.browser else { return };
        if !self.values.files_git {
            b.git.clear();
            return;
        }
        b.git.start(b.tree.root(), move || {
            if let Some(wake) = waker {
                wake();
            }
        });
    }

    /// Состояние git для строки панели.
    pub fn git_status(&self, row: &Row) -> Option<crate::git::Status> {
        let b = self.browser.as_ref()?;
        let snapshot = b.git.snapshot(b.tree.root())?;
        let path = row.path.strip_prefix(b.tree.root()).ok()?;
        match row.kind {
            Kind::File => snapshot.of(path, false),
            Kind::Dir { .. } => snapshot.of(path, true),
            _ => None,
        }
    }

    pub fn files_focused(&self) -> bool {
        let browser = self.browser.as_ref();
        browser.is_some_and(|b| b.shown && b.focused)
    }

    pub(super) fn leave_files(&mut self) {
        if let Some(b) = &mut self.browser {
            b.focused = false;
        }
    }

    /// Открывает панель, переходит в неё, а из неё закрывает.
    pub(super) fn toggle_files(&mut self) {
        if self.files_focused() {
            if let Some(b) = &mut self.browser {
                (b.shown, b.focused) = (false, false);
            }
            return;
        }
        let file = self.own_path().map(absolute);
        let opened = !self.browser.as_ref().is_some_and(|b| b.shown);
        if self.browser.is_none() {
            let dir = file.as_deref().and_then(Path::parent);
            let dir = dir.map_or_else(|| absolute(Path::new(".")), Path::to_owned);
            self.browse(&dir);
        }
        self.term_focus = None;
        if let Some(b) = &mut self.browser {
            (b.shown, b.focused) = (true, true);
            b.tree.reread();
            if opened && let Some(file) = file {
                b.tree.reveal(&file);
            }
        }
    }

    /// Каталог, в котором пользователь создаёт новые файлы.
    pub(super) fn new_file_dir(&self) -> Option<PathBuf> {
        let browser = self.browser.as_ref().filter(|b| b.shown)?;
        Some(browser.tree.root().to_owned())
    }

    pub fn panel_place(&self, width: u16) -> PanelPlace {
        match &self.browser {
            Some(b) if b.shown => {
                let panel = self.values.files_width;
                if width >= panel + MIN_TEXT {
                    PanelPlace::Side(panel)
                } else if b.focused {
                    PanelPlace::Full
                } else {
                    PanelPlace::Hidden
                }
            }
            _ => PanelPlace::Hidden,
        }
    }

    /// Вызывается перед отрисовкой: где панель (без места: её нет), где
    /// начинается текст и сколько колонок у них вместе.
    pub fn prepare_files(
        &mut self,
        area: Option<TextArea>,
        origin: u16,
        covered: bool,
        whole: u16,
    ) {
        self.origin = origin;
        self.covered = covered;
        if let Some(b) = &mut self.browser {
            b.area = area.unwrap_or_default();
            b.whole = whole;
            // Первая строка: имя корня.
            b.tree.set_height(b.area.height.saturating_sub(1) as usize);
        }
    }

    pub(super) fn refresh_files(&mut self, now: Instant) {
        if let Some(b) = &mut self.browser
            && b.shown
            && now >= b.next_refresh
        {
            b.next_refresh = now + REFRESH;
            b.tree.refresh();
            self.read_git();
        }
        // Корень сменился: состояние нужно сразу, а не через 2 с.
        if let Some(b) = &self.browser
            && b.shown
            && self.values.files_git
            && !b.git.is_for(b.tree.root())
        {
            self.read_git();
        }
        if let Some(b) = &mut self.browser {
            b.git.collect();
        }
    }

    /// Клавиша, пока выбрана панель.
    pub(super) fn files_key(&mut self, chord: Chord, command: Option<Command>) {
        if self.change_files_key(chord) {
            return;
        }
        let Some(b) = &mut self.browser else { return };
        let tree = &mut b.tree;
        if chord.mods.is_none() {
            let page = tree.page();
            match chord.key {
                Key::Up => return tree.move_by(-1),
                Key::Down => return tree.move_by(1),
                Key::PageUp => return tree.move_by(-page),
                Key::PageDown => return tree.move_by(page),
                Key::Home => return tree.move_by(isize::MIN),
                Key::End => return tree.move_by(isize::MAX),
                Key::Left => return tree.left(),
                Key::Right => return tree.right(),
                Key::Backspace => return tree.go_up(),
                Key::Enter | Key::Char(' ') => return self.activate_file(),
                Key::Esc | Key::Tab => return self.leave_files(),
                Key::Char(c) => return tree.jump(c),
                _ => {}
            }
        }
        match command {
            Some(command) if works_in_files(command) => self.run(command),
            // Это про текст: сначала переходим к нему.
            Some(
                command @ (Command::Find
                | Command::FindNext
                | Command::FindPrev
                | Command::Outline
                | Command::GotoLine
                | Command::Encoding
                | Command::Back),
            ) => {
                self.leave_files();
                self.run(command);
            }
            _ => {}
        }
    }

    fn activate_file(&mut self) {
        let Some(b) = &mut self.browser else { return };
        let Some(path) = b.tree.activate() else {
            return;
        };
        if self.is_here(&Some(path.clone())) {
            return self.leave_files();
        }
        self.go(Location {
            path: Some(path),
            spot: Spot::Start,
            back: false,
        });
    }

    // --- Создание, переименование, удаление ---

    /// Ctrl+N, F2 и Delete в панели. `false`: клавиша не из них.
    fn change_files_key(&mut self, chord: Chord) -> bool {
        let is = |text: &str| text.parse::<Chord>().is_ok_and(|c| c == chord);
        if is("ctrl+n") {
            self.ask_new_entry();
        } else if is("f2") {
            self.ask_rename();
        } else if is("delete") {
            self.ask_delete();
        } else {
            return false;
        }
        true
    }

    /// Выбранный в панели файл или каталог; `..` и пометки не в счёт.
    fn chosen_entry(&self) -> Option<Row> {
        let row = self.browser.as_ref()?.tree.selected()?;
        matches!(row.kind, Kind::File | Kind::Dir { .. }).then(|| row.clone())
    }

    fn ask_new_entry(&mut self) {
        let Some(b) = &self.browser else { return };
        // В выбранный каталог, рядом с выбранным файлом, иначе в корень.
        let dir = match self.chosen_entry() {
            Some(row) if row.kind == Kind::File => row.path.parent().map(Path::to_owned),
            Some(row) => Some(row.path),
            None => None,
        };
        let dir = dir.unwrap_or_else(|| b.tree.root().to_owned());
        let s = self.lang.strings();
        let title = format!("{} {}", s.new_in, dir.display());
        let mut field = Field::new(Ask::NewName(dir), &title, NEW_EXTENSION.into());
        field.cursor = 0;
        self.dialog = Some(Dialog::Field(field));
    }

    fn ask_rename(&mut self) {
        let Some(row) = self.chosen_entry() else {
            return;
        };
        let s = self.lang.strings();
        let title = format!("{} «{}»", s.rename_to, row.name);
        let mut field = Field::new(Ask::Rename(row.path), &title, row.name.clone());
        // Курсор перед расширением файла, чтобы менять само имя.
        if row.kind == Kind::File
            && let Some(dot) = row.name.rfind('.').filter(|&i| i > 0)
        {
            field.cursor = dot;
        }
        self.dialog = Some(Dialog::Field(field));
    }

    fn ask_delete(&mut self) {
        let Some(row) = self.chosen_entry() else {
            return;
        };
        let s = self.lang.strings();
        let what = match row.kind {
            Kind::File => s.delete_file,
            _ => s.delete_dir,
        };
        let path = row.path;
        // Отмена первой: случайный Enter ничего не удаляет.
        self.menu(
            &format!("{what} «{}»?", row.name),
            vec![
                (s.cancel.into(), Action::Cancel),
                (s.to_trash.into(), Action::Delete { path, trash: true }),
            ],
        );
    }

    pub(super) fn create_entry(&mut self, dir: &Path, text: &str) {
        let s = self.lang.strings();
        let (path, is_dir) = match fileops::create(dir, text) {
            Ok(done) => done,
            Err(e) => return self.message = Some(failure_text(s, e)),
        };
        self.show_in_files(&path);
        self.message = Some(format!("{}: {}", s.created, name_of(&path)));
        if !is_dir {
            // Новый файл открывается для набора; несохранённое спросит.
            self.leave_files();
            self.go(Location {
                path: Some(path),
                spot: Spot::Start,
                back: false,
            });
        }
    }

    pub(super) fn rename_entry(&mut self, old: &Path, text: &str) {
        let s = self.lang.strings();
        let new = match fileops::rename(old, text) {
            Ok(new) => new,
            Err(e) => return self.message = Some(failure_text(s, e)),
        };
        // Открытые файлы, сами или в переименованном каталоге, едут вместе с ним.
        self.each_file(|app| {
            let open = app.path.as_deref().map(absolute);
            if let Some(path) = open.and_then(|p| fileops::moved(&p, old, &new)) {
                if let Some(r) = &mut app.recovery {
                    r.retarget(Some(&path));
                }
                app.path = Some(path.clone());
                app.settle_mode();
                app.pane.reset(Some(path));
            }
        });
        self.show_in_files(&new);
        self.message = Some(format!("{}: {}", s.renamed, name_of(&new)));
    }

    pub(super) fn delete_entry(&mut self, path: &Path, trash: bool) {
        let s = self.lang.strings();
        let name = name_of(path);
        let done = if trash {
            match fileops::to_trash(path) {
                Ok(()) => s.trashed,
                Err(reason) => {
                    let path = path.to_owned();
                    return self.menu(
                        &format!("{}: {reason}. {} «{name}»?", s.no_trash, s.delete_forever),
                        vec![
                            (s.cancel.into(), Action::Cancel),
                            (
                                s.delete_forever.into(),
                                Action::Delete { path, trash: false },
                            ),
                        ],
                    );
                }
            }
        } else {
            match fileops::remove(path) {
                Ok(()) => s.deleted,
                Err(e) => return self.message = Some(format!("{}: {e}", s.cannot_change)),
            }
        };
        // Текст удалённого открытого файла остаётся и считается несохранённым,
        // как при удалении другой программой.
        self.each_file(|app| {
            let open = app.path.as_deref().map(absolute);
            if open.is_some_and(|p| p.starts_with(path)) {
                app.disk = None;
                app.disk_differs = true;
            }
        });
        if let Some(b) = &mut self.browser {
            b.tree.reread();
        }
        self.message = Some(format!("{done}: {name}"));
    }

    /// Перечитывает панель и выбирает в ней путь.
    fn show_in_files(&mut self, path: &Path) {
        if let Some(b) = &mut self.browser {
            b.tree.reread();
            b.tree.reveal(path);
        }
    }

    /// Нажатие мыши. `true`: оно пришлось на панель.
    pub(super) fn files_click(&mut self, column: u16, row: u16) -> bool {
        let Some(y) = self.files_row(column, row) else {
            return false;
        };
        let Some(b) = &mut self.browser else {
            return false;
        };
        b.focused = true;
        // Первая строка: имя корня.
        if y > 0 && b.tree.click(y - 1) {
            self.message = None;
            self.activate_file();
        }
        true
    }

    /// Граница панели: её тянут левой кнопкой, ширина запоминается в конфиге.
    /// `true`: событие её.
    pub(super) fn files_border_mouse(&mut self, mouse: MouseEvent) -> bool {
        let free = self.dialog.is_none() && !self.help && !self.covered;
        let Some(b) = self.browser.as_mut().filter(|b| b.shown) else {
            return false;
        };
        let a = b.area;
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                let on_border = a.width > 0
                    && mouse.column == a.x + a.width - 1
                    && (a.y..a.y + a.height).contains(&mouse.row);
                b.drag = (free && on_border).then(|| self.values.clone());
                b.drag.is_some()
            }
            MouseEventKind::Drag(MouseButton::Left) if b.drag.is_some() => {
                // Тексту рядом остаётся не меньше MIN_TEXT.
                let least = *FILES_WIDTH.start();
                let most = b.whole.saturating_sub(MIN_TEXT).min(*FILES_WIDTH.end());
                let width = (mouse.column + 1).saturating_sub(a.x);
                self.values.files_width = width.min(most).max(least);
                true
            }
            MouseEventKind::Up(MouseButton::Left) if b.drag.is_some() => {
                let before = b.drag.take().expect("checked above");
                if before != self.values
                    && let Err(text) = self.store_settings(&before)
                {
                    self.message = Some(text);
                }
                true
            }
            _ => false,
        }
    }

    /// Правая кнопка на файле или каталоге: меню с копированием пути.
    pub(super) fn files_menu(&mut self, column: u16, row: u16) {
        if self.dialog.is_some() || self.help {
            return;
        }
        let Some(y) = self.files_row(column, row).filter(|y| *y > 0) else {
            return;
        };
        let Some(b) = &mut self.browser else { return };
        if !b.tree.click(y - 1) {
            return;
        }
        b.focused = true;
        let root = absolute(b.tree.root());
        self.term_focus = None;
        self.message = None;
        let Some(entry) = self.chosen_entry() else {
            return;
        };
        let full = absolute(&entry.path);
        let short = full.strip_prefix(&root).unwrap_or(&full);
        let copy = |path: &Path| Action::CopyPath(path.to_string_lossy().into_owned());
        let s = self.lang.strings();
        let items = vec![
            (s.copy_relative.into(), copy(short)),
            (s.copy_absolute.into(), copy(&full)),
        ];
        self.dialog = Some(Dialog::Menu(Menu {
            at: Some((column, row)),
            ..Menu::new(&entry.name, items)
        }));
    }

    pub(super) fn files_wheel(&mut self, column: u16, row: u16, delta: isize) -> bool {
        if self.files_row(column, row).is_none() {
            return false;
        }
        if let Some(b) = &mut self.browser {
            b.tree.scroll(delta);
        }
        true
    }

    /// Строка панели под ячейкой экрана.
    fn files_row(&self, column: u16, row: u16) -> Option<usize> {
        let b = self.browser.as_ref().filter(|b| b.shown)?;
        let a = b.area;
        let inside = (a.x..a.x + a.width).contains(&column) && (a.y..a.y + a.height).contains(&row);
        inside.then(|| (row - a.y) as usize)
    }
}

/// Команды, которым не нужно уходить из панели к тексту.
pub(super) fn works_in_files(command: Command) -> bool {
    matches!(
        command,
        Command::ToggleMode
            | Command::Save
            | Command::SaveAs
            | Command::Quit
            | Command::QuickOpen
            | Command::Commands
            | Command::FindInFiles
            | Command::Help
            | Command::Guide
            | Command::Settings
            | Command::LineNumbers
            | Command::Console
            | Command::SideConsole
            | Command::CloseConsole
            | Command::Files
            | Command::Split
            | Command::NextTab
            | Command::PrevTab
            | Command::CloseTab
    )
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn failure_text(s: &Strings, failure: Failure) -> String {
    let reason = match failure {
        Failure::Name(BadName::Empty) => s.name_empty.to_owned(),
        Failure::Name(BadName::Separator) => s.name_separator.to_owned(),
        Failure::Name(BadName::Dots) => s.name_dots.to_owned(),
        Failure::Name(BadName::Exists) => s.name_exists.to_owned(),
        Failure::Io(e) => e.to_string(),
    };
    format!("{}: {reason}", s.cannot_change)
}
