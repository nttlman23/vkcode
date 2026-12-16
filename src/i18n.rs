//! Тексты интерфейса.

use crate::command::{Command, Mode};
use crate::config::{Problem, Warning};
use crate::graphics::Wanted;
use crate::settings::{Item, Values};

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Lang {
    Ru,
    En,
}

pub struct Strings {
    pub not_a_terminal: &'static str,
    pub untitled: &'static str,
    pub not_regular: &'static str,
    pub lossy_warning: &'static str,
    pub large_warning: &'static str,
    pub nothing_to_undo: &'static str,
    pub nothing_to_redo: &'static str,
    pub copied: &'static str,
    pub copied_local: &'static str,
    pub clipboard_empty: &'static str,
    pub no_comments: &'static str,
    pub no_bracket: &'static str,
    pub ask_line: &'static str,
    pub bad_number: &'static str,
    pub ask_path: &'static str,
    pub ask_quit: &'static str,
    pub save: &'static str,
    pub dont_save: &'static str,
    pub cancel: &'static str,
    pub ask_overwrite: &'static str,
    pub overwrite: &'static str,
    pub ask_lossy: &'static str,
    pub save_anyway: &'static str,
    pub ask_unencodable: &'static str,
    pub save_utf8: &'static str,
    pub save_first: &'static str,
    pub saved: &'static str,
    pub not_saved: &'static str,
    pub line_ends: &'static str,
    pub indent: &'static str,
    pub save_in: &'static str,
    pub read_as: &'static str,
    pub preparing: &'static str,
    pub preview_failed: &'static str,
    pub console_failed: &'static str,
    pub console_closed: &'static str,
    pub console_hint: &'static str,
    pub console_back: &'static str,
    pub console_to: &'static str,
    pub side_hint: &'static str,
    pub side_back: &'static str,
    pub side_to: &'static str,
    pub files_hint: &'static str,
    pub new_in: &'static str,
    pub rename_to: &'static str,
    pub delete_file: &'static str,
    pub delete_dir: &'static str,
    pub to_trash: &'static str,
    pub copy_relative: &'static str,
    pub copy_absolute: &'static str,
    pub no_trash: &'static str,
    pub delete_forever: &'static str,
    pub trashed: &'static str,
    pub deleted: &'static str,
    pub created: &'static str,
    pub renamed: &'static str,
    pub name_empty: &'static str,
    pub name_separator: &'static str,
    pub name_dots: &'static str,
    pub name_exists: &'static str,
    pub cannot_change: &'static str,
    pub files_title: &'static str,
    pub files_unreadable: &'static str,
    pub files_cut: &'static str,
    pub settings_title: &'static str,
    pub settings_hint: &'static str,
    pub settings_saved: &'static str,
    pub settings_images_later: &'static str,
    pub settings_damaged: &'static str,
    pub settings_no_file: &'static str,
    pub yes: &'static str,
    pub no: &'static str,
    pub auto: &'static str,
    pub seconds: &'static str,
    pub whole_width: &'static str,
    pub update_no_platform: &'static str,
    pub update_none: &'static str,
    pub update_loading: &'static str,
    pub update_done: &'static str,
    pub update_network: &'static str,
    pub update_bad_list: &'static str,
    pub update_checksum: &'static str,
    pub update_replace: &'static str,
    pub no_recovery: &'static str,
    pub open_elsewhere: &'static str,
    pub found_recovery: &'static str,
    pub changed_since: &'static str,
    pub restore: &'static str,
    pub not_now: &'static str,
    pub drop_copy: &'static str,
    pub minutes_ago: &'static str,
    pub hours_ago: &'static str,
    pub days_ago: &'static str,
    pub restored: &'static str,
    pub changed_on_disk: &'static str,
    pub changed_on_both_sides: &'static str,
    pub reloaded: &'static str,
    pub keep_mine: &'static str,
    pub reread: &'static str,
    pub save_as: &'static str,
    pub gone_from_disk: &'static str,
    pub no_backup: &'static str,
    pub autosave_encoding: &'static str,
    pub crashed: &'static str,
    pub outline: &'static str,
    pub no_headings: &'static str,
    pub no_links: &'static str,
    pub select_first: &'static str,
    pub opening: &'static str,
    pub cannot_open: &'static str,
    pub unsupported_link: &'static str,
    pub no_history: &'static str,
    pub no_such_file: &'static str,
    pub no_such_section: &'static str,
    pub find: &'static str,
    pub find_in_files: &'static str,
    pub open_file: &'static str,
    pub commands: &'static str,
    pub searching: &'static str,
    pub replace_what: &'static str,
    pub replace_with: &'static str,
    pub match_case: &'static str,
    pub bad_regex: &'static str,
    pub not_found: &'static str,
    pub of: &'static str,
    pub wrapped: &'static str,
    pub replaced: &'static str,
    pub replace_hint: &'static str,
    pub is_directory: &'static str,
    pub help_title: &'static str,
    pub quit: &'static str,
    pub help: &'static str,
    pub diag_title: &'static str,
    pub diag_hint: &'static str,
    pub diag_unbound: &'static str,
    pub diag_text: &'static str,
    pub diag_paste: &'static str,
    pub diag_continued: &'static str,
}

