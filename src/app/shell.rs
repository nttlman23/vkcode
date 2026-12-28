//! Консоли: внизу под документом и справа на всю высоту. Открытие, ввод,
//! мышь, границы с документом.

use std::sync::Arc;
use std::time::Duration;

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use super::{App, TextArea};
use crate::command::Command;
use crate::console::{self, Console};
use crate::key::{Chord, Key};
use crate::settings::Values;

/// Строк прокрутки консоли на один шаг колеса.
const WHEEL_LINES: usize = 3;
/// Доля консоли (высота нижней, ширина правой), проценты.
pub const SHARE_MIN: u16 = 10;
pub const SHARE_MAX: u16 = 90;

/// Чем будить основной цикл, когда консоль что-то вывела.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Где консоль.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Внизу, под документом и панелью файлов.
    Bottom,
    /// Справа на всю высоту рабочей области.
    Side,
}

impl Place {
    pub const ALL: [Place; 2] = [Place::Bottom, Place::Side];

    fn index(self) -> usize {
        self as usize
    }

    /// Команда, которая открывает эту консоль и переходит в неё.
    pub fn command(self) -> Command {
        match self {
            Place::Bottom => Command::Console,
            Place::Side => Command::SideConsole,
        }
    }
}

/// Место консоли: граница с документом, строка названия и сама консоль.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Split {
    /// Вся область, которую консоль делит с документом.
    pub whole: TextArea,
    /// Граница: строка у нижней консоли, колонка у правой.
    pub divider: TextArea,
    /// Строка с названием; у нижней совпадает с границей.
    pub title: TextArea,
    pub console: TextArea,
}

fn contains(area: TextArea, mouse: MouseEvent) -> bool {
    (area.y..area.y + area.height).contains(&mouse.row)
        && (area.x..area.x + area.width).contains(&mouse.column)
}

/// Одна консоль и её состояние на экране.
#[derive(Default)]
pub struct Term {
    console: Option<Console>,
    split: Split,
    /// Границу тянут мышью; настройки до этого.
    drag: Option<Values>,
    /// В консоли выделяют мышью.
    pick: bool,
}

impl App {
    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    fn term(&self, place: Place) -> &Term {
        &self.terms[place.index()]
    }

    fn term_mut(&mut self, place: Place) -> &mut Term {
        &mut self.terms[place.index()]
    }

    /// Открыта хоть одна консоль.
    pub fn has_console(&self) -> bool {
        Place::ALL.iter().any(|p| self.has(*p))
    }

    pub fn has(&self, place: Place) -> bool {
        self.term(place).console.is_some()
    }

    pub fn console(&self, place: Place) -> Option<&Console> {
        self.term(place).console.as_ref()
    }

    /// Ввод идёт в какую-то консоль.
    pub fn console_focused(&self) -> bool {
        self.console_focus().is_some()
    }

    /// В какую консоль идёт ввод.
    pub fn console_focus(&self) -> Option<Place> {
        self.term_focus.filter(|p| self.has(*p))
    }

    /// Доля консоли в рабочей области, проценты.
    pub fn console_share(&self, place: Place) -> u16 {
        match place {
            Place::Bottom => self.values.console_height,
            Place::Side => self.values.console_width,
        }
    }

    /// F7, Ctrl+F7: открыть консоль, перейти в неё, вернуться к документу.
    pub(super) fn toggle_console(&mut self, place: Place) {
        if self.has(place) {
            if self.term_focus == Some(place) {
                self.term_focus = None;
            } else {
                self.term_focus = Some(place);
                self.leave_files();
            }
            return;
        }
        let shown = self.new_file_dir();
        let dir = console::start_dir(self.own_path(), shown.as_deref());
        let size = self.term(place).split.console;
        let (rows, cols) = (size.height.max(10), size.width.max(40));
        let waker = self.waker.clone();
        let wake = move || {
            if let Some(waker) = &waker {
                waker();
            }
        };
        match Console::start(&self.values.console_shell, &dir, rows, cols, wake) {
            Ok(console) => {
                self.term_mut(place).console = Some(console);
                self.term_focus = Some(place);
                self.leave_files();
            }
            Err(e) => {
                let s = self.lang.strings();
                self.message = Some(format!("{}: {e}", s.console_failed));
            }
        }
    }

