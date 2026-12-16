//! Правка кода: операции со строками, отступ, парные скобки.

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
}