const RU: Strings = Strings {
    not_a_terminal: "нужен интерактивный терминал",
    untitled: "без имени",
    not_regular: "это не обычный файл",
    lossy_warning: "Файл прочитан с потерями: повреждён или выбрана не та кодировка (F8)",
    large_warning: "Файл больше 10 МБ, возможны задержки",
    nothing_to_undo: "Отменять нечего",
    nothing_to_redo: "Повторять нечего",
    copied: "Скопировано",
    copied_local: "Скопировано только внутри программы, в системный буфер не попало",
    clipboard_empty: "Буфер обмена пуст",
    no_comments: "В файлах этого вида комментариев нет",
    no_bracket: "Скобок вокруг курсора нет",
    ask_line: "Номер строки",
    bad_number: "Нужно число",
    ask_path: "Имя файла",
    ask_quit: "Есть несохранённые правки",
    save: "Сохранить",
    dont_save: "Не сохранять",
    cancel: "Отмена",
    ask_overwrite: "файл уже есть",
    overwrite: "Заменить",
    ask_lossy: "Файл прочитан с потерями, запись изменит его содержимое",
    save_anyway: "Всё равно сохранить",
    ask_unencodable: "нет символа",
    save_utf8: "Сохранить в UTF-8",
    save_first: "Сначала сохраните правки",
    saved: "Сохранено",
    not_saved: "Не сохранено",
    line_ends: "Переводы строк",
    indent: "отступ",
    save_in: "Сохранять в",
    read_as: "Прочитать как",
    preparing: "Готовлю просмотр…",
    preview_failed: "Просмотр построить не удалось",
    console_failed: "Консоль не запустилась",
    console_closed: "Консоль закрыта",
    console_hint: "КОНСОЛЬ | F7: к документу | Shift+F7 или exit: закрыть",
    console_back: "F7: к документу",
    console_to: "F7: в консоль",
    side_hint: "КОНСОЛЬ СПРАВА | Ctrl+F7: к документу | Shift+F7 или exit: закрыть",
    side_back: "Ctrl+F7: к документу",
    side_to: "Ctrl+F7: в консоль",
    files_hint: "ФАЙЛЫ | Enter: открыть | Ctrl+N: создать | F2: переименовать | Del: удалить | Правая кнопка: путь | Backspace: каталог выше | Esc: к тексту",
    new_in: "Новый файл (каталог: имя/) в",
    rename_to: "Новое имя для",
    delete_file: "Удалить файл",
    delete_dir: "Удалить каталог со всем содержимым",
    to_trash: "Удалить в корзину",
    copy_relative: "Копировать относительный путь",
    copy_absolute: "Копировать абсолютный путь",
    no_trash: "Корзина недоступна",
    delete_forever: "Удалить насовсем",
    trashed: "Перенесено в корзину",
    deleted: "Удалено",
    created: "Создано",
    renamed: "Переименовано",
    name_empty: "имя пустое",
    name_separator: "имя без каталогов: создаётся и переименовывается только то, что лежит прямо здесь",
    name_dots: "имена . и .. заняты",
    name_exists: "такое имя уже есть",
    cannot_change: "Не получилось",
    files_title: "Файлы",
    files_unreadable: "нет доступа",
    files_cut: "показаны не все",
    settings_title: "Настройки",
    settings_hint: "←→: изменить  Enter: сохранить  Esc: отмена",
    settings_saved: "Настройки сохранены",
    settings_images_later: "картинки: при следующем запуске",
    settings_damaged: "в файле ошибка, исправьте его вручную",
    settings_no_file: "Неизвестно, где хранить настройки",
    yes: "да",
    no: "нет",
    auto: "авто",
    seconds: "с",
    whole_width: "вся ширина",
    update_no_platform: "для этой системы готовых файлов нет",
    update_none: "Новой версии нет, установлена",
    update_loading: "Загружаю обновление",
    update_done: "Обновлено",
    update_network: "обновление не загрузилось",
    update_bad_list: "непонятный ответ GitHub",
    update_checksum: "обновление отклонено: контрольная сумма не совпала, программа не изменена",
    update_replace: "не удалось заменить файл программы",
    no_recovery: "Копия для восстановления не записана",
    open_elsewhere: "В другом окне есть несохранённые правки этого файла",
    found_recovery: "Найдены несохранённые правки",
    changed_since: "файл с тех пор изменился",
    restore: "Восстановить",
    not_now: "Не сейчас",
    drop_copy: "Удалить копию",
    minutes_ago: "мин назад",
    hours_ago: "ч назад",
    days_ago: "дн назад",
    restored: "Правки восстановлены, файл ещё не сохранён",
    changed_on_disk: "Файл изменён другой программой",
    changed_on_both_sides: "Файл изменён другой программой, есть и ваши правки",
    reloaded: "Файл изменён другой программой и перечитан",
    keep_mine: "Оставить нашу версию",
    reread: "Взять стороннюю версию",
    save_as: "Сохранить как",
    gone_from_disk: "Файл удалён с диска",
    no_backup: "копия .bak не создана",
    autosave_encoding: "Автосохранение: есть символы вне кодировки файла",
    crashed: "Несохранённые правки записаны, программа предложит их при открытии файла",
    outline: "Оглавление",
    no_headings: "В документе нет заголовков",
    no_links: "Ссылок и задач нет",
    select_first: "Выберите ссылку или задачу клавишей Tab",
    opening: "Открываю",
    cannot_open: "Не удалось открыть",
    unsupported_link: "Такие ссылки не открываются",
    no_history: "Возвращаться некуда",
    no_such_file: "файла нет",
    no_such_section: "Такого раздела нет",
    find: "Найти",
    find_in_files: "Найти в проекте",
    open_file: "Открыть файл",
    commands: "Все команды",
    searching: "ищу…",
    replace_what: "Заменить",
    replace_with: "Заменить на",
    match_case: "регистр",
    bad_regex: "Ошибка в выражении",
    not_found: "Не найдено",
    of: "из",
    wrapped: " (по кругу)",
    replaced: "Заменено",
    replace_hint: "Enter: заменить | Пробел: пропустить | A: все оставшиеся | Esc: закончить",
    is_directory: "это каталог, а не файл",
    help_title: " Клавиши ",
    quit: "выход",
    help: "справка",
    diag_title: " Проверка клавиш ",
    diag_hint: "Нажимайте клавиши и вставляйте текст. Esc дважды: выход и печать журнала",
    diag_unbound: "не назначено",
    diag_text: "текст",
    diag_paste: "вставка, символов",
    diag_continued: "продолжение",
};