    /// Shift+F7: консоль в фокусе, иначе нижняя, иначе правая.
    pub(super) fn close_console(&mut self) {
        let place = self
            .console_focus()
            .or_else(|| Place::ALL.into_iter().find(|p| self.has(*p)));
        if let Some(place) = place {
            self.close_term(place);
        }
    }

    fn close_term(&mut self, place: Place) {
        *self.term_mut(place) = Term {
            split: self.term(place).split,
            ..Term::default()
        };
        if self.term_focus == Some(place) {
            self.term_focus = None;
        }
    }

    /// Клавиша, пока ввод в консоли. Себе оставляются только клавиши консолей.
    pub(super) fn console_key(&mut self, place: Place, chord: Chord, command: Option<Command>) {
        // Как в терминалах: Ctrl+Shift+C и Ctrl+Shift+V себе, Ctrl+C оболочке.
        let terminal = |letter| {
            chord.key == Key::Char(letter) && chord.mods.ctrl && chord.mods.shift && !chord.mods.alt
        };
        if terminal('c') {
            let text = self.console(place).and_then(Console::picked_text);
            return match text {
                Some(text) => self.copy_text(&text),
                None => self.message = Some(self.lang.strings().select_first.into()),
            };
        }
        if terminal('v') {
            self.paste_clipboard(place);
            return;
        }
        // Ctrl+V в приглашении оболочки: сама она вставила бы следующий знак
        // буквально, и начало вставки `ESC[200~` попало бы в команду текстом.
        // Полноэкранным программам и при буфере без текста клавиша уходит как
        // есть: в `vim` это выделение блока, у клиентов ИИ вставка картинки.
        // В Windows Ctrl+V вставляют терминал и сами оболочки.
        let paste = chord.key == Key::Char('v')
            && chord.mods.ctrl
            && !chord.mods.shift
            && !chord.mods.alt
            && !cfg!(windows)
            && self
                .console(place)
                .is_some_and(|c| !c.screen().screen().alternate_screen());
        if paste && self.paste_clipboard(place) {
            return;
        }
        match command {
            Some(Command::Console) => self.toggle_console(Place::Bottom),
            Some(Command::SideConsole) => self.toggle_console(Place::Side),
            Some(Command::CloseConsole) => self.close_term(place),
            _ => {
                if let Some(console) = &mut self.term_mut(place).console {
                    console.key(chord);
                }
            }
        }
    }

    /// Вставляет в консоль текст из буфера обмена. `false`: текста в нём нет.
    fn paste_clipboard(&mut self, place: Place) -> bool {
        let Some(text) = self.clipboard.get().filter(|t| !t.is_empty()) else {
            return false;
        };
        if let Some(console) = &mut self.term_mut(place).console {
            console.paste(&text);
        }
        true
    }

    pub(super) fn console_paste(&mut self, text: &str) {
        if let Some(place) = self.console_focus()
            && let Some(console) = &mut self.term_mut(place).console
        {
            console.paste(text);
        }
    }

    /// Забирает скопированное программами в консолях и закрывает консоли,
    /// оболочка которых завершилась.
    pub(super) fn watch_console(&mut self) {
        for place in Place::ALL {
            if let Some(text) = self.console(place).and_then(Console::take_copied) {
                self.copy_text(&text);
            }
            if self
                .term_mut(place)
                .console
                .as_mut()
                .is_some_and(Console::finished)
            {
                self.close_term(place);
                self.message = Some(self.lang.strings().console_closed.into());
            }
        }
    }

    /// Вызывается перед отрисовкой: где консоль. Без места: её не видно.
    pub fn prepare_console(&mut self, place: Place, split: Option<Split>) {
        let term = self.term_mut(place);
        term.split = split.unwrap_or_default();
        if let (Some(console), Some(split)) = (&mut term.console, split) {
            console.resize(split.console.height, split.console.width);
        }
    }

