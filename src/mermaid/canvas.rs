//! Поле из ячеек, на котором диаграмма рисуется псевдографикой.

use unicode_segmentation::UnicodeSegmentation;

use crate::layout;
use crate::style::Tone;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stroke {
    Light,
    Dotted,
    Heavy,
    /// Связь `~~~`: влияет только на расположение.
    Hidden,
}

/// Линии хранятся направлениями, поэтому стыки получаются сами.
#[derive(Debug, Clone)]
struct Cell {
    /// Знак поверх линий. Пустой: вторая половина широкого символа.
    glyph: Option<String>,
    tone: Tone,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    across: (Stroke, Tone),
    along: (Stroke, Tone),
    /// Линии здесь соединяются, а не пересекаются.
    joint: bool,
}

const EMPTY: Cell = Cell {
    glyph: None,
    tone: Tone::Text,
    up: false,
    down: false,
    left: false,
    right: false,
    across: (Stroke::Light, Tone::Text),
    along: (Stroke::Light, Tone::Text),
    joint: false,
};

#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    cells: Vec<Cell>,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            cells: vec![EMPTY; width * height],
        }
    }

    fn cell(&mut self, x: usize, y: usize) -> &mut Cell {
        debug_assert!(x < self.width && y < self.height);
        &mut self.cells[y * self.width + x]
    }

    /// Горизонтальная линия, концы включены.
    pub fn horizontal(&mut self, from: usize, to: usize, y: usize, stroke: Stroke, tone: Tone) {
        if stroke == Stroke::Hidden {
            return;
        }
        let (from, to) = (from.min(to), from.max(to));
        for x in from..=to {
            let cell = self.cell(x, y);
            if !cell.left && !cell.right {
                cell.across = (stroke, tone);
            }
            cell.left |= x > from;
            cell.right |= x < to;
        }
    }

    /// Вертикальная линия, концы включены.
    pub fn vertical(&mut self, x: usize, from: usize, to: usize, stroke: Stroke, tone: Tone) {
        if stroke == Stroke::Hidden {
            return;
        }
        let (from, to) = (from.min(to), from.max(to));
        for y in from..=to {
            let cell = self.cell(x, y);
            if !cell.up && !cell.down {
                cell.along = (stroke, tone);
            }
            cell.up |= y > from;
            cell.down |= y < to;
        }
    }

    pub fn frame(&mut self, tone: Tone) {
        let (right, bottom) = (self.width - 1, self.height - 1);
        self.horizontal(0, right, 0, Stroke::Light, tone);
        self.horizontal(0, right, bottom, Stroke::Light, tone);
        self.vertical(0, 0, bottom, Stroke::Light, tone);
        self.vertical(right, 0, bottom, Stroke::Light, tone);
    }

    pub fn joint(&mut self, x: usize, y: usize) {
        self.cell(x, y).joint = true;
    }

    pub fn text(&mut self, mut x: usize, y: usize, text: &str, tone: Tone) {
        for grapheme in text.graphemes(true) {
            let width = layout::width(grapheme, 1);
            for column in 0..width {
                let cell = self.cell(x + column, y);
                cell.glyph = Some(if column == 0 { grapheme } else { "" }.to_owned());
                cell.tone = tone;
            }
            x += width;
        }
    }

    /// Переносит готовую часть диаграммы на своё место.
    pub fn paste(&mut self, part: &Canvas, x: usize, y: usize) {
        for row in 0..part.height {
            for column in 0..part.width {
                *self.cell(x + column, y + row) = part.cells[row * part.width + column].clone();
            }
        }
    }

    /// Строки из участков одного цвета, без пробелов в конце.
    pub fn lines(&self) -> Vec<Vec<(String, Tone)>> {
        let rows = self.cells.chunks(self.width.max(1));
        rows.map(|row| {
            let mut out: Vec<(String, Tone)> = Vec::new();
            for cell in row {
                let (glyph, tone) = cell.shown();
                match out.last_mut() {
                    Some(last) if last.1 == tone || glyph.trim().is_empty() => last.0 += glyph,
                    _ => out.push((glyph.to_owned(), tone)),
                }
            }
            if let Some(last) = out.last_mut() {
                last.0.truncate(last.0.trim_end().len());
            }
            out.retain(|(text, _)| !text.is_empty());
            out
        })
        .collect()
    }
}

impl Cell {
    fn shown(&self) -> (&str, Tone) {
        if let Some(glyph) = &self.glyph {
            return (glyph, self.tone);
        }
        let (across, along) = (self.left || self.right, self.up || self.down);
        // Линия, которая проходит насквозь, важнее той, что к ней примыкает.
        let tone = if across && !(self.up && self.down) && (!along || self.left && self.right) {
            self.across.1
        } else {
            self.along.1
        };
        let mut sides = (self.up, self.down, self.left, self.right);
        // На пересечении видна вертикальная линия: `┼` читалось бы как соединение.
        if sides == (true, true, true, true) && !self.joint {
            sides = (true, true, false, false);
        }
        let straight = !(sides.0 || sides.1) || !(sides.2 || sides.3);
        let stroke = match (sides.0 || sides.1, sides.2 || sides.3) {
            (true, false) => self.along.0,
            (false, true) => self.across.0,
            _ if self.along.0 == self.across.0 => self.along.0,
            _ => Stroke::Light,
        };
        let light = match sides {
            (false, false, false, false) => " ",
            (_, _, false, false) => "│",
            (false, false, _, _) => "─",
            (false, true, false, true) => "┌",
            (false, true, true, false) => "┐",
            (true, false, false, true) => "└",
            (true, false, true, false) => "┘",
            (true, true, false, true) => "├",
            (true, true, true, false) => "┤",
            (false, true, true, true) => "┬",
            (true, false, true, true) => "┴",
            (true, true, true, true) => "┼",
        };
        let glyph = match (stroke, light) {
            (Stroke::Dotted, "│") if straight => "┆",
            (Stroke::Dotted, "─") if straight => "┄",
            (Stroke::Heavy, "│") => "┃",
            (Stroke::Heavy, "─") => "━",
            (Stroke::Heavy, "┌") => "┏",
            (Stroke::Heavy, "┐") => "┓",
            (Stroke::Heavy, "└") => "┗",
            (Stroke::Heavy, "┘") => "┛",
            (Stroke::Heavy, "├") => "┣",
            (Stroke::Heavy, "┤") => "┫",
            (Stroke::Heavy, "┬") => "┳",
            (Stroke::Heavy, "┴") => "┻",
            (Stroke::Heavy, "┼") => "╋",
            _ => light,
        };
        (glyph, tone)
    }
}
