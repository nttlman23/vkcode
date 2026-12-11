//! Своя подсветка языков, которых нет в наборе syntect: PowerShell и qmake
//! (файлы проектов Qt `.pro`, `.pri`, `.prf`).
//!
//! Разбор построчный, между строками переносится только [`State`]: блочный
//! комментарий, незакрытая строка, here-строка PowerShell, продолжение строки
//! qmake.

use crate::style::Tone;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    PowerShell,
    Qmake,
}

impl Language {
    /// Язык по слову из блока кода или по имени из [`crate::code::language`].
    pub fn find(lang: &str) -> Option<Self> {
        match lang.to_lowercase().as_str() {
            "powershell" | "pwsh" | "ps1" | "psm1" | "psd1" | "posh" => Some(Self::PowerShell),
            "qmake" | "pro" | "pri" | "prf" => Some(Self::Qmake),
            _ => None,
        }
    }
}

/// Что продолжается со строки на следующую.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Code,
    /// `<# … #>` в PowerShell.
    Comment,
    /// Строка в кавычках этого вида не закрыта.
    Quoted(char),
    /// Here-строка PowerShell `@" … "@` или `@' … '@`.
    Here(char),
    /// Строка qmake кончилась `\`: эта строка продолжает значение.
    Continued,
}

/// Роли участков строки: начало участка в байтах и роль до следующего.
pub fn tones(language: Language, state: &mut State, line: &str) -> Vec<(usize, Tone)> {
    let mut out = Tones::default();
    match language {
        Language::PowerShell => powershell(state, line, &mut out),
        Language::Qmake => qmake(state, line, &mut out),
    }
    out.0
}

/// Участки по возрастанию, соседние разной роли.
#[derive(Default)]
struct Tones(Vec<(usize, Tone)>);

impl Tones {
    fn put(&mut self, at: usize, tone: Tone) {
        if self.0.last().is_some_and(|last| last.0 == at) {
            self.0.pop();
        }
        if self.0.last().is_none_or(|last| last.1 != tone) {
            self.0.push((at, tone));
        }
    }

    /// Участок `from..to` роли `tone`, дальше обычный текст.
    fn span(&mut self, from: usize, to: usize, tone: Tone) {
        self.put(from, tone);
        self.put(to, Tone::Text);
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Конец слова из букв, цифр, `_` и дополнительных знаков `more`.
fn word_end(line: &str, from: usize, more: &[char]) -> usize {
    line[from..]
        .find(|c: char| !is_word(c) && !more.contains(&c))
        .map_or(line.len(), |i| from + i)
}

/// Конец строки в кавычках `quote`, начиная после открывающей. Кавычка,
/// удвоенная или после `escape`, строку не закрывает. `None`: не закрыта.
fn quote_end(line: &str, from: usize, quote: char, escape: Option<char>) -> Option<usize> {
    let mut chars = line[from..].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if Some(c) == escape {
            chars.next();
        } else if c == quote {
            if chars.peek().is_some_and(|&(_, next)| next == quote) {
                chars.next();
            } else {
                return Some(from + i + c.len_utf8());
            }
        }
    }
    None
}

/// Число, если с него начинается `rest`: `10`, `0x1F`, `1.5`, `1e3`, `10kb`.
fn number_len(rest: &str) -> Option<usize> {
    let first = rest.chars().next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    Some(
        rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '_')
            .unwrap_or(rest.len()),
    )
}

// --- PowerShell ---

const PS_KEYWORDS: &[&str] = &[
    "begin",
    "break",
    "catch",
    "class",
    "clean",
    "configuration",
    "continue",
    "data",
    "default",
    "do",
    "dynamicparam",
    "else",
    "elseif",
    "end",
    "enum",
    "exit",
    "filter",
    "finally",
    "for",
    "foreach",
    "function",
    "hidden",
    "if",
    "in",
    "param",
    "parallel",
    "process",
    "return",
    "sequence",
    "static",
    "switch",
    "throw",
    "trap",
    "try",
    "until",
    "using",
    "while",
    "workflow",
];

