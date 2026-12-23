//! Вкладки открытых файлов и две половины поля текста.
//!
//! Документ в фокусе живёт прямо в полях [`App`], и весь остальной код
//! работает с ним как с единственным. Остальные вкладки хранятся здесь и при
//! переключении меняются с ним местами.
//!
//! Состояние документа делится на файл ([`FilePart`]: текст, история правок,
//! кодировка, состояние на диске, копия для восстановления) и вид
//! ([`ViewPart`]: курсор, прокрутка, режим). Один файл можно открыть в обеих
//! половинах: файл у них общий и переходит к той, что в фокусе, а вид у
//! каждой свой.

use std::mem;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{App, TextArea, load};
use crate::buffer::Buffer;
use crate::code::SourceColors;
use crate::command::Mode;
use crate::dialog::{Location, Spot, Then};
use crate::encoding::{Enc, Format};
use crate::file::{Change, Disk};
use crate::mdline::States;
use crate::pane::Pane;
use crate::recovery::{Orphan, Recovery};
use crate::session::{self, Session};
use crate::view::{Place, Viewport};

/// Доля левой половины, проценты: по умолчанию и пределы.
pub const RATIO: u16 = 50;
pub const RATIO_MIN: u16 = 15;
pub const RATIO_MAX: u16 = 85;

/// Знак закрытия вкладки.
pub const CLOSE: &str = "×";

pub(super) fn next_file_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Одно и то же ли это место на диске.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

macro_rules! exchange {
    ($a:expr, $b:expr; $($field:ident),* $(,)?) => {
        $(mem::swap(&mut $a.$field, &mut $b.$field);)*
    };
}

/// Файл документа: общий у всех его видов.
pub(super) struct FilePart {
    file_id: u64,
    path: Option<PathBuf>,
    buffer: Buffer,
    states: States,
    colors: SourceColors,
    colors_unfinished: bool,
    format: Format,
    saved_format: Format,
    indent_rules: crate::indent::Rules,
    changes: crate::changes::Changes,
    forced: Option<Enc>,
    lossy: bool,
    disk: Option<Disk>,
    disk_differs: bool,
    next_check: Instant,
    recovery: Option<Recovery>,
    recovery_failed: bool,
    orphan: Option<Orphan>,
    ask_later: bool,
    autosave_state: Option<super::protect::Autosave>,
}

impl FilePart {
    /// Пустой безымянный документ.
    fn blank(state_dir: Option<&Path>) -> Self {
        Self {
            file_id: next_file_id(),
            path: None,
            buffer: Buffer::new(""),
            states: States::default(),
            colors: SourceColors::default(),
            colors_unfinished: false,
            format: Format::UTF8,
            saved_format: Format::UTF8,
            indent_rules: crate::indent::Rules::default(),
            changes: crate::changes::Changes::default(),
            forced: None,
            lossy: false,
            disk: None,
            disk_differs: false,
            next_check: Instant::now(),
            recovery: state_dir.map(|dir| Recovery::new(dir.to_owned(), None)),
            recovery_failed: false,
            orphan: None,
            ask_later: false,
            autosave_state: None,
        }
    }

    fn is_modified(&self) -> bool {
        self.buffer.is_modified() || self.format != self.saved_format || self.disk_differs
    }

    /// На диске другое содержимое, а своих правок, которые жаль потерять, нет.
    fn is_outdated(&mut self) -> bool {
        let kept = self.disk_differs && self.disk.is_some();
        let own = self.buffer.is_modified() || self.format != self.saved_format || kept;
        let Some(path) = self.path.as_deref().filter(|_| !own) else {
            return false;
        };
        match Disk::check(path, self.disk) {
            Change::Content(_) => true,
            Change::Touched(disk) => {
                self.disk = Some(disk);
                false
            }
            Change::None | Change::Gone => false,
        }
    }
}

/// Вид документа: у каждой вкладки свой.
pub(super) struct ViewPart {
    /// Курсор и начало выделения.
    caret: (usize, Option<usize>),
    view: Viewport,
    pane: Pane,
    mode: Mode,
    search: Option<crate::search::Search>,
    last_empty_hit: Option<usize>,
    history: Vec<Location>,
    area: TextArea,
    goal: Option<usize>,
    follow: bool,
    origin: u16,
    bar: Option<TextArea>,
}

/// Вкладка не в фокусе.
pub(super) struct Tab {
    file_id: u64,
    /// `None`: файл у другого вида того же файла.
    file: Option<FilePart>,
    view: ViewPart,
}

enum Slot {
    /// Документ в полях [`App`].
    Live,
    Stashed(Box<Tab>),
}

