use super::*;

fn doc(text: &str, width: usize) -> Doc {
    Doc::build(text, width, 4, None)
}

fn shown(doc: &Doc) -> Vec<String> {
    doc.lines
        .iter()
        .map(|l| {
            let mut s: String = l.spans.iter().map(|s| s.text.as_str()).collect();
            if let Some(c) = &l.code {
                s += &doc.code[c.block as usize].lines[c.line as usize][c.bytes.clone()];
            }
            s.trim_end().to_owned()
        })
        .collect()
}

fn render(text: &str, width: usize) -> Vec<String> {
    shown(&doc(text, width))
}

fn find<'a>(doc: &'a Doc, text: &str) -> &'a Span {
    let mut spans = doc.lines.iter().flat_map(|l| &l.spans);
    spans
        .find(|s| s.text == text)
        .unwrap_or_else(|| panic!("no span {text:?}"))
}

#[test]
fn headings_and_paragraphs() {
    let got = render("# Один\nтекст\nдальше\n\n## Два\n### Три", 10);
    let want = [
        "Один",
        "══════════",
        "",
        "текст",
        "дальше",
        "",
        "Два",
        "──────────",
        "",
        "Три",
    ];
    assert_eq!(got, want);
}

#[test]
fn inline_marks() {
    let d = doc("**ж** *к* ~~з~~ `код` ***оба***", 80);
    assert!(find(&d, "ж").mark.bold);
    assert!(find(&d, "к").mark.italic);
    assert!(find(&d, "з").mark.strike);
    assert_eq!(find(&d, "код").mark.tone, Tone::Code);
    assert!(find(&d, "оба").mark.bold && find(&d, "оба").mark.italic);
}

#[test]
fn hard_breaks() {
    assert_eq!(render("один  \nдва\\\nтри", 80), ["один", "два", "три"]);
}

#[test]
fn lists() {
    let text = "- один\n- два\n  - внутри\n    - глубже\n- три\n\nтекст\n\n3. a\n4. b\n";
    let want = [
        "• один",
        "• два",
        "  ◦ внутри",
        "    ▪ глубже",
        "• три",
        "",
        "текст",
        "",
        "3. a",
        "4. b",
    ];
    assert_eq!(render(text, 80), want);
}

#[test]
fn loose_lists_and_item_blocks() {
    let text = "- один\n\n  второй абзац\n\n- два\n";
    assert_eq!(
        render(text, 80),
        ["• один", "", "  второй абзац", "", "• два"]
    );
    let text = "- код:\n  ```\n  x\n  ```\n- дальше\n";
    assert_eq!(
        render(text, 80),
        ["• код:", "  ┌─", "  │ x", "  └─", "• дальше"]
    );
}

#[test]
fn wrapped_items_are_aligned() {
    assert_eq!(render("10. один два три", 12), ["10. один два", "    три"]);
}

#[test]
fn tasks_and_empty_items() {
    let text = "- [ ] нет\n- [x] да\n-\n1. [ ] номер\n";
    let got = render(text, 80);
    assert_eq!(&got[..3], ["☐ нет", "☑ да", "•"]);
    assert_eq!(got.last().unwrap(), "1. ☐ номер");
}

#[test]
fn quotes_and_alerts() {
    let text = "> один\n>\n> > два\n\n> [!WARNING]\n> осторожно\n";
    let want = ["▌ один", "▌", "▌ ▌ два", "", "▌ Warning", "▌ осторожно"];
    assert_eq!(render(text, 80), want);
}

#[test]
fn code_blocks() {
    let got = render("```rust\nfn a() {}\n\n\tb\n```\n\n    отступ\n", 80);
    let want = [
        "┌─ rust",
        "│ fn a() {}",
        "│",
        "│ \tb",
        "└─",
        "",
        "┌─",
        "│ отступ",
        "└─",
    ];
    assert_eq!(got, want);
    assert_eq!(
        render("```\nabcdefgh\n```", 8),
        ["┌─", "│ abcdef", "│ gh", "└─"]
    );
}

#[test]
fn tables() {
    let text = "| имя | год |\n|:--|--:|\n| Анна | 5 |\n| Б | 1999 |\n";
    let want = [
        "┌──────┬──────┐",
        "│ имя  │  год │",
        "├──────┼──────┤",
        "│ Анна │    5 │",
        "│ Б    │ 1999 │",
        "└──────┴──────┘",
    ];
    assert_eq!(render(text, 80), want);
    assert!(find(&doc(text, 80), "имя").mark.bold);
}

