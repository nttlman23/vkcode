//! Парные скобки.

use crate::buffer::Buffer;

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];
/// Дальше пара не ищется: поиск идёт при каждой отрисовке.
const MAX_CHARS: usize = 200_000;

/// Номер вида скобки и открывающая ли она.
fn kind(c: char) -> Option<(usize, bool)> {
    let find = |(n, (open, close)): (usize, &(char, char))| match c {
        c if c == *open => Some((n, true)),
        c if c == *close => Some((n, false)),
        _ => None,
    };
    PAIRS.iter().enumerate().find_map(find)
}

/// Скобка текста: позиция, вид, открывающая ли.
type Found = (usize, usize, bool);

/// Скобки от `pos` (не включая) вперёд или назад. `inert`: скобка по строке и байту
/// стоит в строке или комментарии; такие не смешиваются с остальными.
fn scan<'a>(
    buffer: &'a Buffer,
    pos: usize,
    forward: bool,
    want_inert: bool,
    inert: &'a dyn Fn(usize, usize) -> bool,
) -> impl Iterator<Item = Found> + 'a {
    let first = buffer.line_of(pos);
    let count = buffer.line_count();
    let mut left = MAX_CHARS;
    let lines = (0..).map_while(move |n| match forward {
        true => Some(first + n).filter(|l| *l < count),
        false => first.checked_sub(n),
    });
    lines
        .map_while(move |line| {
            let text = buffer.line(line);
            left = left.checked_sub(text.len() + 1)?;
            let start = buffer.line_start(line);
            let mut found: Vec<Found> = text
                .char_indices()
                .enumerate()
                .filter_map(|(column, (byte, c))| {
                    let (number, open) = kind(c)?;
                    let at = start + column;
                    let beyond = if forward { at > pos } else { at < pos };
                    (beyond && inert(line, byte) == want_inert).then_some((at, number, open))
                })
                .collect();
            if !forward {
                found.reverse();
            }
            Some(found)
        })
        .flatten()
}

fn place(buffer: &Buffer, pos: usize) -> (usize, usize) {
    let line = buffer.line_of(pos);
    let byte = buffer.byte_of(pos) - buffer.byte_of(buffer.line_start(line));
    (line, byte)
}

/// Пара скобки в `pos`. `None`: там не скобка или пары нет.
pub fn partner(buffer: &Buffer, pos: usize, inert: &dyn Fn(usize, usize) -> bool) -> Option<usize> {
    if pos >= buffer.len() {
        return None;
    }
    let (number, open) = kind(buffer.slice(pos..pos + 1).chars().next()?)?;
    let (line, byte) = place(buffer, pos);
    let mut depth = 0;
    for (at, n, o) in scan(buffer, pos, open, inert(line, byte), inert) {
        if n != number {
            continue;
        }
        if o == open {
            depth += 1;
        } else if depth == 0 {
            return Some(at);
        } else {
            depth -= 1;
        }
    }
    None
}

/// Ближайшая открывающая скобка, внутри которой стоит `pos`.
pub fn enclosing(
    buffer: &Buffer,
    pos: usize,
    inert: &dyn Fn(usize, usize) -> bool,
) -> Option<usize> {
    let mut closed = [0; PAIRS.len()];
    for (at, n, open) in scan(buffer, pos, false, false, inert) {
        if !open {
            closed[n] += 1;
        } else if closed[n] == 0 {
            return Some(at);
        } else {
            closed[n] -= 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_are_found_in_both_directions() {
        let b = Buffer::new("ж(a[1], {\n  b()\n})\n");
        let none = |_: usize, _: usize| false;
        let text = b.text();
        let chars: Vec<char> = text.chars().collect();
        for (open, close) in [(1, 17), (3, 5), (8, 16), (13, 14)] {
            assert!(kind(chars[open]).is_some() && kind(chars[close]).is_some());
            assert_eq!(partner(&b, open, &none), Some(close));
            assert_eq!(partner(&b, close, &none), Some(open));
        }
        assert_eq!(partner(&b, 0, &none), None);
        assert_eq!(partner(&b, b.len(), &none), None);
        assert_eq!(enclosing(&b, 12, &none), Some(8));
        assert_eq!(enclosing(&b, 7, &none), Some(1));
        assert_eq!(enclosing(&b, 0, &none), None);
        assert_eq!(partner(&Buffer::new("(("), 0, &none), None);
    }

    #[test]
    fn brackets_in_strings_are_apart() {
        // Скобка в байте 3 стоит в строке.
        let b = Buffer::new("f(\")\")");
        let inert = |_: usize, byte: usize| byte == 3;
        assert_eq!(partner(&b, 1, &inert), Some(5));
        assert_eq!(partner(&b, 3, &inert), None);
    }
}