/// Операторы `-eq`, `-and`, `-like` и подобные; без `-` и в нижнем регистре.
const PS_OPERATORS: &[&str] = &[
    "eq",
    "ne",
    "gt",
    "ge",
    "lt",
    "le",
    "like",
    "notlike",
    "match",
    "notmatch",
    "contains",
    "notcontains",
    "in",
    "notin",
    "replace",
    "split",
    "join",
    "is",
    "isnot",
    "as",
    "and",
    "or",
    "xor",
    "not",
    "band",
    "bor",
    "bxor",
    "bnot",
    "shl",
    "shr",
    "f",
];

/// Варианты операторов без учёта регистра (`-ieq`) и с ним (`-ceq`).
fn is_ps_operator(word: &str) -> bool {
    let word = word.to_lowercase();
    let base = match word.strip_prefix(['i', 'c']) {
        Some(rest) if PS_OPERATORS.contains(&rest) => rest,
        _ => word.as_str(),
    };
    PS_OPERATORS.contains(&base)
}

fn powershell(state: &mut State, line: &str, out: &mut Tones) {
    out.put(0, Tone::Text);
    let mut at = 0;
    // После `function` и `filter` идёт имя функции.
    let mut names_function = false;
    match *state {
        State::Comment => match line.find("#>") {
            Some(end) => {
                out.span(0, end + 2, Tone::Comment);
                at = end + 2;
                *state = State::Code;
            }
            None => {
                out.put(0, Tone::Comment);
                return;
            }
        },
        State::Here(quote) => {
            out.put(0, Tone::String);
            // Конец here-строки только в начале строки.
            if line.starts_with(quote) && line[1..].starts_with('@') {
                out.put(2, Tone::Text);
                at = 2;
                *state = State::Code;
            } else {
                return;
            }
        }
        State::Quoted(quote) => {
            let escape = (quote == '"').then_some('`');
            match quote_end(line, 0, quote, escape) {
                Some(end) => {
                    out.span(0, end, Tone::String);
                    at = end;
                    *state = State::Code;
                }
                None => {
                    out.put(0, Tone::String);
                    return;
                }
            }
        }
        State::Code | State::Continued => *state = State::Code,
    }
    while at < line.len() {
        let rest = &line[at..];
        let c = rest.chars().next().expect("not at the end");
        let before = line[..at].chars().next_back();
        if let Some(inside) = rest.strip_prefix("<#") {
            match inside.find("#>") {
                Some(end) => {
                    let end = at + 2 + end + 2;
                    out.span(at, end, Tone::Comment);
                    at = end;
                    continue;
                }
                None => {
                    out.put(at, Tone::Comment);
                    *state = State::Comment;
                    return;
                }
            }
        }
        if c == '#' {
            out.put(at, Tone::Comment);
            return;
        }
        if (rest.starts_with("@\"") || rest.starts_with("@'")) && rest[2..].trim().is_empty() {
            out.put(at, Tone::String);
            *state = State::Here(rest[1..].chars().next().expect("quote"));
            return;
        }
        if c == '"' || c == '\'' {
            let escape = (c == '"').then_some('`');
            match quote_end(line, at + 1, c, escape) {
                Some(end) => {
                    out.span(at, end, Tone::String);
                    at = end;
                }
                None => {
                    out.put(at, Tone::String);
                    *state = State::Quoted(c);
                    return;
                }
            }
            continue;
        }
        if c == '$' {
            let next = rest[1..].chars().next();
            let end = match next {
                Some('{') => rest.find('}').map_or(line.len(), |i| at + i + 1),
                Some('$' | '^' | '?') => at + 2,
                Some(n) if is_word(n) => word_end(line, at + 1, &[':']),
                _ => at + 1,
            };
            if end > at + 1 {
                out.span(at, end, Tone::Type);
            }
            at = end;
            continue;
        }
        // Тип `[int]`, `[System.IO.File]`, но не индекс `$a[0]`.
        if c == '['
            && rest[1..].starts_with(|n: char| n.is_alphabetic())
            && !before.is_some_and(|b| is_word(b) || b == ']' || b == ')')
            && let Some(close) = rest.find(']')
            && rest[1..close]
                .chars()
                .all(|n| is_word(n) || matches!(n, '.' | ',' | '[' | ' ' | '`'))
        {
            out.span(at + 1, at + close, Tone::Type);
            at += close + 1;
            continue;
        }
        let starts_word = !before.is_some_and(|b| is_word(b) || b == '-');
        if c == '-' && starts_word && rest[1..].starts_with(|n: char| n.is_alphabetic()) {
            let end = word_end(line, at + 1, &[]);
            if is_ps_operator(&line[at + 1..end]) {
                out.span(at, end, Tone::Keyword);
            }
            at = end;
            continue;
        }
        if starts_word && let Some(len) = number_len(rest) {
            out.span(at, at + len, Tone::Number);
            at += len;
            continue;
        }
        if starts_word && is_word(c) {
            let end = word_end(line, at, &['-']);
            let word = &line[at..end];
            let lower = word.to_lowercase();
            if names_function {
                out.span(at, end, Tone::Function);
                names_function = false;
            } else if PS_KEYWORDS.contains(&lower.as_str()) {
                out.span(at, end, Tone::Keyword);
                names_function = lower == "function" || lower == "filter";
            } else if is_cmdlet(word) {
                out.span(at, end, Tone::Function);
            }
            at = end;
            continue;
        }
        at += c.len_utf8();
    }
}