#[test]
fn wide_tables_wrap_inside_cells() {
    let text = "| a | описание |\n|---|---|\n| 1 | один два три четыре |\n| 2 | пять |\n";
    let want = [
        "┌───┬──────────┐",
        "│ a │ описание │",
        "├───┼──────────┤",
        "│ 1 │ один два │",
        "│   │ три      │",
        "│   │ четыре   │",
        "├───┼──────────┤",
        "│ 2 │ пять     │",
        "└───┴──────────┘",
    ];
    assert_eq!(render(text, 16), want);
}

#[test]
fn table_lines_have_equal_width_and_fit() {
    let text = "| a | 日本語 | `код` e\u{301} |\n|:-:|--|--|\n| длинноеслово | x | |\n| y |\n";
    for width in 16..60 {
        let lines = render(text, width);
        let widths: Vec<usize> = lines.iter().map(|l| layout::width(l, 4)).collect();
        assert!(
            widths.iter().all(|w| *w == widths[0] && *w <= width),
            "{width}: {lines:#?}"
        );
    }
}

#[test]
fn links() {
    let d = doc(
        "[т](http://a.ru) <http://b.ru> https://c.ru/x_y_z, www.d.ru e@f.ru `http://g.ru` file.md",
        200,
    );
    let url = |t: &str| match &d.items[find(&d, t).item.unwrap() as usize] {
        Item::Link(url) => url.as_str(),
        other => panic!("{other:?}"),
    };
    assert_eq!(url("т"), "http://a.ru");
    assert_eq!(url("http://b.ru"), "http://b.ru");
    assert_eq!(url("https://c.ru/x_y_z"), "https://c.ru/x_y_z");
    assert_eq!(url("www.d.ru"), "http://www.d.ru");
    assert_eq!(url("e@f.ru"), "mailto:e@f.ru");
    assert_eq!(find(&d, "http://g.ru").item, None);
    assert_eq!(d.items.len(), 5);
    // Порядок выбора совпадает с порядком на экране.
    let order: Vec<_> = d.order.iter().map(|(i, _)| *i).collect();
    let shown: Vec<_> = d
        .lines
        .iter()
        .flat_map(|l| &l.spans)
        .filter_map(|s| s.item)
        .collect();
    assert_eq!(order, shown);
}

#[test]
fn link_survives_wrapping() {
    let d = doc("текст https://example.com/aaaaaaaaaaaaaaaaaaaa", 20);
    let linked = d
        .lines
        .iter()
        .flat_map(|l| &l.spans)
        .filter(|s| s.item.is_some());
    let text: String = linked.map(|s| s.text.as_str()).collect();
    assert_eq!(text, "https://example.com/aaaaaaaaaaaaaaaaaaaa");
}

#[test]
fn images_footnotes_html_math_and_metadata() {
    let text = "---\ntitle: x\n---\n\n![кот](cat.png) сноска[^1] <b>html</b> $x^2$\n\n[^1]: Пояснение\n\n<div>\n";
    let want = [
        "title: x",
        "",
        "▣ кот (cat.png) сноска[1] <b>html</b> x²",
        "",
        "[1] Пояснение",
        "",
        "<div>",
    ];
    assert_eq!(render(text, 80), want);
}

#[test]
fn rule_and_empty_document() {
    assert_eq!(render("a\n\n---\n\nb", 5), ["a", "", "─────", "", "b"]);
    assert!(render("", 80).is_empty());
    assert!(render("\n\n", 80).is_empty());
}

#[test]
fn crlf_renders_the_same() {
    let text = "# A\n\nтекст\nещё\n\n- a\n- b\n\n```\nx\ny\n```\n\n| a |\n|---|\n| b |\n";
    assert_eq!(render(text, 40), render(&text.replace('\n', "\r\n"), 40));
}

#[test]
fn source_positions_are_monotonic_and_exact() {
    let text = "# Глава\n\nабзац один два три\n\n- пункт\n\n```\ncode\n```\n\nконец\n";
    let d = doc(text, 12);
    assert!(d.lines.is_sorted_by_key(|l| l.src));
    for word in ["Глава", "абзац", "три", "пункт", "конец"] {
        let line = d.line_at(text.find(word).unwrap());
        assert!(
            shown(&d)[line].contains(word),
            "{word}: {:?}",
            shown(&d)[line]
        );
    }
    assert_eq!(doc("", 10).line_at(5), 0);
}