const EN: Strings = Strings {
    not_a_terminal: "an interactive terminal is required",
    untitled: "untitled",
    not_regular: "is not a regular file",
    lossy_warning: "File was read with losses: damaged or wrong encoding (F8)",
    large_warning: "File is larger than 10 MB, expect delays",
    nothing_to_undo: "Nothing to undo",
    nothing_to_redo: "Nothing to redo",
    copied: "Copied",
    copied_local: "Copied inside the program only, not to the system clipboard",
    clipboard_empty: "Clipboard is empty",
    no_comments: "This kind of file has no comments",
    no_bracket: "No brackets around the cursor",
    ask_line: "Line number",
    bad_number: "A number is required",
    ask_path: "File name",
    ask_quit: "There are unsaved changes",
    save: "Save",
    dont_save: "Don't save",
    cancel: "Cancel",
    ask_overwrite: "file already exists",
    overwrite: "Overwrite",
    ask_lossy: "File was read with losses, saving will alter it",
    save_anyway: "Save anyway",
    ask_unencodable: "cannot represent",
    save_utf8: "Save as UTF-8",
    save_first: "Save your changes first",
    saved: "Saved",
    not_saved: "Not saved",
    line_ends: "Line endings",
    indent: "indent",
    save_in: "Save in",
    read_as: "Reread as",
    preparing: "Preparing preview…",
    preview_failed: "Cannot build the preview",
    console_failed: "Cannot start the console",
    console_closed: "The console is closed",
    console_hint: "CONSOLE | F7: to the document | Shift+F7 or exit: close",
    console_back: "F7: to the document",
    console_to: "F7: to the console",
    side_hint: "SIDE CONSOLE | Ctrl+F7: to the document | Shift+F7 or exit: close",
    side_back: "Ctrl+F7: to the document",
    side_to: "Ctrl+F7: to the console",
    files_hint: "FILES | Enter: open | Ctrl+N: new | F2: rename | Del: delete | Right click: path | Backspace: parent | Esc: to the text",
    new_in: "New file (directory: name/) in",
    rename_to: "New name for",
    delete_file: "Delete the file",
    delete_dir: "Delete the directory with all its contents",
    to_trash: "Move to the trash",
    copy_relative: "Copy the relative path",
    copy_absolute: "Copy the absolute path",
    no_trash: "The trash is not available",
    delete_forever: "Delete permanently",
    trashed: "Moved to the trash",
    deleted: "Deleted",
    created: "Created",
    renamed: "Renamed",
    name_empty: "the name is empty",
    name_separator: "a name without directories: only what lies right here is created and renamed",
    name_dots: "the names . and .. are taken",
    name_exists: "this name is already taken",
    cannot_change: "Failed",
    files_title: "Files",
    files_unreadable: "no access",
    files_cut: "not all shown",
    settings_title: "Settings",
    settings_hint: "←→: change  Enter: save  Esc: cancel",
    settings_saved: "Settings saved",
    settings_images_later: "images: on the next start",
    settings_damaged: "the file has an error, fix it by hand",
    settings_no_file: "No place to keep the settings",
    yes: "yes",
    no: "no",
    auto: "auto",
    seconds: "s",
    whole_width: "whole width",
    update_no_platform: "no builds for this system",
    update_none: "No newer version, installed",
    update_loading: "Downloading the update",
    update_done: "Updated",
    update_network: "cannot download the update",
    update_bad_list: "unexpected answer from GitHub",
    update_checksum: "update rejected: checksum mismatch, the program is not changed",
    update_replace: "cannot replace the program file",
    no_recovery: "Recovery copy is not written",
    open_elsewhere: "Another window has unsaved changes to this file",
    found_recovery: "Unsaved changes found",
    changed_since: "the file has changed since",
    restore: "Restore",
    not_now: "Not now",
    drop_copy: "Delete the copy",
    minutes_ago: "min ago",
    hours_ago: "h ago",
    days_ago: "d ago",
    restored: "Changes restored, the file is not saved yet",
    changed_on_disk: "The file was changed by another program",
    changed_on_both_sides: "The file was changed by another program and by you",
    reloaded: "The file was changed by another program and reloaded",
    keep_mine: "Keep our version",
    reread: "Take their version",
    save_as: "Save as",
    gone_from_disk: "The file was deleted from disk",
    no_backup: "no .bak copy",
    autosave_encoding: "Autosave: some characters do not fit the file encoding",
    crashed: "Unsaved changes are kept and will be offered when the file is opened",
    outline: "Outline",
    no_headings: "The document has no headings",
    no_links: "No links or tasks",
    select_first: "Select a link or a task with Tab",
    opening: "Opening",
    cannot_open: "Cannot open",
    unsupported_link: "This kind of link is not opened",
    no_history: "Nowhere to go back",
    no_such_file: "no such file",
    no_such_section: "No such section",
    find: "Find",
    find_in_files: "Find in project",
    open_file: "Open a file",
    commands: "All commands",
    searching: "searching…",
    replace_what: "Replace",
    replace_with: "Replace with",
    match_case: "case",
    bad_regex: "Bad expression",
    not_found: "Not found",
    of: "of",
    wrapped: " (wrapped)",
    replaced: "Replaced",
    replace_hint: "Enter: replace | Space: skip | A: all remaining | Esc: finish",
    is_directory: "is a directory, not a file",
    help_title: " Keys ",
    quit: "quit",
    help: "help",
    diag_title: " Key check ",
    diag_hint: "Press keys and paste text. Esc twice: exit and print the log",
    diag_unbound: "unbound",
    diag_text: "text",
    diag_paste: "paste, characters",
    diag_continued: "continued",
};

