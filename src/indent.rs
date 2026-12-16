//! Отступ файла: табуляция или пробелы и сколько их. Решает `.editorconfig`,
//! без него сам текст, а для нового файла настройка `tab_width`.

use std::fs;
use std::path::Path;

use regex::Regex;

use crate::config::MAX_TAB;

/// Столько строк смотрится, чтобы узнать отступ.
pub const LOOK_LINES: usize = 1000;
/// `.editorconfig` больше этого не читается.
const MAX_CONFIG: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Indent {
    pub tabs: bool,
    pub width: usize,
}

/// Что об отступе говорит `.editorconfig`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rules {
    pub tabs: Option<bool>,
    pub width: Option<usize>,
}

impl Indent {
    /// Текст одного отступа.
    pub fn unit(self) -> String {
        match self.tabs {
            true => "\t".to_owned(),
            false => " ".repeat(self.width),
        }
    }

    /// `lines`: начала первых строк; `None`: текст не исходный, по нему не судят.
    pub fn choose<T: AsRef<str>>(
        rules: Rules,
        language: Option<&str>,
        lines: impl Iterator<Item = T>,
        default: usize,
    ) -> Self {
        let seen = match language {
            Some(_) => detect(lines),
            None => Rules::default(),
        };
        // Рецепты Makefile без табуляции не работают, что бы ни говорили правила.
        let tabs = language == Some("makefile")
            || rules
                .tabs
                .or(seen.tabs)
                .unwrap_or_else(|| language == Some("go"));
        Self {
            tabs,
            width: rules.width.or(seen.width).unwrap_or(default),
        }
    }
}

/// Отступ по тексту: чего больше и на сколько чаще всего сдвигается строка.
fn detect<T: AsRef<str>>(lines: impl Iterator<Item = T>) -> Rules {
    let (mut tabs, mut spaces, mut previous) = (0, 0, 0);
    let mut steps = [0; 9];
    for line in lines.take(LOOK_LINES) {
        let line = line.as_ref();
        let rest = line.trim_start_matches(' ');
        // Пустые строки и середина комментария `/* */` не говорят об отступе.
        if rest.trim().is_empty() || rest.starts_with('*') {
            continue;
        }
        if rest.starts_with('\t') {
            tabs += 1;
            continue;
        }
        let depth = line.len() - rest.len();
        spaces += usize::from(depth >= 2);
        if let 2..=8 = depth.saturating_sub(previous) {
            steps[depth - previous] += 1;
        }
        previous = depth;
    }
    let most = steps.iter().copied().max().unwrap_or(0);
    Rules {
        tabs: (tabs + spaces > 0).then_some(tabs > spaces),
        width: (most > 0 && tabs <= spaces)
            .then(|| steps.iter().position(|n| *n == most))
            .flatten(),
    }
}

/// Правила для файла из всех `.editorconfig` над ним; ближний важнее.
pub fn editorconfig(path: &Path) -> Rules {
    let Ok(path) = std::path::absolute(path) else {
        return Rules::default();
    };
    let mut found = Vec::new();
    for dir in path.ancestors().skip(1) {
        let file = dir.join(".editorconfig");
        let readable = fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= MAX_CONFIG);
        let Some(text) = readable.then(|| fs::read_to_string(&file).ok()).flatten() else {
            continue;
        };
        let Ok(name) = path.strip_prefix(dir) else {
            continue;
        };
        let parts: Vec<_> = name.iter().map(|p| p.to_string_lossy()).collect();
        let last = is_root(&text);
        found.push((text, parts.join("/")));
        if last {
            break;
        }
    }
    let mut values = Raw::default();
    for (text, name) in found.iter().rev() {
        values.read(text, name);
    }
    values.rules()
}

/// Пара `имя = значение` строчными буквами.
fn pair(line: &str) -> Option<(String, String)> {
    let (key, value) = line.split_once('=')?;
    let value = value.split([';', '#']).next().unwrap_or_default();
    Some((key.trim().to_lowercase(), value.trim().to_lowercase()))
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    let text = text.trim_start_matches('\u{feff}');
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(['#', ';']))
}

