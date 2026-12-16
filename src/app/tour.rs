//! Знакомство с программой: ход по шагам и файл примера.

use std::fs;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use super::{App, TextArea, shell};
use crate::command::{Command, Mode};
use crate::dialog::{Action, Dialog};
use crate::guide::{self, Goal, Guide};
use crate::key::{Chord, Key};
use crate::picker::Kind;

/// Клавиша «дальше»: программе она не нужна и доходит через любой терминал.
pub const NEXT_KEY: &str = "ctrl+u";

impl App {
    /// Предлагает знакомство при первом запуске. Второй раз не предложит.
    pub fn offer_guide(&mut self) {
        let Some(dir) = self.state_dir.as_deref().and_then(Path::parent) else {
            return;
        };
        // Предложение уступает вопросам о данных.
        if self.dialog.is_some() || fs::create_dir_all(dir).is_err() {
            return;
        }
        let s = self.lang.strings();
        self.menu(
            s.guide_offer,
            vec![
                (s.guide_start.into(), Action::StartGuide),
                (s.guide_skip.into(), Action::SkipGuide),
            ],
        );
    }

    /// Начинает знакомство, а идущее начинает заново.
    pub fn start_guide(&mut self) {
        self.stop_guide();
        let Some(state) = &self.state_dir else { return };
        let (name, text) = guide::sample(self.lang);
        let dir = state.with_file_name("guide");
        let sample = dir.join(name);
        let written = fs::create_dir_all(&dir).and_then(|()| fs::write(&sample, text));
        if let Err(e) = written {
            self.message = Some(format!("{}: {e}", sample.display()));
            return;
        }
        let before = self.path.clone();
        let panel = self.browser.as_ref().is_some_and(|b| b.shown);
        self.term_focus = None;
        self.help = false;
        if !self.open_path(&sample) {
            return;
        }
        self.leave_files();
        if self.mode == Mode::View {
            self.toggle_mode();
        }
        self.message = None;
        self.guide = Some(Guide {
            step: 0,
            done: 0,
            sample,
            before,
            panel,
            buttons: Default::default(),
        });
    }

    /// Заканчивает знакомство: убирает пример и возвращает прежний вид.
    pub(super) fn stop_guide(&mut self) {
        let Some(guide) = self.guide.take() else {
            return;
        };
        self.close_file(&guide.sample, guide.before.as_deref());
        let _ = fs::remove_file(&guide.sample);
        if let Some(dir) = guide.sample.parent() {
            let _ = fs::remove_dir(dir);
        }
        if let Some(b) = self.browser.as_mut().filter(|_| guide.panel) {
            b.shown = true;
        }
        self.message = Some(self.guide_hint());
    }

    /// Как открыть знакомство потом.
    pub(super) fn guide_hint(&self) -> String {
        let keys = self.keymap.chords(Command::Commands);
        let key = keys.first().map_or("", String::as_str);
        let name = self.lang.command(Command::Guide);
        format!("{}: {key}, «{name}»", self.lang.strings().guide_later)
    }

    /// Путь документа; у примера его нет: консоль и панель открываются не рядом
    /// с ним, а в каталоге пользователя.
    pub(super) fn own_path(&self) -> Option<&Path> {
        let path = self.path.as_deref()?;
        let sample = self.guide.as_ref().is_some_and(|g| g.is_sample(path));
        (!sample).then_some(path)
    }

    /// Файл примера, пока он открыт.
    pub(super) fn sample(&self) -> Option<PathBuf> {
        self.guide.as_ref().map(|g| g.sample.clone())
    }

    fn next_step(&mut self) {
        let Some(guide) = &mut self.guide else { return };
        if guide.is_last() {
            return self.stop_guide();
        }
        guide.step += 1;
        guide.done = 0;
        // Шаг начинается из текста, иначе первое задание могло бы уже не получиться.
        self.leave_files();
        self.term_focus = None;
        if self.mode == Mode::View {
            self.toggle_mode();
        }
    }

    fn ask_stop(&mut self) {
        if self.guide.as_ref().is_some_and(Guide::is_last) {
            return self.stop_guide();
        }
        let s = self.lang.strings();
        self.menu(
            s.guide_stop_ask,
            vec![
                (s.guide_continue.into(), Action::Cancel),
                (s.guide_stop.into(), Action::StopGuide),
            ],
        );
    }

    /// Клавиша знакомства. `false`: клавиша программы.
    pub(super) fn guide_key(&mut self, chord: Chord) -> bool {
        if self.guide.is_none() || self.help {
            return false;
        }
        if NEXT_KEY.parse() == Ok(chord) {
            self.next_step();
            return true;
        }
        // Сначала Esc делает то, что обычно.
        let busy = self.console_focused()
            || self.files_focused()
            || self.search.is_some()
            || self.buffer.selection().is_some();
        if chord.key == Key::Esc && chord.mods.is_none() && !busy {
            self.ask_stop();
            return true;
        }
        false
    }

    /// Щелчок по «дальше» и «закончить». `true`: он их.
    pub(super) fn guide_mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some(guide) = &self.guide else {
            return false;
        };
        if self.dialog.is_some() || mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return false;
        }
        let hit = guide.buttons.iter().position(|b| {
            mouse.row == b.y && b.height > 0 && (b.x..b.x + b.width).contains(&mouse.column)
        });
        match hit {
            Some(0) => self.next_step(),
            Some(_) => self.ask_stop(),
            None => return false,
        }
        true
    }

    /// Вызывается при отрисовке.
    pub fn set_guide_buttons(&mut self, buttons: [TextArea; 2]) {
        if let Some(guide) = &mut self.guide {
            guide.buttons = buttons;
        }
    }

    /// Отмечает выполненные задания.
    pub(super) fn watch_guide(&mut self) {
        while let Some(guide) = &self.guide {
            let task = guide.step().tasks.get(guide.done);
            if !task.is_some_and(|t| self.is_reached(t.goal, &guide.sample)) {
                return;
            }
            if let Some(guide) = &mut self.guide {
                guide.done += 1;
            }
        }
    }

    fn is_reached(&self, goal: Goal, sample: &Path) -> bool {
        let here = self.path.as_deref() == Some(sample);
        let choosing = |kind| matches!(&self.dialog, Some(Dialog::Pick(p)) if p.kind == kind);
        let console = shell::Place::Bottom;
        match goal {
            Goal::Typed => here && self.buffer.is_modified(),
            Goal::Saved => here && !self.is_modified(),
            Goal::InView => self.mode == Mode::View,
            Goal::InEdit => self.mode == Mode::Edit,
            Goal::InFiles => self.files_focused(),
            Goal::FilesHidden => !self.browser.as_ref().is_some_and(|b| b.shown),
            Goal::ChoosingFile => choosing(Kind::Files),
            Goal::ChoosingCommand => choosing(Kind::Commands),
            Goal::WindowClosed => self.dialog.is_none(),
            Goal::InConsole => self.console_focus() == Some(console),
            Goal::OutOfConsole => !self.console_focused(),
            Goal::ConsoleClosed => !self.has(console),
        }
    }
}