impl Lang {
    pub fn from_system() -> Self {
        Self::from_locale(sys_locale::get_locale().as_deref())
    }

    fn from_locale(locale: Option<&str>) -> Self {
        match locale {
            Some(l) if l.to_lowercase().starts_with("ru") => Self::Ru,
            _ => Self::En,
        }
    }

    pub fn strings(self) -> &'static Strings {
        match self {
            Self::Ru => &RU,
            Self::En => &EN,
        }
    }

    pub fn config_problem(self, warning: &Warning) -> String {
        let ru = self == Self::Ru;
        let pick = |a: &str, b: &str| if ru { a.to_owned() } else { b.to_owned() };
        let problem = match &warning.problem {
            Problem::Unreadable(e) | Problem::Syntax(e) | Problem::BadKey(e) => e.clone(),
            Problem::Unknown => pick("неизвестный параметр", "unknown setting"),
            Problem::BadValue => pick("недопустимое значение", "invalid value"),
            Problem::Taken(other) => {
                format!(
                    "{} {other}",
                    pick("клавиша уже у команды", "key already used by")
                )
            }
            Problem::Required => pick(
                "команде нужна клавиша, возвращены клавиши по умолчанию",
                "a key is required, defaults restored",
            ),
        };
        format!("{}: {problem}", warning.place)
    }

    /// Первое предупреждение о конфиге и число остальных.
    pub fn config_warning(self, first: &Warning, more: usize) -> String {
        let name = if self == Self::Ru {
            "Конфиг"
        } else {
            "Config"
        };
        let rest = if more > 0 {
            format!(" (+{more})")
        } else {
            String::new()
        };
        format!("{name}: {}{rest}", self.config_problem(first))
    }

    pub fn mode(self, mode: Mode) -> &'static str {
        match (self, mode) {
            (Self::Ru, Mode::Edit) => "ПРАВКА",
            (Self::Ru, Mode::View) => "ПРОСМОТР",
            (Self::En, Mode::Edit) => "EDIT",
            (Self::En, Mode::View) => "VIEW",
        }
    }

    pub fn command(self, command: Command) -> &'static str {
        let (ru, en) = match command {
            Command::ToggleMode => ("Правка / просмотр", "Edit / view"),
            Command::Save => ("Сохранить", "Save"),
            Command::SaveAs => ("Сохранить как", "Save as"),
            Command::Quit => ("Выход", "Quit"),
            Command::QuickOpen => ("Открыть по имени", "Open by name"),
            Command::Commands => ("Все команды", "All commands"),
            Command::Files => ("Файлы", "Files"),
            Command::Settings => ("Настройки", "Settings"),
            Command::LineNumbers => ("Номера строк", "Line numbers"),
            Command::Console => ("Консоль", "Console"),
            Command::CloseConsole => ("Закрыть консоль", "Close the console"),
            Command::SideConsole => ("Консоль справа", "Side console"),
            Command::Undo => ("Отменить", "Undo"),
            Command::Redo => ("Повторить", "Redo"),
            Command::Copy => ("Копировать", "Copy"),
            Command::Cut => ("Вырезать", "Cut"),
            Command::Paste => ("Вставить", "Paste"),
            Command::SelectAll => ("Выделить всё", "Select all"),
            Command::ToggleComment => ("Комментарий", "Toggle comment"),
            Command::LineUp => ("Строку выше", "Move line up"),
            Command::LineDown => ("Строку ниже", "Move line down"),
            Command::DuplicateLine => ("Повторить строку", "Duplicate line"),
            Command::GotoBracket => ("К парной скобке", "Go to bracket"),
            Command::Find => ("Найти", "Find"),
            Command::FindNext => ("Найти далее", "Find next"),
            Command::FindPrev => ("Найти ранее", "Find previous"),
            Command::FindInFiles => ("Найти в проекте", "Find in project"),
            Command::Replace => ("Заменить", "Replace"),
            Command::GotoLine => ("К строке", "Go to line"),
            Command::Outline => ("Оглавление", "Outline"),
            Command::Bold => ("Жирный", "Bold"),
            Command::Italic => ("Курсив", "Italic"),
            Command::Link => ("Ссылка", "Link"),
            Command::Encoding => ("Кодировка", "Encoding"),
            Command::Help => ("Справка", "Help"),
            Command::NextItem => ("Следующая ссылка", "Next link"),
            Command::PrevItem => ("Предыдущая ссылка", "Previous link"),
            Command::OpenItem => ("Открыть ссылку", "Open link"),
            Command::ToggleCheckbox => ("Отметить задачу", "Toggle task"),
            Command::Back => ("Назад", "Back"),
            Command::Split => ("Разделить поле", "Split"),
            Command::NextTab => ("Следующая вкладка", "Next tab"),
            Command::PrevTab => ("Предыдущая вкладка", "Previous tab"),
            Command::CloseTab => ("Закрыть вкладку", "Close tab"),
        };
        match self {
            Self::Ru => ru,
            Self::En => en,
        }
    }
}