struct Group {
    slots: Vec<Slot>,
    active: usize,
}

/// Строка вкладок на экране: где какая и где её знак закрытия.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabPlace {
    pub index: usize,
    pub x: u16,
    pub width: u16,
    /// Колонка знака закрытия.
    pub close: u16,
}

/// Название вкладки для строки вкладок.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabTitle {
    pub name: String,
    pub modified: bool,
    pub active: bool,
}

/// Половина на экране.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupPlace {
    pub group: usize,
    /// Строка вкладок, если она показана.
    pub bar: Option<TextArea>,
    pub text: TextArea,
}

pub struct Tabs {
    groups: Vec<Group>,
    focus: usize,
    /// Доля левой половины, проценты.
    ratio: u16,
    /// Где половины и граница между ними на последней отрисовке.
    places: Vec<GroupPlace>,
    divider: Option<TextArea>,
    /// Границу тянут мышью.
    dragging: bool,
    /// Половина не в фокусе ещё не дорисована.
    other_busy: bool,
    /// При выходе решено не сохранять эти файлы.
    discarded: Vec<u64>,
    /// Когда снова искать изменения файлов не в фокусе.
    next_check: Instant,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            groups: vec![Group {
                slots: vec![Slot::Live],
                active: 0,
            }],
            focus: 0,
            ratio: RATIO,
            places: Vec::new(),
            divider: None,
            dragging: false,
            other_busy: false,
            discarded: Vec::new(),
            next_check: Instant::now(),
        }
    }
}

/// Ширина названия вкладки на экране: ` имя* × `.
fn title_text(title: &TabTitle) -> String {
    let mark = if title.modified { "*" } else { "" };
    format!(" {}{mark} {CLOSE} ", title.name)
}

/// Раскладка вкладок в строке шириной `width`: выбранная всегда видна,
/// слева убираются те, что не помещаются.
pub fn lay_out(titles: &[TabTitle], x: u16, width: u16) -> Vec<(TabPlace, String)> {
    use unicode_width::UnicodeWidthStr;
    let texts: Vec<String> = titles.iter().map(title_text).collect();
    let widths: Vec<u16> = texts.iter().map(|t| t.width() as u16).collect();
    let active = titles.iter().position(|t| t.active).unwrap_or(0);
    let mut first = 0;
    while first < active && widths[first..=active].iter().sum::<u16>() > width {
        first += 1;
    }
    let mut out = Vec::new();
    let mut at = x;
    for index in first..texts.len() {
        let room = (x + width).saturating_sub(at);
        if room == 0 {
            break;
        }
        let w = widths[index].min(room);
        // Знак закрытия: предпоследняя колонка полного названия.
        let close = at + widths[index] - 2;
        out.push((
            TabPlace {
                index,
                x: at,
                width: w,
                close,
            },
            texts[index].clone(),
        ));
        at += w;
    }
    out
}

impl App {
    // --- Обмен документами ---

    fn swap_file(&mut self, f: &mut FilePart) {
        exchange!(self, f;
            file_id, path, buffer, states, colors, colors_unfinished, format,
            saved_format, indent_rules, changes, forced, lossy, disk, disk_differs, next_check, recovery,
            recovery_failed, orphan, ask_later, autosave_state,
        );
    }

    /// Меняет документ в полях с вкладкой. Без `file` меняется только вид, а
    /// текст остаётся: это второй вид того же файла. Повторный вызов с теми
    /// же частями возвращает всё как было.
    fn swap_doc(&mut self, file: Option<&mut FilePart>, view: &mut ViewPart) {
        let caret = self.buffer.caret();
        if let Some(file) = file {
            self.swap_file(file);
        }
        self.buffer.set_caret(view.caret);
        view.caret = caret;
        exchange!(self, view;
            view, pane, mode, search, last_empty_hit, history, area, goal, follow,
            origin, bar,
        );
    }

    fn blank_view(&self) -> ViewPart {
        let mut pane = Pane::default();
        pane.set_graphics(self.pane.graphics().cloned());
        ViewPart {
            caret: (0, None),
            view: Viewport::new(self.view.settings),
            pane,
            mode: Mode::Edit,
            search: None,
            last_empty_hit: None,
            history: Vec::new(),
            area: TextArea::default(),
            goal: None,
            follow: true,
            origin: 0,
            bar: None,
        }
    }

    /// Ещё один вид документа в фокусе: то же место, тот же режим.
    fn twin_view(&self) -> ViewPart {
        let mut view = self.blank_view();
        view.caret = self.buffer.caret();
        view.mode = self.mode;
        view.view.top = self.view.top;
        view.view.left = self.view.left;
        view.pane.reset(self.path.clone());
        if self.mode == Mode::View {
            view.pane.show(self.pane.source_at_top(), 0);
        }
        view
    }

