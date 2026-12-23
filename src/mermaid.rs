//! Mermaid: подсветка исходного текста и блок-схемы псевдографикой.
//!
//! Описания этого языка для `syntect` нет, поэтому подсветка своя. Её разбор построчный и без состояния: вид диаграммы, ключевые слова, стрелки,
//! подписи в скобках, кавычках и между `|`, комментарии `%%`, числа, классы `:::`.

mod canvas;
mod flow;
mod layout;

use crate::style::Tone;

/// Виды диаграмм: слово в начале описания.
const DIAGRAMS: &[&str] = &[
    "graph",
    "flowchart",
    "sequencediagram",
    "classdiagram",
    "classdiagram-v2",
    "statediagram",
    "statediagram-v2",
    "erdiagram",
    "journey",
    "gantt",
    "pie",
    "quadrantchart",
    "requirementdiagram",
    "gitgraph",
    "c4context",
    "c4container",
    "c4component",
    "c4dynamic",
    "c4deployment",
    "mindmap",
    "timeline",
    "zenuml",
    "sankey-beta",
    "xychart-beta",
    "block-beta",
    "packet-beta",
    "kanban",
    "architecture-beta",
    "radar-beta",
];

/// Остальные ключевые слова, без учёта регистра.
const KEYWORDS: &[&str] = &[
    "subgraph",
    "end",
    "direction",
    "td",
    "tb",
    "bt",
    "rl",
    "lr",
    "participant",
    "actor",
    "as",
    "loop",
    "alt",
    "else",
    "opt",
    "par",
    "and",
    "critical",
    "option",
    "break",
    "rect",
    "note",
    "over",
    "left",
    "right",
    "of",
    "activate",
    "deactivate",
    "autonumber",
    "box",
    "create",
    "destroy",
    "class",
    "classdef",
    "style",
    "linkstyle",
    "click",
    "callback",
    "call",
    "href",
    "state",
    "section",
    "title",
    "dateformat",
    "axisformat",
    "tickinterval",
    "excludes",
    "includes",
    "todaymarker",
    "weekday",
    "commit",
    "branch",
    "checkout",
    "merge",
    "cherry-pick",
    "accTitle",
    "accDescr",
    "showdata",
    "namespace",
];

/// Строки готовой диаграммы, если её вид поддерживается и она не шире `width`.
pub fn draw(text: &str, width: usize) -> Option<Vec<Vec<(String, Tone)>>> {
    Some(layout::draw(&flow::parse(text)?, width)?.lines())
}

/// Роли участков строки: начало участка в байтах и роль до следующего.
pub fn tones(line: &str) -> Vec<(usize, Tone)> {
    let mut out: Vec<(usize, Tone)> = Vec::new();
    // Участки идут по возрастанию, соседние разной роли.
    let mut put = |at: usize, tone: Tone| {
        if out.last().is_some_and(|last| last.0 == at) {
            out.pop();
        }
        if out.last().is_none_or(|last| last.1 != tone) {
            out.push((at, tone));
        }
    };
    put(0, Tone::Text);
    let bytes = line.as_bytes();
    // Слово в начале строки, кроме отступа, может быть видом диаграммы.
    let first_word = line.len() - line.trim_start().len();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &line[at..];
        let c = rest.chars().next().expect("not at the end");
        if rest.starts_with("%%") {
            put(at, Tone::Comment);
            break;
        }
        if c == '"' {
            let end = rest[1..].find('"').map_or(line.len(), |i| at + i + 2);
            put(at, Tone::String);
            put(end, Tone::Text);
            at = end;
            continue;
        }
        // Подпись связи `|текст|`.
        if c == '|'
            && let Some(close) = rest[1..].find('|')
        {
            put(at, Tone::String);
            at += close + 2;
            put(at, Tone::Text);
            continue;
        }
        // Подпись узла в скобках: A[текст], B(текст), C{текст}, D((текст)).
        if let Some(close) = closing(c) {
            let depth = rest.chars().take_while(|ch| *ch == c).count();
            let inner = at + depth;
            let tail = &line[inner..];
            let end = tail.find(close).map_or(line.len(), |i| inner + i);
            put(at, Tone::Marker);
            put(inner, Tone::String);
            put(end, Tone::Marker);
            let after = line[end..].chars().take_while(|ch| *ch == close).count();
            at = (end + after).min(line.len());
            put(at, Tone::Text);
            continue;
        }
        // Класс узла `:::имя`.
        if let Some(class) = rest.strip_prefix(":::") {
            let name = class
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '-'))
                .map_or(line.len(), |i| at + 3 + i);
            put(at, Tone::Type);
            put(name, Tone::Text);
            at = name;
            continue;
        }
        // Стрелка или линия: -->, ---, -.->, ==>, ->>, --x, <-->, ..>, |>.
        let run = rest
            .chars()
            .take_while(|ch| matches!(ch, '-' | '=' | '.' | '<' | '>' | '~'))
            .count();
        if run >= 2 || (run == 1 && c == '>') {
            let mut end = at + run;
            // Окончания `x` и `o`: --x, --o.
            if run >= 2
                && let Some(next) = line[end..].chars().next()
                && matches!(next, 'x' | 'o')
                && !line[end + 1..].starts_with(|ch: char| ch.is_alphanumeric())
            {
                end += 1;
            }
            put(at, Tone::Function);
            put(end, Tone::Text);
            at = end;
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let len = rest
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '-'))
                .unwrap_or(rest.len());
            let word = rest[..len].trim_end_matches('-');
            let lower = word.to_lowercase();
            let diagram = at == first_word && DIAGRAMS.contains(&lower.as_str());
            let keyword = diagram || KEYWORDS.iter().any(|k| k.to_lowercase() == lower);
            let tone = if keyword { Tone::Keyword } else { Tone::Text };
            put(at, tone);
            at += word.len().max(c.len_utf8());
            put(at, Tone::Text);
            continue;
        }
        if c.is_ascii_digit() {
            let len = rest
                .find(|ch: char| !(ch.is_ascii_digit() || ch == '.'))
                .unwrap_or(rest.len());
            put(at, Tone::Number);
            at += len;
            put(at, Tone::Text);
            continue;
        }
        at += c.len_utf8();
    }
    out
}

