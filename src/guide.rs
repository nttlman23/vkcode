//! Знакомство с программой: шаги, задания и пример, на котором их выполняют.

use std::path::{Path, PathBuf};

use crate::app::TextArea;
use crate::command::Command;
use crate::i18n::Lang;
use crate::keymap::Keymap;

/// Что должно получиться, чтобы задание считалось выполненным.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    Typed,
    Saved,
    InView,
    InEdit,
    InFiles,
    FilesHidden,
    ChoosingFile,
    ChoosingCommand,
    WindowClosed,
    InConsole,
    OutOfConsole,
    ConsoleClosed,
}

type Text = (&'static str, &'static str);

pub struct Task {
    /// Клавиша команды стоит перед заданием.
    pub command: Option<Command>,
    pub goal: Goal,
    text: Text,
}

pub struct Step {
    title: Text,
    /// `{имя_команды}` заменяется её клавишей.
    text: Text,
    pub tasks: &'static [Task],
}

const fn task(command: Option<Command>, goal: Goal, ru: &'static str, en: &'static str) -> Task {
    Task {
        command,
        goal,
        text: (ru, en),
    }
}

pub const STEPS: &[Step] = &[
    Step {
        title: ("Правка", "Editing"),
        text: (
            "Текст правится сразу, без особых режимов. Копирование, вставка и отмена \
             привычные: {copy}, {paste}, {undo}. Это пример, портить его можно.",
            "Just type: there are no special modes. Copy, paste and undo are the usual \
             {copy}, {paste}, {undo}. This is a sample, feel free to spoil it.",
        ),
        tasks: &[
            task(
                None,
                Goal::Typed,
                "Напечатайте что-нибудь в тексте",
                "Type something in the text",
            ),
            task(
                Some(Command::Save),
                Goal::Saved,
                "сохранить (звёздочка у имени исчезнет)",
                "save (the asterisk by the name goes away)",
            ),
        ],
    },
    Step {
        title: ("Просмотр", "Preview"),
        text: (
            "Файл Markdown можно увидеть в готовом виде: с таблицами, формулами и картинками.",
            "A Markdown file can be shown as a finished page with tables, formulas and images.",
        ),
        tasks: &[
            task(
                Some(Command::ToggleMode),
                Goal::InView,
                "посмотреть",
                "look at it",
            ),
            task(
                Some(Command::ToggleMode),
                Goal::InEdit,
                "вернуться к правке",
                "go back to editing",
            ),
        ],
    },
    Step {
        title: ("Файлы", "Files"),
        text: (
            "Панель слева: стрелки выбирают, Enter открывает файл во вкладке, правая кнопка \
             мыши копирует путь. Вкладки переключает {next_tab}, закрывает {close_tab}.",
            "The panel on the left: arrows select, Enter opens a file in a tab, the right mouse \
             button copies the path. {next_tab} switches tabs, {close_tab} closes one.",
        ),
        tasks: &[
            task(
                Some(Command::Files),
                Goal::InFiles,
                "перейти в панель",
                "go to the panel",
            ),
            task(
                Some(Command::Files),
                Goal::FilesHidden,
                "ещё раз: убрать её",
                "once more: hide it",
            ),
        ],
    },
    Step {
        title: ("Поиск", "Search"),
        text: (
            "Файл проще открыть по части имени, чем искать в панели. {find} ищет в тексте, \
             {find_in_files} во всех файлах проекта.",
            "A part of the name is enough to open a file. {find} searches the text, \
             {find_in_files} searches all files of the project.",
        ),
        tasks: &[
            task(
                Some(Command::QuickOpen),
                Goal::ChoosingFile,
                "открыть файл по имени",
                "open a file by name",
            ),
            task(
                None,
                Goal::WindowClosed,
                "Выберите файл клавишей Enter или закройте окно: Esc",
                "Choose a file with Enter or close the window with Esc",
            ),
        ],
    },
    Step {
        title: ("Консоль", "Console"),
        text: (
            "Обычная оболочка прямо под текстом. {side_console} открывает вторую, справа: \
             удобно для клиентов ИИ.",
            "A regular shell right below the text. {side_console} opens another one on the \
             right, handy for AI clients.",
        ),
        tasks: &[
            task(
                Some(Command::Console),
                Goal::InConsole,
                "открыть консоль",
                "open the console",
            ),
            task(
                Some(Command::Console),
                Goal::OutOfConsole,
                "вернуться к тексту, консоль останется",
                "return to the text, the console stays",
            ),
            task(
                Some(Command::CloseConsole),
                Goal::ConsoleClosed,
                "закрыть консоль",
                "close the console",
            ),
        ],
    },
    Step {
        title: ("Все команды", "All commands"),
        text: (
            "Запоминать клавиши не нужно: любую команду можно найти по названию. {help} \
             показывает все клавиши, {settings} настройки и темы.",
            "No need to memorize keys: any command can be found by its name. {help} shows all \
             keys, {settings} opens settings and themes.",
        ),
        tasks: &[
            task(
                Some(Command::Commands),
                Goal::ChoosingCommand,
                "открыть список и набрать часть названия",
                "open the list and type a part of a name",
            ),
            task(
                None,
                Goal::WindowClosed,
                "Закройте окно: Esc",
                "Close the window: Esc",
            ),
        ],
    },
    Step {
        title: ("Готово", "Done"),
        text: (
            "Это основное. Пример закроется сам. Повторить знакомство: {commands}, команда \
             «Знакомство». Выйти из программы: {quit}.",
            "That is the essence. The sample closes by itself. To repeat the tour: {commands}, \
             \"Tour\". To leave the program: {quit}.",
        ),
        tasks: &[],
    },
];