    /// Мышь над консолями или их границами. `true`: событие их.
    pub(super) fn console_mouse(&mut self, mouse: MouseEvent) -> bool {
        if !self.has_console() || self.dialog.is_some() || self.help {
            return false;
        }
        // Начатое перетаскивание продолжает та консоль, где оно началось.
        let busy = Place::ALL
            .into_iter()
            .find(|p| self.term(*p).drag.is_some() || self.term(*p).pick);
        let order = match busy {
            Some(place) => vec![place],
            None => Place::ALL.into_iter().filter(|p| self.has(*p)).collect(),
        };
        if order.into_iter().any(|place| self.term_mouse(place, mouse)) {
            return true;
        }
        if busy.is_none() && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            // Нажатие в документе возвращает ввод ему.
            self.term_focus = None;
        }
        false
    }

    fn term_mouse(&mut self, place: Place, mouse: MouseEvent) -> bool {
        let split = self.term(place).split;
        let c = split.console;
        let in_console = contains(c, mouse);
        let dragging = self.term(place).drag.is_some();
        let picking = self.term(place).pick;
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) if contains(split.divider, mouse) => {
                self.term_mut(place).drag = Some(self.values.clone());
                true
            }
            MouseEventKind::Down(MouseButton::Left) if contains(split.title, mouse) => {
                self.term_focus = Some(place);
                self.leave_files();
                true
            }
            MouseEventKind::Drag(MouseButton::Left) if dragging => {
                let whole = split.whole;
                let share = match place {
                    Place::Bottom => {
                        let below = (whole.y + whole.height).saturating_sub(mouse.row);
                        u32::from(below) * 100 / u32::from(whole.height.max(1))
                    }
                    Place::Side => {
                        let right = (whole.x + whole.width).saturating_sub(mouse.column + 1);
                        u32::from(right) * 100 / u32::from(whole.width.max(1))
                    }
                };
                let share = (share as u16).clamp(SHARE_MIN, SHARE_MAX);
                match place {
                    Place::Bottom => self.values.console_height = share,
                    Place::Side => self.values.console_width = share,
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) if dragging => {
                let before = self.term_mut(place).drag.take().expect("checked above");
                if before != self.values
                    && let Err(text) = self.store_settings(&before)
                {
                    self.message = Some(text);
                }
                true
            }
            MouseEventKind::Down(MouseButton::Left) if in_console => {
                self.term_focus = Some(place);
                self.leave_files();
                let term = self.term_mut(place);
                if let Some(console) = &mut term.console {
                    console.pick_from(mouse.row - c.y, mouse.column - c.x);
                }
                term.pick = true;
                true
            }
            MouseEventKind::Drag(MouseButton::Left) if picking => {
                let row = mouse.row.saturating_sub(c.y);
                let col = mouse.column.saturating_sub(c.x);
                if let Some(console) = &mut self.term_mut(place).console {
                    console.pick_to(row, col);
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) if picking => {
                self.term_mut(place).pick = false;
                // Ctrl+C занят оболочкой: выделенное сразу в буфер обмена.
                if let Some(text) = self.console(place).and_then(Console::picked_text) {
                    self.copy_text(&text);
                } else if let Some(url) = self.console(place).and_then(Console::clicked_link) {
                    self.follow_console_link(&url);
                } else if let Some(console) = &mut self.term_mut(place).console {
                    console.pass_click();
                }
                true
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if in_console => {
                let up = mouse.kind == MouseEventKind::ScrollUp;
                let (row, col) = (mouse.row - c.y, mouse.column - c.x);
                if let Some(console) = &mut self.term_mut(place).console {
                    console.wheel(up, row, col, WHEEL_LINES);
                }
                true
            }
            _ => false,
        }
    }
}

/// Сколько ждать вывода консоли между отрисовками, когда она открыта.
pub const CONSOLE_SLEEP: Duration = Duration::from_millis(50);
