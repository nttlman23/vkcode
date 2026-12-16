//! Окно выбора: строка ввода и список, который она сужает.

use std::ops::Range;
use std::path::PathBuf;

use crate::command::Command;
use crate::key::{Chord, Key, latin_by_position};

const PAGE: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Files,
    Commands,
    /// Найденное в файлах проекта.
    Hits,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    File(PathBuf),
    Command(Command),
    /// Строка файла, номер с нуля.
    Line(PathBuf, usize),
}

#[derive(Debug, Clone)]
pub struct Item {
    pub text: String,
    /// Справа, серым: клавиши команды.
    pub note: String,
    pub pick: Pick,
    /// Текст строчными буквами, символ в символ.
    folded: Vec<char>,
}

impl Item {
    pub fn new(text: String, note: String, pick: Pick) -> Self {
        Self {
            folded: text.chars().map(fold).collect(),
            text,
            note,
            pick,
        }
    }
}

/// Один символ строчной буквой: длина текста не меняется.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Строка списка: номер пункта и совпавшие символы.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub item: usize,
    pub marked: Vec<usize>,
}

#[derive(Debug)]
pub struct Picker {
    pub kind: Kind,
    pub title: String,
    /// Каталог, от которого отсчитаны пути.
    pub root: PathBuf,
    pub text: String,
    /// Курсор в строке ввода, байты.
    pub cursor: usize,
    pub items: Vec<Item>,
    pub shown: Vec<Shown>,
    pub selected: usize,
    /// Пункты ещё приходят.
    pub loading: bool,
    /// Показано не всё.
    pub cut: bool,
    /// Этот пункт выбрать, как только он придёт.
    pub wanted: Option<Pick>,
}

/// Что получилось после нажатия.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Open,
    Close,
    Picked,
}

fn boundary(text: &[char], at: usize) -> bool {
    at == 0 || !text[at - 1].is_alphanumeric()
}

fn substring(text: &[char], word: &[char]) -> Option<usize> {
    let starts = || {
        (0..(text.len() + 1).saturating_sub(word.len())).filter(|&i| text[i..].starts_with(word))
    };
    starts()
        .find(|&i| boundary(text, i))
        .or_else(|| starts().next())
}

/// Место слова в тексте и насколько оно там хорошо: сначала имя файла, потом
/// путь; сначала подряд, потом буквы вразбивку.
fn place(text: &[char], name: usize, word: &[char]) -> Option<(u32, Vec<usize>)> {
    let run = |start: usize| (start..start + word.len()).collect::<Vec<_>>();
    if let Some(at) = substring(&text[name..], word) {
        let at = name + at;
        let score = match () {
            _ if at == name && word.len() == text.len() - name => 1000,
            _ if at == name => 900,
            _ if boundary(text, at) => 800,
            _ => 700,
        };
        return Some((score, run(at)));
    }
    if let Some(at) = substring(text, word) {
        return Some((if boundary(text, at) { 600 } else { 500 }, run(at)));
    }
    let scattered = |from: usize| {
        let mut at = from;
        let mut marked = Vec::new();
        for c in word {
            at += text[at..].iter().position(|t| t == c)?;
            marked.push(at);
            at += 1;
        }
        Some(marked)
    };
    let (base, marked) = match scattered(name) {
        Some(marked) => (300, marked),
        None => (100, scattered(0)?),
    };
    // Чем больше букв в началах слов и подряд, тем лучше.
    let good = marked.iter().enumerate();
    let good = good.filter(|(i, at)| boundary(text, **at) || (*i > 0 && marked[i - 1] + 1 == **at));
    let share = good.count() * 100 / word.len().max(1);
    Some((base + share as u32, marked))
}

impl Picker {
    pub fn new(kind: Kind, title: &str) -> Self {
        Self {
            kind,
            title: title.to_owned(),
            root: PathBuf::new(),
            text: String::new(),
            cursor: 0,
            items: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            loading: false,
            cut: false,
            wanted: None,
        }
    }