    /// Записывает копию для восстановления сразу: вкладка уходит в фон, а
    /// фоновую работу делает только документ в фокусе.
    fn keep_recovery_now(&mut self) {
        if !self.is_modified() {
            return;
        }
        let (meta, revision, rope) = (self.meta(), self.buffer.revision(), self.buffer.rope());
        if let Some(r) = &mut self.recovery {
            let _ = r.write_now(revision, meta, rope);
        }
    }

    /// Убирает документ из полей во вкладку.
    fn take_live(&mut self) -> Tab {
        self.keep_recovery_now();
        let mut file = FilePart::blank(None);
        let mut view = self.blank_view();
        self.swap_doc(Some(&mut file), &mut view);
        Tab {
            file_id: file.file_id,
            file: Some(file),
            view,
        }
    }

    /// Где лежит файл с этим номером: вкладка не в фокусе.
    fn holder(&self, file_id: u64) -> Option<(usize, usize)> {
        self.positions().find(|&(g, i)| {
            matches!(&self.tabs.groups[g].slots[i], Slot::Stashed(t) if t.file_id == file_id && t.file.is_some())
        })
    }

    fn positions(&self) -> impl Iterator<Item = (usize, usize)> + use<'_> {
        let groups = &self.tabs.groups;
        (0..groups.len()).flat_map(move |g| (0..groups[g].slots.len()).map(move |i| (g, i)))
    }

    fn stashed(&self, (g, i): (usize, usize)) -> Option<&Tab> {
        match &self.tabs.groups[g].slots[i] {
            Slot::Stashed(tab) => Some(tab),
            Slot::Live => None,
        }
    }

    fn stashed_mut(&mut self, (g, i): (usize, usize)) -> Option<&mut Tab> {
        match &mut self.tabs.groups[g].slots[i] {
            Slot::Stashed(tab) => Some(tab),
            Slot::Live => None,
        }
    }

    /// Ставит вкладку в поля. Её файл, если он у другого вида, переходит к ней.
    fn put_live(&mut self, mut tab: Tab) {
        if tab.file.is_none()
            && let Some(at) = self.holder(tab.file_id)
        {
            tab.file = self.stashed_mut(at).and_then(|t| t.file.take());
        }
        let mut file = tab
            .file
            .take()
            .unwrap_or_else(|| FilePart::blank(self.state_dir.as_deref()));
        self.swap_doc(Some(&mut file), &mut tab.view);
        self.settle_mode();
        self.catch_up();
        self.changes.hurry();
        if self.ask_later {
            self.ask_recovery();
        }
    }

    fn live_position(&self) -> (usize, usize) {
        (self.tabs.focus, self.tabs.groups[self.tabs.focus].active)
    }

    /// Переходит к вкладке.
    pub(super) fn switch_to(&mut self, g: usize, i: usize) {
        if (g, i) == self.live_position() {
            return;
        }
        let Slot::Stashed(target) = mem::replace(&mut self.tabs.groups[g].slots[i], Slot::Live)
        else {
            return;
        };
        let live = self.take_live();
        let (lg, li) = self.live_position();
        self.tabs.groups[lg].slots[li] = Slot::Stashed(Box::new(live));
        self.tabs.focus = g;
        self.tabs.groups[g].active = i;
        self.put_live(*target);
        self.dragging = false;
        self.view_press = None;
        self.bar_drag = false;
    }

    /// Добавляет вкладку за выбранной в половине `g` и переходит к ней.
    fn add_tab(&mut self, g: usize, tab: Tab) {
        let group = &mut self.tabs.groups[g];
        let at = if group.slots.is_empty() {
            0
        } else {
            group.active + 1
        };
        group.slots.insert(at, Slot::Stashed(Box::new(tab)));
        self.switch_to(g, at);
    }

    // --- Сведения для отрисовки ---

    pub fn group_count(&self) -> usize {
        self.tabs.groups.len()
    }

    pub fn focused_group(&self) -> usize {
        self.tabs.focus
    }

    /// Строка вкладок нужна: вкладок больше одной или поле разделено.
    pub fn tab_bar_shown(&self) -> bool {
        self.tabs.groups.len() > 1 || self.tabs.groups[0].slots.len() > 1
    }

    /// Путь и состояние файла с номером `file_id`.
    fn file_info(&self, file_id: u64) -> (Option<&Path>, bool) {
        if self.file_id == file_id {
            return (self.path.as_deref(), self.is_modified());
        }
        let found = self.positions().find_map(|at| {
            let tab = self.stashed(at)?;
            let file = tab.file.as_ref().filter(|_| tab.file_id == file_id)?;
            Some((file.path.as_deref(), file.is_modified()))
        });
        found.unwrap_or((None, false))
    }

    /// Названия вкладок половины `g`.
    pub fn tab_titles(&self, g: usize) -> Vec<TabTitle> {
        let group = &self.tabs.groups[g];
        let untitled = self.lang.strings().untitled;
        group
            .slots
            .iter()
            .enumerate()
            .map(|(i, slot)| {
                let file_id = match slot {
                    Slot::Live => self.file_id,
                    Slot::Stashed(tab) => tab.file_id,
                };
                let (path, modified) = self.file_info(file_id);
                let name = path
                    .and_then(Path::file_name)
                    .map_or_else(|| untitled.to_owned(), |n| n.to_string_lossy().into_owned());
                TabTitle {
                    name: crate::ui::printable(&name),
                    modified,
                    active: i == group.active,
                }
            })
            .collect()
    }

    /// Делит область текста между половинами и запоминает это для мыши.
    pub fn place_groups(&mut self, body: TextArea) -> Vec<GroupPlace> {
        let bar = self.tab_bar_shown() && body.height > 1;
        let split = |x: u16, width: u16, group: usize| {
            let (bar, text) = if bar {
                let bar = TextArea {
                    x,
                    y: body.y,
                    width,
                    height: 1,
                };
                let text = TextArea {
                    x,
                    y: body.y + 1,
                    width,
                    height: body.height - 1,
                };
                (Some(bar), text)
            } else {
                (None, TextArea { x, width, ..body })
            };
            GroupPlace { group, bar, text }
        };
        let places = if self.tabs.groups.len() == 2 && body.width >= 3 {
            let left = (u32::from(body.width) * u32::from(self.tabs.ratio) / 100) as u16;
            let left = left.clamp(1, body.width - 2);
            self.tabs.divider = Some(TextArea {
                x: body.x + left,
                width: 1,
                ..body
            });
            vec![
                split(body.x, left, 0),
                split(body.x + left + 1, body.width - left - 1, 1),
            ]
        } else {
            self.tabs.divider = None;
            vec![split(body.x, body.width, self.tabs.focus)]
        };
        self.tabs.places = places.clone();
        places
    }

    pub fn divider(&self) -> Option<TextArea> {
        self.tabs.divider
    }

    /// Выполняет `f` с документом, показанным в половине `g`, в полях.
    /// Для половины в фокусе это сам документ в фокусе.
    pub fn with_group<R>(&mut self, g: usize, f: impl FnOnce(&mut App) -> R) -> R {
        if g == self.tabs.focus || g >= self.tabs.groups.len() {
            return f(self);
        }
        let at = (g, self.tabs.groups[g].active);
        let Slot::Stashed(mut tab) = mem::replace(&mut self.tabs.groups[g].slots[at.1], Slot::Live)
        else {
            return f(self);
        };
        // Файл у документа в фокусе: тот же текст, свой вид.
        let shared = tab.file.is_none() && tab.file_id == self.file_id;
        let borrowed = match tab.file.is_none() && !shared {
            true => self.holder(tab.file_id),
            false => None,
        };
        if let Some(from) = borrowed {
            tab.file = self.stashed_mut(from).and_then(|t| t.file.take());
        }
        let result = if shared || tab.file.is_some() {
            self.swap_doc(tab.file.as_mut(), &mut tab.view);
            let result = f(self);
            self.swap_doc(tab.file.as_mut(), &mut tab.view);
            result
        } else {
            f(self)
        };
        if let Some(from) = borrowed
            && let Some(holder) = self.stashed_mut(from)
        {
            holder.file = tab.file.take();
        }
        self.tabs.groups[g].slots[at.1] = Slot::Stashed(tab);
        result
    }

    /// Половину не в фокусе нужно дорисовать.
    pub fn set_other_busy(&mut self, busy: bool) {
        self.tabs.other_busy = busy;
    }

    pub(super) fn other_busy(&self) -> bool {
        self.tabs.other_busy
    }

    /// Выполняет `f` с каждым открытым файлом в полях: сначала с тем, что в
    /// фокусе, потом с остальными.
    pub(super) fn each_file(&mut self, mut f: impl FnMut(&mut App)) {
        f(self);
        let all: Vec<_> = self.positions().collect();
        for at in all {
            self.with_tab(at, &mut f);
        }
    }

    /// Выполняет `f` с файлом вкладки не в фокусе в полях. Вкладка без своего
    /// файла пропускается.
    pub(super) fn with_tab(&mut self, at: (usize, usize), f: impl FnOnce(&mut App)) {
        let blank = self.blank_view();
        let Some(tab) = self.stashed_mut(at) else {
            return;
        };
        let Some(mut file) = tab.file.take() else {
            return;
        };
        let mut view = mem::replace(&mut tab.view, blank);
        self.swap_doc(Some(&mut file), &mut view);
        f(self);
        self.swap_doc(Some(&mut file), &mut view);
        if let Some(tab) = self.stashed_mut(at) {
            tab.file = Some(file);
            tab.view = view;
        }
    }

    /// Вкладки не в фокусе, файлы которых изменились на диске, а своих правок
    /// в них нет.
    pub(super) fn outdated_tabs(&mut self) -> Vec<(usize, usize)> {
        let all: Vec<_> = self.positions().collect();
        all.into_iter()
            .filter(|at| {
                let file = self.stashed_mut(*at).and_then(|t| t.file.as_mut());
                file.is_some_and(FilePart::is_outdated)
            })
            .collect()
    }
}