fn closing(open: char) -> Option<char> {
    match open {
        '[' => Some(']'),
        '(' => Some(')'),
        '{' => Some('}'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Роль каждого слова строки.
    fn roles(line: &str, words: &[&str]) -> Vec<Tone> {
        let tones = tones(line);
        words
            .iter()
            .map(|w| {
                let at = line.find(w).unwrap_or_else(|| panic!("{w}"));
                let index = tones.partition_point(|(start, _)| *start <= at);
                tones[index - 1].1
            })
            .collect()
    }

    #[test]
    fn flowchart() {
        use Tone::*;
        assert_eq!(roles("graph TD", &["graph", "TD"]), [Keyword, Keyword]);
        assert_eq!(
            roles("flowchart LR", &["flowchart", "LR"]),
            [Keyword, Keyword]
        );
        let line = "    A[Начало] -->|да| B(Шаг) --- C{Выбор}";
        assert_eq!(
            roles(
                line,
                &["A", "Начало", "-->", "да", "B", "Шаг", "---", "Выбор"]
            ),
            [
                Text, String, Function, String, Text, String, Function, String
            ]
        );
        assert_eq!(roles(line, &["["]), [Marker]);
        assert_eq!(
            roles("  D((Круг)) -.-> E", &["Круг", "-.->", "E"]),
            [String, Function, Text]
        );
        assert_eq!(
            roles("  F ==> G --x H --o I", &["==>", "--x", "--o", "I"]),
            [Function, Function, Function, Text]
        );
        assert_eq!(
            roles("  subgraph Группа", &["subgraph", "Группа"]),
            [Keyword, Text]
        );
        assert_eq!(roles("  end", &["end"]), [Keyword]);
        assert_eq!(
            roles("  A:::важный --> B", &[":::важный", "-->"]),
            [Type, Function]
        );
        assert_eq!(
            roles("  classDef важный fill:#f96", &["classDef", "важный"]),
            [Keyword, Text]
        );
    }

    #[test]
    fn sequence_and_others() {
        use Tone::*;
        assert_eq!(roles("sequenceDiagram", &["sequenceDiagram"]), [Keyword]);
        let line = "    Алиса->>Боб: Привет";
        assert_eq!(
            roles(line, &["Алиса", "->>", "Боб", "Привет"]),
            [Text, Function, Text, Text]
        );
        assert_eq!(
            roles(
                "    participant A as Алиса",
                &["participant", "A", "as", "Алиса"]
            ),
            [Keyword, Text, Keyword, Text]
        );
        assert_eq!(
            roles("    Note right of A: текст", &["Note", "right", "of"]),
            [Keyword, Keyword, Keyword]
        );
        assert_eq!(
            roles("pie title Питомцы", &["pie", "title", "Питомцы"]),
            [Keyword, Keyword, Text]
        );
        assert_eq!(
            roles("    \"Собаки\" : 386", &["Собаки", "386"]),
            [String, Number]
        );
        assert_eq!(
            roles("  %% комментарий --> A", &["%%", "-->"]),
            [Comment, Comment]
        );
        assert_eq!(roles("%%{init: {'theme':'dark'}}%%", &["init"]), [Comment]);
    }

    #[test]
    fn words_that_look_like_keywords_inside_names_are_plain() {
        use Tone::*;
        // «graph» не в начале строки, «endpoint» не «end».
        assert_eq!(roles("  A --> graph", &["graph"]), [Text]);
        assert_eq!(roles("  endpoint --> B", &["endpoint"]), [Text]);
        assert_eq!(roles("  box1 --> B", &["box1"]), [Text]);
    }

    #[test]
    fn broken_lines_do_not_panic() {
        for line in [
            "",
            "[",
            "A[без конца",
            "\"без конца",
            "|",
            "-",
            ">",
            ":::",
            "%",
            "A((",
            "ж->",
            "-->x",
            "--oж",
            "日本語 --> 한국어",
            "\t",
            "A[] --> B()",
        ] {
            let got = tones(line);
            assert_eq!(got[0].0, 0, "{line:?}");
            let ordered = got.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 != w[1].1);
            assert!(ordered, "{line:?}: {got:?}");
            assert!(
                got.iter().all(|(at, _)| line.is_char_boundary(*at)),
                "{line:?}"
            );
        }
    }
}