impl Lang {
    /// GitHub ограничил число запросов; через сколько минут повторить.
    pub fn update_limited(self, minutes: Option<u64>) -> String {
        match (self, minutes) {
            (Self::Ru, Some(n)) => {
                format!(
                    "GitHub временно ограничил запросы с вашего адреса, повторите через {n} мин"
                )
            }
            (Self::Ru, None) => {
                "GitHub временно ограничил запросы с вашего адреса, повторите позже".to_owned()
            }
            (Self::En, Some(n)) => {
                format!("GitHub has limited requests from your address, try again in {n} min")
            }
            (Self::En, None) => {
                "GitHub has limited requests from your address, try again later".to_owned()
            }
        }
    }

    /// Название параметра в диалоге настроек.
    pub fn setting(self, item: Item) -> &'static str {
        let (ru, en) = match item {
            Item::Language => ("Язык", "Language"),
            Item::Theme => ("Тема", "Theme"),
            Item::TabWidth => ("Ширина табуляции", "Tab width"),
            Item::Wrap => ("Перенос длинных строк", "Wrap long lines"),
            Item::LineNumbers => ("Номера строк", "Line numbers"),
            Item::PreviewWidth => ("Ширина просмотра", "Preview width"),
            Item::Images => ("Картинки", "Images"),
            Item::Backup => ("Резервная копия .bak", "Backup copy .bak"),
            Item::Autosave => ("Автосохранение", "Autosave"),
            Item::AutosaveDelay => ("Задержка автосохранения", "Autosave delay"),
            Item::FilesAll => ("Панель: все файлы", "Panel: all files"),
            Item::FilesWidth => ("Панель: ширина", "Panel: width"),
            Item::FilesGit => ("Панель: состояние git", "Panel: git status"),
            Item::RestoreTabs => ("Вкладки прошлого сеанса", "Reopen last tabs"),
            Item::ConsoleShell => ("Консоль: оболочка", "Console: shell"),
            Item::ConsoleHeight => ("Консоль: высота, %", "Console: height, %"),
            Item::ConsoleWidth => ("Консоль справа: ширина, %", "Side console: width, %"),
            Item::OpenFile => ("Открыть файл настроек", "Open the settings file"),
        };
        match self {
            Self::Ru => ru,
            Self::En => en,
        }
    }

    /// Значение параметра, как его видит пользователь.
    pub fn setting_value(self, item: Item, values: &Values) -> String {
        let s = self.strings();
        let flag = |on: bool| if on { s.yes } else { s.no }.to_owned();
        match item {
            Item::Language => match values.lang {
                None => s.auto.to_owned(),
                Some(Self::Ru) => "русский".to_owned(),
                Some(Self::En) => "English".to_owned(),
            },
            Item::Theme => values.theme.clone(),
            Item::TabWidth => values.tab_width.to_string(),
            Item::Wrap => flag(values.wrap),
            Item::LineNumbers => flag(values.line_numbers),
            Item::PreviewWidth if values.preview_width == 0 => s.whole_width.to_owned(),
            Item::PreviewWidth => values.preview_width.to_string(),
            Item::Images => match values.images {
                Wanted::Auto => s.auto.to_owned(),
                Wanted::Off => s.no.to_owned(),
                forced => forced.name().unwrap_or_default().to_owned(),
            },
            Item::Backup => flag(values.backup),
            Item::Autosave => flag(values.autosave),
            Item::AutosaveDelay => format!("{} {}", values.autosave_delay, s.seconds),
            Item::FilesAll => flag(values.files_all),
            Item::FilesWidth => values.files_width.to_string(),
            Item::FilesGit => flag(values.files_git),
            Item::RestoreTabs => flag(values.restore_tabs),
            Item::ConsoleShell if values.console_shell.is_empty() => {
                format!("{} ({})", s.auto, crate::console::default_shell())
            }
            Item::ConsoleShell => values.console_shell.clone(),
            Item::ConsoleHeight => values.console_height.to_string(),
            Item::ConsoleWidth => values.console_width.to_string(),
            Item::OpenFile => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_follows_locale() {
        assert_eq!(Lang::from_locale(Some("ru-RU")), Lang::Ru);
        assert_eq!(Lang::from_locale(Some("ru_RU.UTF-8")), Lang::Ru);
        assert_eq!(Lang::from_locale(Some("en-US")), Lang::En);
        assert_eq!(Lang::from_locale(None), Lang::En);
    }
}