impl Tabs {
    /// Пора ли проверить файлы вкладок не в фокусе; следующий раз через `interval`.
    pub(super) fn is_check_due(&mut self, now: Instant, interval: Duration) -> bool {
        let due = now >= self.next_check;
        if due {
            self.next_check = now + interval;
        }
        due
    }

    /// Виды вкладок не в фокусе.
    pub(super) fn views_mut(&mut self) -> impl Iterator<Item = &mut Viewport> {
        self.groups.iter_mut().flat_map(|g| {
            g.slots.iter_mut().filter_map(|slot| match slot {
                Slot::Stashed(tab) => Some(&mut tab.view.view),
                Slot::Live => None,
            })
        })
    }
}

impl App {
    // --- Открытие ---

    /// Документ пуст и без имени: файл открывается прямо в нём.
    fn is_blank(&self) -> bool {
        self.path.is_none()
            && self.buffer.is_empty()
            && !self.is_modified()
            && self.orphan.is_none()
    }

    /// Путь вкладки: её файла или другого вида того же файла.
    fn tab_path(&self, at: (usize, usize)) -> Option<PathBuf> {
        let file_id = match self.stashed(at) {
            Some(tab) => tab.file_id,
            None => self.file_id,
        };
        self.file_info(file_id).0.map(Path::to_owned)
    }