/// Имя команды вида `Глагол-Существительное`: `Get-ChildItem`, `Write-Host`.
fn is_cmdlet(word: &str) -> bool {
    let mut parts = word.split('-');
    let verb = parts.next().unwrap_or_default();
    let noun = parts.next().unwrap_or_default();
    parts.next().is_none()
        && verb.starts_with(|c: char| c.is_alphabetic())
        && noun.starts_with(|c: char| c.is_alphabetic())
}

// --- qmake ---

fn qmake(state: &mut State, line: &str, out: &mut Tones) {
    out.put(0, Tone::Text);
    let continued = *state == State::Continued;
    let code_end = qmake_comment(line);
    let code = &line[..code_end];
    *state = if code.trim_end().ends_with('\\') {
        State::Continued
    } else {
        State::Code
    };
    // Имя переменной перед `=`, `+=`, `-=`, `*=`, `~=` в начале строки;
    // перед ним может стоять условие: `win32:LIBS += …`.
    let assigned = if continued { None } else { assignment(code) };
    let mut at = 0;
    // Внутри скобок вызова слова не бывают условиями.
    let mut depth = 0usize;
    while at < code_end {
        let rest = &code[at..];
        let c = rest.chars().next().expect("not at the end");
        let before = code[..at].chars().next_back();
        if c == '"' {
            let end = quote_end(code, at + 1, '"', Some('\\')).unwrap_or(code_end);
            out.span(at, end, Tone::String);
            at = end;
            continue;
        }
        // `$$имя`, `$${имя}`, `$$[QT_INSTALL_PREFIX]`, `$$(ПЕРЕМЕННАЯ)`, `$$функция(`.
        if rest.starts_with("$$") {
            let after = at + 2;
            let closing = match code[after..].chars().next() {
                Some('{') => Some('}'),
                Some('[') => Some(']'),
                Some('(') => Some(')'),
                _ => None,
            };
            let (end, tone) = match closing {
                Some(close) => (
                    code[after..]
                        .find(close)
                        .map_or(code_end, |i| after + i + 1),
                    Tone::Type,
                ),
                None => {
                    let end = word_end(code, after, &['.']);
                    let call = code[end..].starts_with('(');
                    (end, if call { Tone::Function } else { Tone::Type })
                }
            };
            out.span(at, end, tone);
            at = end.max(at + 2);
            continue;
        }
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        let starts_word = !before.is_some_and(|b| is_word(b) || b == '.' || b == '-');
        if starts_word && let Some(len) = number_len(rest) {
            out.span(at, at + len, Tone::Number);
            at += len;
            continue;
        }
        if starts_word && is_word(c) {
            let end = word_end(code, at, &['.']);
            let after = code[end..].trim_start();
            let tone = if assigned.is_some_and(|(from, _)| from == at) {
                Tone::Type
            } else if code[end..].starts_with('(') {
                Tone::Function
            } else if &code[at..end] == "else" {
                Tone::Keyword
            } else if !continued
                && depth == 0
                && assigned.is_none_or(|(from, _)| at < from)
                && (after.starts_with('{')
                    || after.starts_with('|')
                    || (after.starts_with(':') && !after.starts_with("::")))
            {
                // Условие: `win32 {`, `unix:`, `macx|linux {`.
                Tone::Keyword
            } else {
                Tone::Text
            };
            if tone != Tone::Text {
                out.span(at, end, tone);
            }
            at = end;
            continue;
        }
        at += c.len_utf8();
    }
    if code_end < line.len() {
        out.put(code_end, Tone::Comment);
    }
}