const SAMPLE: Text = (
    "# Пример

Этот файл создан для знакомства и удалится сам.

- [x] установить vkcode
- [ ] попробовать основное

| Что      | Где             |
|----------|-----------------|
| правка   | здесь           |
| просмотр | **готовый** вид |

Формула: $E = mc^2$

```rust
fn main() {
    println!(\"Привет!\");
}
```
",
    "# Sample

This file was made for the tour and will be removed afterwards.

- [x] install vkcode
- [ ] try the essentials

| What    | Where               |
|---------|---------------------|
| editing | here                |
| preview | a **finished** page |

Formula: $E = mc^2$

```rust
fn main() {
    println!(\"Hello!\");
}
```
",
);

fn choose(lang: Lang, text: Text) -> &'static str {
    match lang {
        Lang::Ru => text.0,
        Lang::En => text.1,
    }
}

/// Имя файла примера и его текст.
pub fn sample(lang: Lang) -> (&'static str, &'static str) {
    let name = choose(lang, ("пример.md", "sample.md"));
    (name, choose(lang, SAMPLE))
}

/// Из нескольких сочетаний показывается привычное по другим программам.
const FAMILIAR: [&str; 5] = ["Ctrl+S", "Ctrl+V", "Ctrl+Q", "Ctrl+L", "Ctrl+PgDn"];

fn key(keymap: &Keymap, command: Command) -> Option<String> {
    let chords = keymap.chords(command);
    let familiar = chords.iter().find(|c| FAMILIAR.contains(&c.as_str()));
    familiar.or(chords.first()).cloned()
}

impl Step {
    pub fn title(&self, lang: Lang) -> &'static str {
        choose(lang, self.title)
    }

    pub fn text(&self, lang: Lang, keymap: &Keymap) -> String {
        let mut out = choose(lang, self.text).to_owned();
        for command in Command::ALL {
            let name = format!("{{{}}}", command.name());
            if out.contains(&name) {
                // Клавишу у команды могли отобрать в конфиге.
                let key = key(keymap, *command);
                let key = key.unwrap_or_else(|| format!("«{}»", lang.command(*command)));
                out = out.replace(&name, &key);
            }
        }
        out
    }
}

impl Task {
    /// Клавиша и что она сделает.
    pub fn text(&self, lang: Lang, keymap: &Keymap) -> (String, &'static str) {
        let key = self
            .command
            .map(|c| key(keymap, c).unwrap_or_else(|| format!("«{}»", lang.command(c))));
        (key.unwrap_or_default(), choose(lang, self.text))
    }
}

/// Идущее знакомство.
#[derive(Debug)]
pub struct Guide {
    pub step: usize,
    /// Сколько заданий шага выполнено.
    pub done: usize,
    /// Файл примера.
    pub sample: PathBuf,
    /// Документ, который был в фокусе до начала.
    pub before: Option<PathBuf>,
    /// Панель файлов была на экране.
    pub panel: bool,
    /// Где на экране «дальше» и «закончить».
    pub buttons: [TextArea; 2],
}

impl Guide {
    pub fn step(&self) -> &'static Step {
        &STEPS[self.step]
    }

    pub fn is_last(&self) -> bool {
        self.step + 1 == STEPS.len()
    }

    /// Все задания шага выполнены.
    pub fn is_ready(&self) -> bool {
        self.done >= self.step().tasks.len()
    }

    pub fn is_sample(&self, path: &Path) -> bool {
        self.sample == path
    }
}

/// Первый ли это запуск: ни состояния, ни настроек ещё нет. Перенесённые на новый
/// компьютер настройки означают, что программа знакома.
pub fn is_first_start(state: Option<&Path>, config: Option<&Path>) -> bool {
    let state = state.and_then(Path::parent);
    state.is_some_and(|dir| !dir.exists()) && !config.is_some_and(Path::exists)
}

/// Делит текст на строки не шире `width` колонок.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    use unicode_width::UnicodeWidthStr;
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.width() + 1 + word.width() <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_name_existing_commands() {
        let keymap = Keymap::default();
        for lang in [Lang::Ru, Lang::En] {
            for step in STEPS {
                let text = step.text(lang, &keymap);
                assert!(
                    !text.contains(['{', '}', '«']) || step.tasks.is_empty(),
                    "{text}"
                );
                assert!(!text.contains(['{', '}']), "{text}");
            }
        }
    }

    #[test]
    fn only_a_clean_system_is_a_first_start() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("vkcode/recovery");
        let config = dir.path().join("config.toml");
        assert!(is_first_start(Some(&state), Some(&config)));
        assert!(
            !is_first_start(None, None),
            "nowhere to remember the answer"
        );
        std::fs::write(&config, "").unwrap();
        assert!(!is_first_start(Some(&state), Some(&config)));
        std::fs::remove_file(&config).unwrap();
        std::fs::create_dir(dir.path().join("vkcode")).unwrap();
        assert!(!is_first_start(Some(&state), Some(&config)));
    }

    #[test]
    fn long_text_is_wrapped_by_words() {
        assert_eq!(wrap("один два три", 8), ["один два", "три"]);
        assert_eq!(wrap("длинноеслово", 3), ["длинноеслово"]);
    }
}