    /// Номер открытого файла по пути.
    fn open_file_id(&self, path: &Path) -> Option<u64> {
        if self.path.as_deref().is_some_and(|p| same_file(p, path)) {
            return Some(self.file_id);
        }
        self.positions().find_map(|at| {
            let tab = self.stashed(at)?;
            let file = tab.file.as_ref()?;
            file.path
                .as_deref()
                .is_some_and(|p| same_file(p, path))
                .then_some(tab.file_id)
        })
    }

    /// Делает файл документом в фокусе: вкладка с ним в этой половине,
    /// второй вид уже открытого в другой половине или новая вкладка.
    /// `false`: открыть не удалось, причина в сообщении.
    pub(super) fn open_path(&mut self, path: &Path) -> bool {
        self.open_path_in(self.tabs.focus, path)
    }

    fn open_path_in(&mut self, g: usize, path: &Path) -> bool {
        let here = (0..self.tabs.groups[g].slots.len())
            .find(|&i| self.tab_path((g, i)).is_some_and(|p| same_file(&p, path)));
        if let Some(i) = here {
            self.switch_to(g, i);
            return true;
        }
        if let Some(file_id) = self.open_file_id(path) {
            let view = {
                let mut view = self.blank_view();
                view.mode = self.mode;
                view.pane.reset(Some(path.to_owned()));
                view
            };
            self.add_tab(
                g,
                Tab {
                    file_id,
                    file: None,
                    view,
                },
            );
            return true;
        }
        let s = self.lang.strings();
        if !path.exists() {
            self.message = Some(format!("{}: {}", path.display(), s.no_such_file));
            return false;
        }
        let loaded = match load(path, None, self.lang) {
            Ok(loaded) => loaded,
            Err(e) => {
                self.message = Some(e.to_string());
                return false;
            }
        };
        if !self.is_blank() || g != self.tabs.focus {
            let file = FilePart::blank(self.state_dir.as_deref());
            let tab = Tab {
                file_id: file.file_id,
                file: Some(file),
                view: ViewPart {
                    mode: self.mode,
                    ..self.blank_view()
                },
            };
            self.add_tab(g, tab);
        }
        self.pane.reset(Some(path.to_owned()));
        self.open_other(path.to_owned(), loaded);
        true
    }

