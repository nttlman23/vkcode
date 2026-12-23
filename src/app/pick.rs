//! Быстрое открытие файла, поиск по проекту, список команд.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{App, Mode};
use crate::command::Command;
use crate::dialog::{Ask, Dialog, Location, Spot};
use crate::key::Chord;
use crate::picker::{Answer, Item, Kind, Pick, Picker};
use crate::project::{self, News};
use crate::search::{Query, Search};

/// Поиск по проекту: что искали и на чём остановились.
pub(super) struct LastFind {
    query: Query,
    root: PathBuf,
    pick: Pick,
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Путь для списка; в Windows тоже через `/`, чтобы его так же набирать.
fn shown_path(path: &Path) -> String {
    let text = crate::ui::printable(&path.to_string_lossy());
    match cfg!(windows) {
        true => text.replace('\\', "/"),
        false => text,
    }
}

impl App {
    /// Каталог проекта: корень панели, а без неё репозиторий открытого файла.
    fn project_root(&self) -> PathBuf {
        if let Some(b) = &self.browser {
            return b.tree.root().to_owned();
        }
        let file = self.own_path().map(absolute);
        let dir = file.as_deref().and_then(Path::parent);
        project::root_of(&dir.map_or_else(|| absolute(Path::new(".")), Path::to_owned))
    }

    fn wake_up(&self) -> Box<dyn Fn() + Send> {
        let waker = self.waker.clone();
        Box::new(move || {
            if let Some(wake) = &waker {
                wake();
            }
        })
    }

    pub(super) fn ask_file(&mut self) {
        let root = self.project_root();
        let s = self.lang.strings();
        let title = format!("{}: {}", s.open_file, root.display());
        let mut picker = Picker::new(Kind::Files, &title);
        picker.loading = true;
        picker.root = root.clone();
        self.job = Some(project::list(root, self.values.files_all, self.wake_up()));
        self.dialog = Some(Dialog::Pick(picker));
    }

    pub(super) fn ask_command(&mut self) {
        let s = self.lang.strings();
        let mut picker = Picker::new(Kind::Commands, s.commands);
        let no_view = self.mode == Mode::Edit && !self.has_preview();
        let fits = |c: &&Command| {
            **c != Command::Commands
                && !(no_view && **c == Command::ToggleMode)
                && self.keymap.applies(**c, self.mode)
        };
        let item = |c: &Command| {
            let keys = self.keymap.chords(*c).join(", ");
            Item::new(self.lang.command(*c).into(), keys, Pick::Command(*c))
        };
        picker.add(Command::ALL.iter().filter(fits).map(item).collect());
        self.job = None;
        self.dialog = Some(Dialog::Pick(picker));
    }

    /// Принимает запрос поиска по проекту.
    pub(super) fn find_in_project(&mut self, text: String) {
        if text.is_empty() || !self.set_query(Ask::FindInFiles, text) {
            return;
        }
        let Some(search) = self.search.clone() else {
            return;
        };
        let root = self.project_root();
        let s = self.lang.strings();
        let title = format!("{} «{}»", s.find_in_files, self.query.text);
        let mut picker = Picker::new(Kind::Hits, &title);
        picker.loading = true;
        picker.root = root.clone();
        // Тот же поиск ещё раз: продолжить с прежнего места.
        let last = self.last_find.as_ref();
        let last = last.filter(|l| l.query == self.query && l.root == root);
        picker.wanted = last.map(|l| l.pick.clone());
        let mut unsaved = HashMap::new();
        self.each_file(|app| {
            if let Some(path) = app.path.as_deref().filter(|_| app.buffer.is_modified()) {
                unsaved.insert(absolute(path), app.buffer.text());
            }
        });
        let all = self.values.files_all;
        self.job = Some(project::find(root, all, search, unsaved, self.wake_up()));
        self.dialog = Some(Dialog::Pick(picker));
    }

    /// Забирает найденное потоком.
    pub(super) fn collect_picks(&mut self) {
        let Some(job) = &self.job else { return };
        let Some(Dialog::Pick(picker)) = &mut self.dialog else {
            // Окно закрыли: поток остановится сам.
            self.job = None;
            return;
        };
        let (news, done) = job.collect();
        let mut items = Vec::new();
        for part in news {
            match part {
                News::Files(files) => items.extend(files.into_iter().map(|path| {
                    let name = shown_path(&path);
                    Item::new(name, String::new(), Pick::File(path))
                })),
                News::Hits(hits) => items.extend(hits.into_iter().map(|hit| {
                    let path = hit.path.strip_prefix(&picker.root);
                    let name = shown_path(path.unwrap_or(&hit.path));
                    let text = format!("{name}:{}: {}", hit.line + 1, hit.text);
                    let text = crate::ui::printable(&text);
                    Item::new(text, String::new(), Pick::Line(hit.path, hit.line))
                })),
                News::Cut => picker.cut = true,
            }
        }
        picker.add(items);
        if done {
            picker.loading = false;
            self.job = None;
        }
    }

    pub(super) fn picker_key(&mut self, chord: Chord) {
        let Some(Dialog::Pick(picker)) = &mut self.dialog else {
            return;
        };
        let answer = picker.key(chord);
        // Как в VS Code: `>` в открытии файла показывает команды.
        if picker.kind == Kind::Files && picker.text == ">" {
            return self.ask_command();
        }
        match answer {
            Answer::Open => {}
            Answer::Close => self.close_picker(),
            Answer::Picked => self.take_pick(),
        }
    }

    fn close_picker(&mut self) {
        self.dialog = None;
        self.job = None;
    }

    pub(super) fn take_pick(&mut self) {
        let Some(Dialog::Pick(picker)) = &self.dialog else {
            return;
        };
        let Some(pick) = picker.chosen().map(|i| i.pick.clone()) else {
            return;
        };
        let line = picker.wish().1;
        let root = picker.root.clone();
        self.close_picker();
        match pick {
            Pick::Command(command) => self.run_picked(command),
            Pick::File(path) => {
                let path = root.join(path);
                if self.show_file(&path)
                    && let Some(line) = line
                {
                    self.goto_line(line);
                }
            }
            Pick::Line(path, line) => {
                self.last_find = Some(LastFind {
                    query: self.query.clone(),
                    root,
                    pick: Pick::Line(path.clone(), line),
                });
                self.goto_found(&path, line);
            }
        }
    }

    /// Открывает файл и переводит ввод в его текст.
    fn show_file(&mut self, path: &Path) -> bool {
        let path = Some(path.to_owned());
        if !self.is_here(&path) {
            self.go(Location {
                path: path.clone(),
                spot: Spot::Start,
                back: false,
            });
        }
        self.leave_files();
        self.term_focus = None;
        self.is_here(&path)
    }

    fn goto_found(&mut self, path: &Path, line: usize) {
        // Вкладка хранит свой поиск: совпадения подсвечиваются и в ней.
        let Ok(search) = Search::new(self.query.clone()) else {
            return;
        };
        if !self.show_file(path) {
            return;
        }
        self.search = Some(search);
        self.goto_line(line + 1);
        if self.mode == Mode::Edit {
            self.select_match_on_line();
        }
    }

    /// Команда из списка. Относящееся к тексту сначала переводит ввод в него.
    fn run_picked(&mut self, command: Command) {
        if self.files_focused() && !super::browse::works_in_files(command) {
            self.leave_files();
        }
        self.run(command);
    }
}