/// Выше этого файла правила не ищутся.
fn is_root(text: &str) -> bool {
    lines(text)
        .take_while(|l| !l.starts_with('['))
        .filter_map(pair)
        .any(|(key, value)| key == "root" && value == "true")
}

#[derive(Default)]
struct Raw {
    style: Option<String>,
    size: Option<String>,
    tab_width: Option<String>,
}

impl Raw {
    fn read(&mut self, text: &str, name: &str) {
        let mut applies = false;
        for line in lines(text) {
            if let Some(section) = line.strip_prefix('[') {
                let pattern = section.rfind(']').map(|end| &section[..end]);
                applies = pattern.is_some_and(|p| matches(p, name));
            } else if applies && let Some((key, value)) = pair(line) {
                let value = Some(value).filter(|v| v != "unset");
                match key.as_str() {
                    "indent_style" => self.style = value,
                    "indent_size" => self.size = value,
                    "tab_width" => self.tab_width = value,
                    _ => {}
                }
            }
        }
    }

    fn rules(&self) -> Rules {
        let number = |text: &Option<String>| {
            let n = text.as_deref()?.parse().ok()?;
            (1..=MAX_TAB).contains(&n).then_some(n)
        };
        Rules {
            tabs: match self.style.as_deref() {
                Some("tab") => Some(true),
                Some("space") => Some(false),
                _ => None,
            },
            width: number(&self.size).or_else(|| number(&self.tab_width)),
        }
    }
}

/// Подходит ли путь (от каталога `.editorconfig`, через `/`) под шаблон раздела.
fn matches(pattern: &str, name: &str) -> bool {
    let (pattern, name) = match pattern.contains('/') {
        true => (pattern.strip_prefix('/').unwrap_or(pattern), name),
        // Шаблон без каталога относится к имени в любом каталоге.
        false => (pattern, name.rsplit('/').next().unwrap_or(name)),
    };
    Regex::new(&format!("(?s)^{}$", expression(pattern))).is_ok_and(|r| r.is_match(name))
}