    // --- Вкладки между запусками ---

    /// Запоминает открытые файлы каталога, с которым запущена программа.
    pub(super) fn store_session(&self) {
        let Some(file) = self.session.as_deref() else {
            return;
        };
        if self.values.restore_tabs {
            session::store(file, &self.session_now());
        }
    }

    fn session_now(&self) -> Session {
        let absolute = |p: PathBuf| std::path::absolute(&p).unwrap_or(p);
        let sample = self.sample();
        let groups = (0..self.tabs.groups.len()).map(|g| {
            let group = &self.tabs.groups[g];
            let mut out = session::Group::default();
            for i in 0..group.slots.len() {
                // Безымянного документа на диске нет, его хранит восстановление.
                let Some(path) = self.tab_path((g, i)) else {
                    continue;
                };
                if sample.as_ref() == Some(&path) {
                    continue;
                }
                if i == group.active {
                    out.active = out.tabs.len();
                }
                let (cursor, top, mode) = match self.stashed((g, i)) {
                    Some(tab) => (tab.view.caret.0, tab.view.view.top.line, tab.view.mode),
                    None => (self.buffer.cursor(), self.view.top.line, self.mode),
                };
                out.tabs.push(session::Tab {
                    path: absolute(path),
                    cursor,
                    top,
                    view: mode == Mode::View,
                });
            }
            out
        });
        Session {
            groups: groups.collect(),
            focus: self.tabs.focus,
            ratio: self.tabs.ratio,
        }
    }

    /// Открывает вкладки прошлого сеанса. Исчезнувшие файлы пропускаются.
    pub(super) fn restore_session(&mut self) {
        let saved = self.session.as_deref().filter(|_| self.values.restore_tabs);
        let Some(saved) = saved.and_then(session::load) else {
            return;
        };
        // Найдены правки безымянного документа: о них спрашивают первыми.
        let unnamed = self.orphan.is_some();
        let message = self.message.clone();
        let mut focus = None;
        let mut actives = Vec::new();
        for (number, group) in saved.groups.iter().enumerate() {
            let mut g = None;
            let mut active = None;
            for (i, tab) in group.tabs.iter().enumerate() {
                if !tab.path.is_file() {
                    continue;
                }
                // Вторая половина появляется вместе с первым файлом в ней.
                if g.is_none() && !actives.is_empty() {
                    self.tabs.groups.push(Group {
                        slots: Vec::new(),
                        active: 0,
                    });
                }
                let at = *g.get_or_insert(self.tabs.groups.len() - 1);
                if !self.open_path_in(at, &tab.path) {
                    continue;
                }
                let len = self.buffer.len();
                self.buffer.set_caret((tab.cursor.min(len), None));
                self.view.top = Place {
                    line: tab.top.min(self.buffer.line_count() - 1),
                    row: 0,
                };
                let view = tab.view && self.has_preview();
                self.mode = if view { Mode::View } else { Mode::Edit };
                if view {
                    self.enter_view();
                }
                if i == group.active || active.is_none() {
                    active = Some(self.live_position());
                }
            }
            if let Some(active) = active {
                actives.push(active);
                if number == saved.focus {
                    focus = Some(active);
                }
            }
        }
        // Вторая половина могла остаться без файлов, если они не прочитались.
        if self.tabs.groups.last().is_some_and(|g| g.slots.is_empty()) {
            self.tabs.groups.pop();
        }
        for &(g, i) in &actives {
            self.switch_to(g, i);
        }
        if let Some((g, i)) = focus {
            self.switch_to(g, i);
        }
        self.tabs.ratio = saved.ratio.clamp(RATIO_MIN, RATIO_MAX);
        if unnamed {
            self.switch_to(0, 0);
        }
        if !actives.is_empty() {
            self.leave_files();
        }
        // О правках прерванного сеанса каждый файл спросит, когда до него дойдут.
        self.dialog = None;
        self.message = message;
        self.each_file(|app| app.ask_later = app.orphan.is_some());
        if self.ask_later {
            self.ask_recovery();
        }
    }

    // --- Команды ---

    /// Ctrl+\: делит поле, второй половине тот же файл; если уже поделено,
    /// переходит в другую половину.
    pub(super) fn split_or_switch(&mut self) {
        if self.tabs.groups.len() == 2 {
            let other = 1 - self.tabs.focus;
            let active = self.tabs.groups[other].active;
            return self.switch_to(other, active);
        }
        let tab = Tab {
            file_id: self.file_id,
            file: None,
            view: self.twin_view(),
        };
        self.tabs.groups.push(Group {
            slots: Vec::new(),
            active: 0,
        });
        self.add_tab(1, tab);
    }