/// Имя переменной перед `=`, `+=`, `-=`, `*=`, `~=`: начало и конец. Перед
/// ним могут стоять условия: `win32:`, `!unix:`, `macx|linux:`,
/// `CONFIG(debug, debug|release):`.
fn assignment(code: &str) -> Option<(usize, usize)> {
    let skip_spaces = |from: usize| from + (code[from..].len() - code[from..].trim_start().len());
    let mut from = skip_spaces(0);
    loop {
        from = skip_spaces(from + usize::from(code[from..].starts_with('!')));
        let end = word_end(code, from, &['.']);
        if end == from {
            return None;
        }
        let mut next = skip_spaces(end);
        if code[next..].starts_with('(') {
            next = skip_spaces(next + code[next..].find(')')? + 1);
        }
        let after = &code[next..];
        if (after.starts_with(':') && !after.starts_with("::")) || after.starts_with('|') {
            from = next + 1;
            continue;
        }
        let op = ["+=", "-=", "*=", "~=", "="]
            .into_iter()
            .any(|op| after.starts_with(op));
        return (op && next == skip_spaces(end)).then_some((from, end));
    }
}

/// Где начинается комментарий: `#` вне кавычек. Без комментария: длина строки.
fn qmake_comment(line: &str) -> usize {
    let mut quoted = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '#' if !quoted => return i,
            _ => {}
        }
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Роли слов строк `lines` по порядку; слово ищется в своей строке.
    fn colored(language: Language, lines: &[&str], words: &[(usize, &str)]) -> Vec<Tone> {
        let mut state = State::default();
        let all: Vec<_> = lines
            .iter()
            .map(|l| tones(language, &mut state, l))
            .collect();
        words
            .iter()
            .map(|(line, word)| {
                let byte = lines[*line].find(word).unwrap_or_else(|| panic!("{word}"));
                let t = &all[*line];
                let index = t.partition_point(|(start, _)| *start <= byte);
                t[index - 1].1
            })
            .collect()
    }

    use Tone::*;

    #[test]
    fn languages_are_found_by_name() {
        assert_eq!(Language::find("PowerShell"), Some(Language::PowerShell));
        assert_eq!(Language::find("ps1"), Some(Language::PowerShell));
        assert_eq!(Language::find("pwsh"), Some(Language::PowerShell));
        assert_eq!(Language::find("qmake"), Some(Language::Qmake));
        assert_eq!(Language::find("pri"), Some(Language::Qmake));
        assert_eq!(Language::find("cmake"), None);
    }

    #[test]
    fn powershell_words() {
        let lines = [
            "function Get-Thing([int]$Count = 10) {",
            "    if ($Count -gt 0x1F -and $env:PATH) { Write-Host \"n: $Count\" }",
            "    $a[0]; $files = Get-ChildItem -Path 'C:\\a''b' # конец",
            "    foreach ($_ in $list) { return $null }",
        ];
        let got = colored(
            Language::PowerShell,
            &lines,
            &[
                (0, "function"),
                (0, "Get-Thing"),
                (0, "int"),
                (0, "$Count"),
                (0, "10"),
                (1, "if"),
                (1, "-gt"),
                (1, "0x1F"),
                (1, "-and"),
                (1, "$env:PATH"),
                (1, "Write-Host"),
                (1, "\"n:"),
                (2, "[0]"),
                (2, "0]"),
                (2, "Get-ChildItem"),
                (2, "-Path"),
                (2, "'C:"),
                (2, "b'"),
                (2, "# конец"),
                (3, "foreach"),
                (3, "$_"),
                (3, "in $list"),
                (3, "return"),
            ],
        );
        assert_eq!(
            got,
            [
                Keyword, Function, Type, Type, Number, Keyword, Keyword, Number, Keyword, Type,
                Function, String, Text, Number, Function, Text, String, String, Comment, Keyword,
                Type, Keyword, Keyword
            ]
        );
    }

    #[test]
    fn powershell_state_spans_lines() {
        let lines = [
            "<# начало",
            "  внутри",
            "#> Get-Item",
            "$text = @\"",
            "  Get-Item $не_переменная",
            "\"@ ; exit",
            "$s = 'перенос",
            "строки' ; break",
            "<# весь #> Set-Item",
        ];
        let got = colored(
            Language::PowerShell,
            &lines,
            &[
                (0, "начало"),
                (1, "внутри"),
                (2, "Get-Item"),
                (3, "@\""),
                (4, "Get-Item"),
                (5, "\"@"),
                (5, "exit"),
                (6, "'перенос"),
                (7, "строки"),
                (7, "break"),
                (8, "весь"),
                (8, "Set-Item"),
            ],
        );
        assert_eq!(
            got,
            [
                Comment, Comment, Function, String, String, String, Keyword, String, String,
                Keyword, Comment, Function
            ]
        );
    }

    #[test]
    fn qmake_words() {
        let lines = [
            "QT += core gui # модули",
            "win32:CONFIG(debug, debug|release): LIBS += -L$$PWD/lib",
            "unix {",
            "    SOURCES = main.cpp \\",
            "        window.cpp",
            "    TARGET.path = $$[QT_INSTALL_BINS]",
            "}",
            "else: message(\"Сборка: $${TARGET}\")",
            "VERSION = 1.2.3",
            "greaterThan(QT_MAJOR_VERSION, 4): QT += widgets",
            "DEFINES += APP=$$quote($$(HOME))",
        ];
        let got = colored(
            Language::Qmake,
            &lines,
            &[
                (0, "QT"),
                (0, "core"),
                (0, "# модули"),
                (1, "win32"),
                (1, "CONFIG"),
                (1, "debug,"),
                (1, "LIBS"),
                (1, "$$PWD"),
                (2, "unix"),
                (3, "SOURCES"),
                (3, "main"),
                (4, "window"),
                (5, "TARGET.path"),
                (5, "$$[QT"),
                (7, "else"),
                (7, "message"),
                (7, "\"Сборка"),
                (8, "1.2.3"),
                (9, "greaterThan"),
                (9, "4"),
                (9, "QT +"),
                (10, "DEFINES"),
                (10, "APP"),
                (10, "$$quote"),
                (10, "$$(HOME)"),
            ],
        );
        assert_eq!(
            got,
            [
                Type, Text, Comment, Keyword, Function, Text, Type, Type, Keyword, Type, Text,
                Text, Type, Type, Keyword, Function, String, Number, Function, Number, Type, Type,
                Text, Function, Type
            ]
        );
    }

    #[test]
    fn odd_lines_do_not_break() {
        for language in [Language::PowerShell, Language::Qmake] {
            let mut state = State::default();
            for line in [
                "", "$", "$$", "\"", "'", "@\"", "[", "[a", "-", "#", "<#", "\\", "$${", "$$[",
                "a:", "=", "ё$$ё(", "a = \\", "  ",
            ] {
                let t = tones(language, &mut state, line);
                assert_eq!(t[0].0, 0, "{line}");
                assert!(
                    t.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 != w[1].1),
                    "{line}: {t:?}"
                );
                assert!(t.iter().all(|(at, _)| line.is_char_boundary(*at)), "{line}");
            }
        }
    }
}