fn expression(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut depth = 0;
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        match c {
            '*' if chars.get(at) == Some(&'*') => {
                at += 1;
                out.push_str(".*");
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '\\' if at < chars.len() => {
                out.push_str(&regex::escape(&chars[at].to_string()));
                at += 1;
            }
            '[' => match chars[at..].iter().position(|c| *c == ']') {
                Some(len) if len > 0 => {
                    let inner = &chars[at..at + len];
                    let (not, inner) = match inner {
                        ['!', rest @ ..] => ("^", rest),
                        rest => ("", rest),
                    };
                    out.push('[');
                    out.push_str(not);
                    for c in inner {
                        if matches!(c, '[' | ']' | '\\' | '^' | '&' | '~') {
                            out.push('\\');
                        }
                        out.push(*c);
                    }
                    out.push(']');
                    at += len + 1;
                }
                _ => out.push_str("\\["),
            },
            '{' => {
                let end = chars[at..].iter().position(|c| *c == '}');
                let inner: String =
                    end.map_or(String::new(), |e| chars[at..at + e].iter().collect());
                let range = inner.split_once("..").and_then(|(a, b)| {
                    let (a, b): (i32, i32) = (a.parse().ok()?, b.parse().ok()?);
                    (a <= b && b - a <= 1000).then_some(a..=b)
                });
                match (end, range) {
                    (Some(end), Some(range)) => {
                        let all: Vec<String> = range.map(|n| n.to_string()).collect();
                        out.push_str(&format!("(?:{})", all.join("|")));
                        at += end + 1;
                    }
                    // `{имя}` без запятой значит сами скобки.
                    (Some(end), None) if !inner.contains([',', '{']) => {
                        out.push_str(&regex::escape(&format!("{{{inner}}}")));
                        at += end + 1;
                    }
                    (Some(_), None) => {
                        depth += 1;
                        out.push_str("(?:");
                    }
                    (None, _) => out.push_str("\\{"),
                }
            }
            '}' if depth > 0 => {
                depth -= 1;
                out.push(')');
            }
            ',' if depth > 0 => out.push('|'),
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(text: &str) -> Rules {
        detect(text.lines())
    }

    #[test]
    fn indent_is_told_by_the_text() {
        let spaces = |n| Rules {
            tabs: Some(false),
            width: Some(n),
        };
        assert_eq!(seen("a:\n  b:\n    c: 1\n  d: 2\n"), spaces(2));
        assert_eq!(
            seen("f {\n    a\n    if {\n        b\n    }\n}\n"),
            spaces(4)
        );
        // Звёздочки комментария сдвинуты на один пробел, это не отступ.
        assert_eq!(seen("/*\n * a\n * b\n */\nf {\n    a\n}\n"), spaces(4));
        assert_eq!(seen("f {\n\ta\n\t\tb\n}\n").tabs, Some(true));
        assert_eq!(seen("a\nb\n"), Rules::default());
    }

    #[test]
    fn makefile_always_takes_tabs_and_go_by_default() {
        let none = || std::iter::empty::<&str>();
        let space = Rules {
            tabs: Some(false),
            width: Some(2),
        };
        assert!(Indent::choose(space, Some("makefile"), none(), 4).tabs);
        assert!(Indent::choose(Rules::default(), Some("go"), none(), 4).tabs);
        assert!(!Indent::choose(space, Some("go"), none(), 4).tabs);
        let plain = Indent::choose(Rules::default(), None, ["\ta"].into_iter(), 4);
        assert_eq!(plain.unit(), "    ");
    }

    #[test]
    fn sections_match_names_like_editorconfig_says() {
        for (pattern, name, want) in [
            ("*", "src/a.rs", true),
            ("*.rs", "src/a.rs", true),
            ("*.rs", "a.rsx", false),
            ("*.{js,ts}", "web/a.ts", true),
            ("*.{js,ts}", "web/a.tsx", false),
            ("{package.json,*.yml}", "package.json", true),
            ("{single}", "{single}", true),
            ("src/*.c", "src/a.c", true),
            ("src/*.c", "src/in/a.c", false),
            ("src/**.c", "src/in/a.c", true),
            ("/a.md", "a.md", true),
            ("/a.md", "in/a.md", false),
            ("file{1..3}", "file2", true),
            ("file{1..3}", "file4", false),
            ("[ab].c", "b.c", true),
            ("[!ab].c", "b.c", false),
            ("a?.c", "ab.c", true),
            ("[.c", "[.c", true),
            ("{a.c", "{a.c", true),
        ] {
            assert_eq!(matches(pattern, name), want, "{pattern} {name}");
        }
    }

    #[test]
    fn nearest_editorconfig_wins_and_root_stops() {
        let dir = tempfile::tempdir().unwrap();
        let deep = dir.path().join("a/b");
        fs::create_dir_all(&deep).unwrap();
        let top = "root = true\n[*]\nindent_style = tab\nindent_size = 8\n";
        fs::write(dir.path().join(".editorconfig"), top).unwrap();
        let near =
            "[*.py]\nindent_style = Space # свой\nindent_size = 2\n[*.x]\nindent_size = unset\n";
        fs::write(dir.path().join("a/.editorconfig"), near).unwrap();
        let of = |name: &str| {
            let r = editorconfig(&deep.join(name));
            (r.tabs, r.width)
        };
        assert_eq!(of("m.py"), (Some(false), Some(2)));
        assert_eq!(of("m.c"), (Some(true), Some(8)));
        assert_eq!(of("m.x"), (Some(true), None));
        fs::write(deep.join(".editorconfig"), "root=true\n").unwrap();
        assert_eq!(of("m.py"), (None, None));
    }
}