    /// Следующая или предыдущая вкладка половины в фокусе, по кругу.
    pub(super) fn next_tab(&mut self, forward: bool) {
        let g = self.tabs.focus;
        let n = self.tabs.groups[g].slots.len();
        if n < 2 {
            return;
        }
        let active = self.tabs.groups[g].active;
        let next = if forward {
            (active + 1) % n
        } else {
            (active + n - 1) % n
        };
        self.switch_to(g, next);
    }

    /// Другой вид того же файла, кроме документа в фокусе.
    fn twin_of_live(&self) -> Option<(usize, usize)> {
        let live = self.live_position();
        self.positions()
            .find(|&at| at != live && self.stashed(at).is_some_and(|t| t.file_id == self.file_id))
    }

    /// Ctrl+W: закрывает вкладку в фокусе, при несохранённых правках спросив.
    pub(super) fn close_tab(&mut self) {
        if self.twin_of_live().is_none() && self.is_modified() {
            self.ask_unsaved(Then::CloseTab);
        } else {
            self.close_tab_now();
        }
    }

    /// Закрывает вкладку в фокусе без вопросов.
    pub(super) fn close_tab_now(&mut self) {
        let twin = self.twin_of_live();
        let (g, i) = self.live_position();
        let mut tab = self.take_live();
        match twin {
            // Файл остаётся у другого вида.
            Some(at) => {
                if let Some(other) = self.stashed_mut(at) {
                    other.file = tab.file.take();
                }
            }
            None => {
                if let Some(r) = tab.file.as_mut().and_then(|f| f.recovery.as_mut()) {
                    r.clear();
                }
            }
        }
        self.tabs.groups[g].slots.remove(i);
        let left = self.tabs.groups[g].slots.len();
        let (g, i) = if left > 0 {
            (g, i.min(left - 1))
        } else if self.tabs.groups.len() > 1 {
            self.tabs.groups.remove(g);
            (0, self.tabs.groups[0].active)
        } else {
            // Последняя вкладка: остаётся пустой документ.
            let file = FilePart::blank(self.state_dir.as_deref());
            let view = self.blank_view();
            self.tabs.groups[g].slots.push(Slot::Stashed(Box::new(Tab {
                file_id: file.file_id,
                file: Some(file),
                view,
            })));
            (g, 0)
        };
        let Slot::Stashed(target) = mem::replace(&mut self.tabs.groups[g].slots[i], Slot::Live)
        else {
            unreachable!("only the closed tab was live");
        };
        self.tabs.focus = g;
        self.tabs.groups[g].active = i;
        self.put_live(*target);
    }

    /// Закрывает файл во всех вкладках без вопросов. Если он был в фокусе,
    /// возвращает к `before`.
    pub(super) fn close_file(&mut self, path: &Path, before: Option<&Path>) {
        let Some(file_id) = self.open_file_id(path) else {
            return;
        };
        let focus = match self.file_id == file_id {
            true => before.and_then(|p| self.open_file_id(p)),
            false => Some(self.file_id),
        };
        let position = |app: &App, id| {
            let live = (app.file_id == id).then(|| app.live_position());
            let mut all = app.positions();
            live.or_else(|| all.find(|at| app.stashed(*at).is_some_and(|t| t.file_id == id)))
        };
        while let Some((g, i)) = position(self, file_id) {
            self.switch_to(g, i);
            self.close_tab_now();
        }
        if let Some((g, i)) = focus.and_then(|id| position(self, id)) {
            self.switch_to(g, i);
        }
    }

    // --- Выход ---

    /// Выход: о каждом файле с несохранёнными правками спрашивается по очереди.
    pub(super) fn quit(&mut self) {
        self.tabs.discarded.clear();
        self.quit_next();
    }

    /// Правки этого файла при выходе не нужны.
    pub(super) fn discard_on_quit(&mut self) {
        self.tabs.discarded.push(self.file_id);
    }

    pub(super) fn quit_next(&mut self) {
        let discarded = &self.tabs.discarded;
        if self.is_modified() && !discarded.contains(&self.file_id) {
            return self.ask_unsaved(Then::Quit);
        }
        let next = self.positions().find(|&at| {
            self.stashed(at).is_some_and(|t| {
                t.file
                    .as_ref()
                    .is_some_and(|f| f.is_modified() && !discarded.contains(&f.file_id))
            })
        });
        match next {
            Some((g, i)) => {
                self.switch_to(g, i);
                self.ask_unsaved(Then::Quit);
            }
            None => self.should_quit = true,
        }
    }