    /// Что ищется и номер строки: `main.rs:42`.
    pub fn wish(&self) -> (&str, Option<usize>) {
        if self.kind == Kind::Files
            && let Some((name, line)) = self.text.rsplit_once(':')
            && line.chars().all(|c| c.is_ascii_digit())
        {
            return (name, line.parse().ok());
        }
        (&self.text, None)
    }

    pub fn add(&mut self, items: Vec<Item>) {
        if items.is_empty() {
            return;
        }
        let first = self.items.len();
        self.items.extend(items);
        if self.wish().0.trim().is_empty() {
            let added = (first..self.items.len()).map(|item| Shown {
                item,
                marked: Vec::new(),
            });
            self.shown.extend(added);
        } else {
            let chosen = self.chosen().map(|i| i.pick.clone());
            self.filter();
            // Пришедшее не сбивает выбранное пользователем.
            if self.selected_by_hand() {
                self.select(chosen.as_ref());
            }
        }
        if let Some(wanted) = self.wanted.clone()
            && self.select(Some(&wanted))
        {
            self.wanted = None;
        }
    }

    fn selected_by_hand(&self) -> bool {
        self.selected > 0
    }

    fn select(&mut self, pick: Option<&Pick>) -> bool {
        let at = self
            .shown
            .iter()
            .position(|s| Some(&self.items[s.item].pick) == pick);
        self.selected = at.unwrap_or(self.selected);
        at.is_some()
    }

    pub fn chosen(&self) -> Option<&Item> {
        self.shown.get(self.selected).map(|s| &self.items[s.item])
    }

    /// Отбирает пункты, в которых есть все слова строки ввода.
    fn filter(&mut self) {
        let words: Vec<Vec<char>> = self
            .wish()
            .0
            .split_whitespace()
            .map(|w| w.chars().map(fold).collect())
            .collect();
        self.shown = self.matching(&words);
        // Забыли переключить раскладку.
        if self.shown.is_empty() {
            let latin = |w: &Vec<char>| w.iter().map(|c| latin_by_position(*c)).collect();
            let other: Vec<Vec<char>> = words.iter().map(latin).collect();
            if other != words {
                self.shown = self.matching(&other);
            }
        }
        self.selected = self.selected.min(self.shown.len().saturating_sub(1));
    }

    fn matching(&self, words: &[Vec<char>]) -> Vec<Shown> {
        let mut found: Vec<(u32, usize, Shown)> = Vec::new();
        for (item, entry) in self.items.iter().enumerate() {
            let text = &entry.folded;
            let name = match self.kind {
                Kind::Files => text.iter().rposition(|c| matches!(c, '/' | '\\')),
                _ => None,
            };
            let name = name.map_or(0, |i| i + 1);
            let places: Option<Vec<_>> = words.iter().map(|w| place(text, name, w)).collect();
            let Some(places) = places else { continue };
            let score = places.iter().map(|(s, _)| *s).min().unwrap_or(0);
            // Найденные строки отбираются только по словам целиком.
            if self.kind == Kind::Hits && !words.is_empty() && score < 500 {
                continue;
            }
            let mut marked: Vec<usize> = places.into_iter().flat_map(|(_, m)| m).collect();
            marked.sort_unstable();
            marked.dedup();
            found.push((score, text.len(), Shown { item, marked }));
        }
        // Найденное остаётся по порядку файлов, а без слов и остальное.
        if self.kind != Kind::Hits && !words.is_empty() {
            found.sort_by_key(|(score, len, _)| (std::cmp::Reverse(*score), *len));
        }
        found.into_iter().map(|(.., shown)| shown).collect()
    }

    pub fn insert(&mut self, text: &str) {
        let line = text.lines().next().unwrap_or_default();
        let clean: String = line.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        self.typed();
    }

    fn remove(&mut self, range: Range<usize>) {
        self.cursor = range.start;
        self.text.replace_range(range, "");
        self.typed();
    }

    fn typed(&mut self) {
        self.selected = 0;
        self.wanted = None;
        self.filter();
    }

