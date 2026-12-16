//! Строчные комментарии: закомментировать строки и вернуть как было.

/// Знаки вокруг закомментированной строки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marks {
    open: &'static str,
    close: &'static str,
}

/// Знаки комментария языка; без языка текст считается Markdown. `None`: у
/// языка комментариев нет.
pub fn marks(language: Option<&str>) -> Option<Marks> {
    let line = |open| Some(Marks { open, close: "" });
    match language {
        None => Some(Marks {
            open: "<!--",
            close: "-->",
        }),
        Some(
            "c" | "cpp" | "rust" | "groovy" | "jenkinsfile" | "javascript" | "typescript" | "tsx"
            | "go",
        ) => line("//"),
        Some(
            "python" | "bash" | "powershell" | "qmake" | "cmake" | "yaml" | "dockerfile" | "toml"
            | "makefile",
        ) => line("#"),
        Some("bat") => line("rem"),
        Some("sql") => line("--"),
        Some(_) => None,
    }
}

const BLANK: [char; 2] = [' ', '\t'];

/// Строка без комментария. `None`: она не закомментирована.
fn uncommented(line: &str, marks: Marks) -> Option<String> {
    let body = line.trim_start_matches(BLANK);
    let lead = &line[..line.len() - body.len()];
    let start = body.get(..marks.open.len())?;
    if !start.eq_ignore_ascii_case(marks.open) {
        return None;
    }
    let rest = &body[marks.open.len()..];
    // `remove.exe`: не комментарий.
    let word = marks.open.ends_with(|c: char| c.is_alphabetic());
    if word && rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    let rest = match marks.close {
        "" => rest,
        close => {
            let rest = rest.trim_end().strip_suffix(close)?;
            rest.strip_suffix(' ').unwrap_or(rest)
        }
    };
    Some(format!("{lead}{rest}"))
}

/// Что сделать с каждой строкой: если закомментированы все, комментарий
/// снимается, иначе ставится у самого левого отступа.
pub fn toggle(lines: &[String], marks: Marks) -> impl Fn(&str) -> String + use<> {
    let full = || lines.iter().filter(|l| !l.trim().is_empty());
    let remove = full().next().is_some() && full().all(|l| uncommented(l, marks).is_some());
    let column = full()
        .map(|l| l.len() - l.trim_start_matches(BLANK).len())
        .min();
    move |line| {
        if line.trim().is_empty() && column.is_some() {
            return line.to_owned();
        }
        if remove {
            return uncommented(line, marks).unwrap_or_else(|| line.to_owned());
        }
        let (lead, body) = line.split_at(column.unwrap_or(line.len()));
        match marks.close {
            "" => format!("{lead}{} {body}", marks.open),
            close => format!("{lead}{} {body} {close}", marks.open),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(language: Option<&str>, text: &str) -> String {
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        let change = toggle(&lines, marks(language).unwrap());
        let out: Vec<String> = lines.iter().map(|l| change(l)).collect();
        out.join("\n")
    }

    #[test]
    fn comments_go_on_and_off() {
        for (language, text, want) in [
            (
                Some("rust"),
                "    a\n\n        b",
                "    // a\n\n    //     b",
            ),
            (Some("makefile"), "\tcc a", "\t# cc a"),
            (Some("bat"), "echo 1", "rem echo 1"),
            (Some("sql"), "select 1", "-- select 1"),
            (None, "текст", "<!-- текст -->"),
        ] {
            assert_eq!(run(language, text), want);
            assert_eq!(run(language, want), text);
        }
        // Закомментировано не всё: комментарий добавляется всем.
        assert_eq!(run(Some("c"), "// a\nb"), "// // a\n// b");
        assert_eq!(run(Some("c"), "//a"), "a");
        assert_eq!(run(Some("bat"), "REM a"), "a");
        assert_eq!(run(Some("bat"), "remove.exe"), "rem remove.exe");
        assert_eq!(run(Some("python"), ""), "# ");
        assert_eq!(marks(Some("json")), None);
    }
}