    // --- Мышь ---

    /// Нажатие на строке вкладок, на границе половин или в половине не в
    /// фокусе. `true`: нажатие обработано целиком.
    pub(super) fn tabs_mouse(&mut self, mouse: ratatui::crossterm::event::MouseEvent) -> bool {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let (x, y) = (mouse.column, mouse.row);
        let inside =
            |a: TextArea| (a.x..a.x + a.width).contains(&x) && (a.y..a.y + a.height).contains(&y);
        match mouse.kind {
            MouseEventKind::Drag(MouseButton::Left) if self.tabs.dragging => {
                if let (Some(left), Some(right)) =
                    (self.tabs.places.first(), self.tabs.places.last())
                {
                    let start = left.text.x;
                    let width = right.text.x + right.text.width - start;
                    if width > 0 {
                        let ratio = u32::from(x.saturating_sub(start)) * 100 / u32::from(width);
                        self.tabs.ratio = (ratio as u16).clamp(RATIO_MIN, RATIO_MAX);
                    }
                }
                true
            }
            MouseEventKind::Up(MouseButton::Left) if self.tabs.dragging => {
                self.tabs.dragging = false;
                true
            }
            MouseEventKind::Down(MouseButton::Left | MouseButton::Middle)
                if self.dialog.is_none() && !self.help && !self.covered =>
            {
                if self.tabs.divider.is_some_and(inside) {
                    self.tabs.dragging = true;
                    return true;
                }
                let places = self.tabs.places.clone();
                for place in places {
                    if let Some(bar) = place.bar.filter(|b| inside(*b)) {
                        let titles = self.tab_titles(place.group);
                        let hit = lay_out(&titles, bar.x, bar.width)
                            .into_iter()
                            .find(|(p, _)| (p.x..p.x + p.width).contains(&x));
                        if let Some((p, _)) = hit {
                            self.leave_files();
                            self.switch_to(place.group, p.index);
                            let middle =
                                matches!(mouse.kind, MouseEventKind::Down(MouseButton::Middle));
                            if middle || x == p.close {
                                self.close_tab();
                            }
                        }
                        return true;
                    }
                    if place.group != self.tabs.focus && inside(place.text) {
                        let active = self.tabs.groups[place.group].active;
                        self.switch_to(place.group, active);
                        // Нажатие ставит курсор уже в этой половине.
                        return false;
                    }
                }
                false
            }
            _ => false,
        }
    }

    /// Колёсико над половиной не в фокусе прокручивает её, не переходя туда.
    /// `true`: колёсико было там.
    pub(super) fn tabs_wheel(&mut self, x: u16, y: u16, delta: isize) -> bool {
        let inside =
            |a: TextArea| (a.x..a.x + a.width).contains(&x) && (a.y..a.y + a.height).contains(&y);
        let other = self
            .tabs
            .places
            .iter()
            .find(|p| p.group != self.tabs.focus && inside(p.text))
            .map(|p| p.group);
        let Some(g) = other else { return false };
        self.with_group(g, |app| app.scroll_by(delta));
        true
    }
}

/// Документ, куда ведёт переход по ссылке: он уже открыт или будет открыт
/// во вкладке.
pub(super) fn here_of(app: &App) -> Location {
    Location {
        path: app.path.clone(),
        spot: Spot::Src(match app.mode {
            Mode::View => app.pane.source_at_top(),
            Mode::Edit => app.buffer.byte_of(app.buffer.cursor()),
        }),
        back: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(name: &str, active: bool) -> TabTitle {
        TabTitle {
            name: name.into(),
            modified: false,
            active,
        }
    }

    #[test]
    fn active_tab_is_always_visible() {
        let titles: Vec<_> = (0..6)
            .map(|i| title(&format!("файл{i}.md"), i == 5))
            .collect();
        let placed = lay_out(&titles, 10, 40);
        assert!(
            placed
                .iter()
                .any(|(p, _)| p.index == 5 && p.x + p.width <= 50)
        );
        assert!(placed.first().unwrap().0.index > 0);
        let all = lay_out(&titles[..2], 0, 80);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].1, " файл0.md × ");
        assert_eq!(all[0].0.close, all[0].0.x + all[0].0.width - 2);
        assert_eq!(all[1].0.x, all[0].0.width);
        // Узкая строка: обрезается, но не выходит за край.
        let narrow = lay_out(&titles[..1], 3, 5);
        assert_eq!((narrow[0].0.x, narrow[0].0.width), (3, 5));
    }
}
