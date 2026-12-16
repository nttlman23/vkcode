//! Правка кода: операции со строками, отступ, парные скобки, отличия от git.

use std::time::Instant;

use super::App;
use crate::brackets;
use crate::comment;
use crate::files;
use crate::indent::{self, Indent};
use crate::style::Tone;

impl App {
    /// Отступ этого файла.
    pub fn indent(&self) -> Indent {
        let lines = self.buffer.line_heads(0, 256).take(indent::LOOK_LINES);
        let default = self.view.settings.tab_width;
        Indent::choose(self.indent_rules, self.language(), lines, default)
    }

    pub(super) fn read_indent_rules(&mut self) {
        let path = self.path.as_deref();
        self.indent_rules = path.map(indent::editorconfig).unwrap_or_default();
    }

    pub(super) fn toggle_comment(&mut self) {
        let language = self.language();
        let markdown = self.path.as_deref().is_none_or(files::is_markdown);
        let marks = comment::marks(language).filter(|_| language.is_some() || markdown);
        let Some(marks) = marks else {
            self.message = Some(self.lang.strings().no_comments.into());
            return;
        };
        let lines = self.touched_lines();
        let texts: Vec<String> = lines.clone().map(|n| self.buffer.line(n)).collect();
        self.buffer
            .edit_lines(lines, comment::toggle(&texts, marks));
        self.edited();
    }

    pub(super) fn move_lines(&mut self, down: bool) {
        self.buffer.move_lines(self.touched_lines(), down);
        self.edited();
    }

    pub(super) fn duplicate_lines(&mut self) {
        self.buffer.duplicate_lines(self.touched_lines());
        self.edited();
    }

    /// Стоит ли символ в строке или комментарии: скобки там считаются отдельно.
    fn is_inert(&self, line: usize, byte: usize) -> bool {
        let tone = self.colors.tone(line, byte);
        matches!(tone, Some(Tone::String | Tone::Comment))
    }

    /// Скобка под курсором или перед ним и её пара.
    pub fn bracket_pair(&self) -> Option<(usize, usize)> {
        let inert = |line, byte| self.is_inert(line, byte);
        let cursor = self.buffer.cursor();
        let places = [Some(cursor), cursor.checked_sub(1)];
        places.into_iter().flatten().find_map(|at| {
            let pair = brackets::partner(&self.buffer, at, &inert)?;
            Some((at, pair))
        })
    }

    /// К парной скобке, а не у скобки к той, внутри которой курсор.
    pub(super) fn goto_bracket(&mut self) {
        let inert = |line, byte| self.is_inert(line, byte);
        let pair = self.bracket_pair().map(|(_, pair)| pair);
        let cursor = self.buffer.cursor();
        match pair.or_else(|| brackets::enclosing(&self.buffer, cursor, &inert)) {
            Some(at) => self.move_to(at, false),
            None => self.message = Some(self.lang.strings().no_bracket.into()),
        }
    }

    // --- Отличия от последнего коммита ---

    /// Узнаёт содержимое файла в последнем коммите.
    pub(super) fn watch_changes(&mut self, now: Instant) {
        let Some(path) = self.path.as_deref().filter(|_| self.values.files_git) else {
            return self.changes.clear();
        };
        let waker = self.waker.clone();
        self.changes.watch(path, now, move || {
            if let Some(wake) = waker {
                wake();
            }
        });
    }

    /// Ищет отличия и говорит, почему их нет. `false`: их нет.
    fn has_changes(&mut self) -> bool {
        self.changes.update(&self.buffer, self.saved_format.enc);
        let s = self.lang.strings();
        if !self.changes.is_known() {
            self.message = Some(s.not_in_git.into());
        } else if self.changes.hunks().is_empty() {
            self.message = Some(s.no_changes.into());
        }
        !self.changes.hunks().is_empty()
    }

    /// К следующему или предыдущему отличию, по кругу.
    pub(super) fn goto_change(&mut self, forward: bool) {
        if !self.has_changes() {
            return;
        }
        let line = self.buffer.line_of(self.buffer.cursor());
        let hunks = self.changes.hunks();
        let found = match forward {
            true => hunks.iter().position(|h| h.anchor() > line).unwrap_or(0),
            false => {
                let before = hunks.iter().rposition(|h| h.anchor() < line);
                before.unwrap_or(hunks.len() - 1)
            }
        };
        let (to, total) = (hunks[found].anchor(), hunks.len());
        self.goto_line(to + 1);
        let s = self.lang.strings();
        self.message = Some(format!("{} {} {} {total}", s.change, found + 1, s.of));
    }

    /// Возвращает отличие под курсором к последнему коммиту.
    pub(super) fn revert_change(&mut self) {
        if !self.has_changes() {
            return;
        }
        let s = self.lang.strings();
        let line = self.buffer.line_of(self.buffer.cursor());
        let found = self.changes.at(line);
        let edit = found.and_then(|h| self.changes.reverted(h, &self.buffer));
        let Some((range, text)) = edit else {
            self.message = Some(s.no_change_here.into());
            return;
        };
        let start = range.start;
        self.buffer.edit(range, &text, Some((None, start)));
        self.edited();
        self.message = Some(s.reverted.into());
    }
}