    pub fn move_by(&mut self, delta: isize) {
        let last = self.shown.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
        self.wanted = None;
    }

    pub fn key(&mut self, chord: Chord) -> Answer {
        let last = self.shown.len().saturating_sub(1);
        let before = self.text[..self.cursor].char_indices().next_back();
        let prev = before.map_or(0, |(i, _)| i);
        let after = self.text[self.cursor..].chars().next();
        let next = self.cursor + after.map_or(0, char::len_utf8);
        match chord.key {
            Key::Esc => return Answer::Close,
            Key::Enter if self.chosen().is_some() => return Answer::Picked,
            Key::Up if self.selected == 0 => self.move_by(last as isize),
            Key::Up => self.move_by(-1),
            Key::Down | Key::Tab if self.selected == last => self.selected = 0,
            Key::Down | Key::Tab => self.move_by(1),
            Key::PageUp => self.move_by(-(PAGE as isize)),
            Key::PageDown => self.move_by(PAGE as isize),
            Key::Left => self.cursor = prev,
            Key::Right => self.cursor = next,
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = self.text.len(),
            Key::Backspace if self.cursor > 0 => self.remove(prev..self.cursor),
            Key::Delete if next > self.cursor => self.remove(self.cursor..next),
            _ => {
                if let Some(c) = chord.text() {
                    self.insert(c.encode_utf8(&mut [0; 4]));
                }
            }
        }
        Answer::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Picker {
        let mut p = Picker::new(Kind::Files, "");
        let item = |n: &&str| Item::new((*n).into(), String::new(), Pick::File(n.into()));
        p.add(names.iter().map(item).collect());
        p
    }

    fn shown(p: &Picker) -> Vec<&str> {
        p.shown.iter().map(|s| &*p.items[s.item].text).collect()
    }

    #[test]
    fn name_comes_before_path_and_runs_before_letters() {
        let mut p = files(&[
            "app/other.rs",
            "src/a_p_p.rs",
            "src/app.rs",
            "src/myapp.rs",
            "src/app/tabs.rs",
        ]);
        p.insert("app");
        assert_eq!(
            shown(&p),
            [
                "src/app.rs",
                "src/myapp.rs",
                "app/other.rs",
                "src/app/tabs.rs",
                "src/a_p_p.rs"
            ]
        );
        assert_eq!(p.shown[0].marked, [4, 5, 6]);
        p.insert(" tab");
        assert_eq!(shown(&p), ["src/app/tabs.rs"]);
    }

    #[test]
    fn wrong_layout_and_line_number_are_understood() {
        let mut p = files(&["README.md", "main.rs"]);
        p.insert("куфв");
        assert_eq!(shown(&p), ["README.md"]);
        let mut p = files(&["README.md", "main.rs"]);
        p.insert("main:42");
        assert_eq!(shown(&p), ["main.rs"]);
        assert_eq!(p.wish(), ("main", Some(42)));
    }

    #[test]
    fn new_items_do_not_move_the_choice() {
        let mut p = files(&["b1", "b2"]);
        p.insert("b");
        p.key("down".parse().unwrap());
        p.add(vec![Item::new(
            "b".into(),
            String::new(),
            Pick::File("b".into()),
        )]);
        assert_eq!(p.chosen().unwrap().text, "b2");
        assert_eq!(p.key("enter".parse().unwrap()), Answer::Picked);
        p.insert("нет такого");
        assert_eq!(p.key("enter".parse().unwrap()), Answer::Open);
        assert_eq!(p.key("down".parse().unwrap()), Answer::Open);
    }

    #[test]
    fn wanted_item_is_selected_when_it_comes() {
        let mut p = files(&["a"]);
        p.wanted = Some(Pick::File("c".into()));
        let item = |n: &str| Item::new(n.into(), String::new(), Pick::File(n.into()));
        p.add(vec![item("b")]);
        assert_eq!(p.selected, 0);
        p.add(vec![item("c"), item("d")]);
        assert_eq!(p.chosen().unwrap().text, "c");
    }
}