#[test]
fn any_width_and_odd_input_do_not_panic() {
    let mut text = String::from("> - > 1. [ ] a **b\n\t\tx\n\n| a | b |\n|-|-|\n| 1 |\n\n");
    text += "e\u{301}\u{200b}\u{7}\t日本 [a](b \"c\") ![](x) [^n]\n\n[^n]: > - x\n";
    text += &"> ".repeat(300);
    text += "глубоко\n\n";
    text += &(0..60)
        .map(|i| format!("{}- x\n", "  ".repeat(i)))
        .collect::<String>();
    for width in 0..50 {
        let d = doc(&text, width);
        assert!(d.lines.is_sorted_by_key(|l| l.src));
        for line in &d.lines {
            assert!(line.spans.iter().all(|s| !s.text.contains('\n')));
        }
    }
    for end in (0..text.len())
        .step_by(3)
        .filter(|i| text.is_char_boundary(*i))
    {
        doc(&text[..end], 20);
    }
}

#[test]
fn tasks_know_their_place() {
    let text = "- [ ] а\n1. [x] б\n\n> - [X] в\n";
    let d = doc(text, 40);
    let tasks: Vec<_> = d
        .items
        .iter()
        .map(|i| match i {
            Item::Task { src, done } => (&text[*src..*src + 3], *done),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(tasks, [("[ ]", false), ("[x]", true), ("[X]", true)]);
    assert_eq!(d.order.len(), 3);
}

#[test]
fn headings_have_unique_slugs() {
    let text = "# Один `код`\n\nтекст\n\n## Два\n## Два\n\n```\n# нет\n```\n\nТри\n===\n";
    let got: Vec<_> = headings(text)
        .into_iter()
        .map(|h| (h.level, h.text, h.slug))
        .collect();
    let want = [
        (1, "Один код", "один-код"),
        (2, "Два", "два"),
        (2, "Два", "два-1"),
        (1, "Три", "три"),
    ];
    assert_eq!(got, want.map(|(l, t, s)| (l, t.to_owned(), s.to_owned())));
}

#[test]
fn wrapped_lines_know_how_they_join() {
    let d = doc("> один два\n\n```\nabcdefgh\n```\n\nдлинноеслово", 8);
    let joins: Vec<_> = d
        .lines
        .iter()
        .filter(|l| !l.is_blank())
        .map(|l| l.join)
        .collect();
    use Join::*;
    assert_eq!(joins, [New, Space, New, New, Glue, New, New, Glue]);
    assert_eq!(d.lines[1].prefix, 1);
}

#[test]
fn formulas() {
    assert_eq!(
        render("при $x \\to 0$ и $\\foo$", 80),
        ["при x → 0 и $\\foo$"]
    );
    let text = "текст\n$$\n\\frac{a}{b}\n$$\nдальше";
    assert_eq!(render(text, 80), ["текст", "    a/b", "дальше"]);
    let text = "$$\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}$$";
    assert_eq!(render(text, 80), ["    ⎛1  2⎞", "    ⎝3  4⎠"]);
    assert_eq!(
        render("```math\nx^2\n```\n\nтекст", 80),
        ["    x²", "", "текст"]
    );
    assert_eq!(
        render("```math\n\\foo\n```", 80),
        ["┌─ math", "│ \\foo", "└─"]
    );
    assert_eq!(render("$$\\foo$$", 80), ["    $$\\foo$$"]);
    let table = "| a |\n|---|\n| $x_1$ |\n";
    assert_eq!(render(table, 80)[3], "│ x₁ │");
    assert_eq!(render("цена $5 и $10", 80), ["цена $5 и $10"]);
}

mod images {
    use super::*;
    use crate::graphics::tests::{kitty, picture};

    fn with_pictures(text: &str, width: usize) -> Doc {
        let dir = tempfile::tempdir().unwrap();
        picture(&dir.path().join("a.png"), 100, 60);
        picture(&dir.path().join("широкая.png"), 2000, 200);
        let images = Images {
            graphics: kitty(),
            document: Some(dir.path().join("doc.md")),
        };
        Doc::build(text, width, 4, Some(&images))
    }

    fn rows(d: &Doc) -> usize {
        d.lines.iter().filter(|l| l.image.is_some()).count()
    }

    #[test]
    fn picture_takes_rows_and_has_a_caption() {
        let d = with_pictures("до\n\n![кот](a.png)\n\nпосле", 80);
        assert_eq!(shown(&d), ["до", "", "", "", "", "кот", "", "после"]);
        assert_eq!(
            (d.images[0].columns, d.images[0].rows, rows(&d)),
            (10, 3, 3)
        );
        assert!(d.lines.is_sorted_by_key(|l| l.src));
        let d = with_pictures("![](%D1%88%D0%B8%D1%80%D0%BE%D0%BA%D0%B0%D1%8F.png)", 40);
        assert_eq!((d.images[0].columns, d.images[0].rows), (40, 2));
        assert_eq!(d.lines.len(), 2, "no caption without alt text");
    }

    #[test]
    fn several_pictures_and_prefixes() {
        let d = with_pictures("> ![один](a.png)\n> ![нет](none.png)\n> ![два](a.png)", 80);
        let text = shown(&d);
        assert_eq!(rows(&d), 6);
        assert!(text.iter().all(|l| l.starts_with('▌')));
        assert!(text.contains(&"▌ ▣ нет (none.png)".to_owned()));
        assert_eq!(text.last().unwrap(), "▌ два");
    }

    #[test]
    fn linked_picture_can_be_selected() {
        let d = with_pictures("[![](a.png)](https://a.ru)", 80);
        assert_eq!(rows(&d), 3);
        assert_eq!(d.items, [Item::Link("https://a.ru".into())]);
        assert_eq!(d.order.len(), 1);
    }

    #[test]
    fn text_remains_text() {
        for text in [
            "слово ![кот](a.png)",
            "![кот](none.png)",
            "![кот](https://a.ru/a.png)",
            "![кот](file:///a.png)",
            "![кот](//server/a.png)",
            "![кот](data:image/png;base64,AAAA)",
            "| ![кот](a.png) |\n|---|\n",
            "# ![кот](a.png)",
        ] {
            let d = with_pictures(text, 80);
            assert_eq!(rows(&d), 0, "{text}");
            assert!(shown(&d).join("\n").contains("▣ кот"), "{text}");
        }
    }
}

#[test]
fn plain_text_is_shown_as_it_is() {
    let text = "# не заголовок\r\n\r\n- [ ] **не** [ссылка](a.md)\n\n\tотступ  два\n$x^2$";
    let doc = Doc::plain(text, 60, 4);
    let lines: Vec<String> = doc
        .lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
        .collect();
    assert_eq!(
        lines,
        [
            "# не заголовок",
            "",
            "- [ ] **не** [ссылка](a.md)",
            "",
            "\tотступ  два",
            "$x^2$"
        ]
    );
    assert!(doc.items.is_empty() && doc.code.is_empty() && doc.images.is_empty());
    let marks = doc.lines.iter().flat_map(|l| &l.spans).map(|s| s.mark);
    assert!(marks.into_iter().all(|m| m == Mark::TEXT));
    // Место в тексте находится точно, в том числе у пустых строк.
    for (number, line) in doc.lines.iter().enumerate() {
        assert_eq!(doc.line_at(line.src), number);
    }
    assert!(text[doc.lines[4].src..].starts_with("\tотступ"));
    assert!(Doc::plain("", 60, 4).lines.is_empty());
}

#[test]
fn plain_text_is_wrapped_without_losses() {
    let text = "раз два три четыре пять\nдлинноеслововширинуокна 日本語\n";
    for width in 1..30 {
        let doc = Doc::plain(text, width, 4);
        let mut whole = String::new();
        for line in &doc.lines {
            if line.join == Join::New && !whole.is_empty() {
                whole.push('\n');
            }
            whole.extend(line.spans.iter().map(|s| s.text.as_str()));
        }
        assert_eq!(whole, text.trim_end());
        assert!(doc.lines.is_sorted_by_key(|l| l.src));
    }
}

#[test]
fn mermaid_flowcharts_are_drawn() {
    let text =
        "до\n\n```mermaid\nflowchart LR\n  A[\"Токен\"] <-->|\"вход\"| B[(\"База\")]\n```\n\nпосле";
    let want = [
        "до",
        "",
        "                   ╭──────╮",
        "┌───────┐          ├──────┤",
        "│ Токен │◄─ вход ─►│ База │",
        "└───────┘          ╰──────╯",
        "",
        "после",
    ];
    assert_eq!(render(text, 40), want);
    // Поперёк не помещается, и схема поворачивается.
    let turned = render(text, 20);
    assert!(turned.iter().any(|l| l.trim() == "▼"), "{turned:#?}");
    assert!(turned.iter().all(|l| layout::width(l, 4) <= 20));
}

#[test]
fn mermaid_source_is_shown_when_there_is_no_picture() {
    let narrow = render("```mermaid\ngraph LR\n  A[Первый] --> B\n```", 9);
    assert_eq!(narrow[0], "┌─ mermaid");
    let other = render("```mermaid\nsequenceDiagram\n  A->>B: x\n```", 40);
    assert_eq!(other[..2], ["┌─ mermaid", "│ sequenceDiagram"]);
}
