//! Разбор `flowchart` и `graph`.
//!
//! Непонятная запись не угадывается: разбор возвращает `None`, и просмотр
//! показывает исходный текст.

use std::collections::HashMap;

use super::canvas::Stroke;

const MAX_NODES: usize = 200;
const MAX_EDGES: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Right,
    Left,
    Down,
    Up,
}

impl Dir {
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }

    pub fn is_reversed(self) -> bool {
        matches!(self, Self::Left | Self::Up)
    }

    pub fn turned(self) -> Self {
        match self {
            Self::Right => Self::Down,
            Self::Left => Self::Up,
            Self::Down => Self::Right,
            Self::Up => Self::Left,
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word.to_uppercase().as_str() {
            "LR" | ">" => Some(Self::Right),
            "RL" | "<" => Some(Self::Left),
            "TB" | "TD" | "V" => Some(Self::Down),
            "BT" | "^" => Some(Self::Up),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Box,
    Round,
    Stadium,
    Subroutine,
    Cylinder,
    Circle,
    DoubleCircle,
    Diamond,
    Hexagon,
    Flag,
    /// Скошенные углы: верхние и нижние, левый и правый.
    Slanted([Option<char>; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Head {
    None,
    Arrow,
    Circle,
    Cross,
}

/// Конец связи: узел или целая группа.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum End {
    Node(usize),
    Group(usize),
}

#[derive(Debug)]
pub struct Node {
    pub text: String,
    pub shape: Shape,
    pub group: Option<usize>,
    /// Порядок появления вместе с группами.
    pub order: usize,
}

#[derive(Debug)]
pub struct Group {
    pub title: String,
    pub parent: Option<usize>,
    pub dir: Option<Dir>,
    pub order: usize,
}

#[derive(Debug)]
pub struct Edge {
    pub from: End,
    pub to: End,
    pub tail: Head,
    pub head: Head,
    pub stroke: Stroke,
    pub label: String,
}

#[derive(Debug)]
pub struct Flow {
    pub dir: Dir,
    pub nodes: Vec<Node>,
    pub groups: Vec<Group>,
    pub edges: Vec<Edge>,
}

pub fn parse(text: &str) -> Option<Flow> {
    let mut parser = Parser {
        rest: skip_front_matter(text),
        flow: Flow {
            dir: Dir::Down,
            nodes: Vec::new(),
            groups: Vec::new(),
            edges: Vec::new(),
        },
        ids: HashMap::new(),
        group_ids: HashMap::new(),
        open: Vec::new(),
        order: 0,
    };
    parser.header()?;
    while parser.statement()? {}
    parser.finish()
}

fn skip_front_matter(text: &str) -> &str {
    let start = text.trim_start();
    let body = start.strip_prefix("---").and_then(|rest| {
        let end = rest.find("\n---")?;
        rest[end + 4..].split_once('\n').map(|(_, body)| body)
    });
    body.unwrap_or(start)
}

struct Parser<'a> {
    rest: &'a str,
    flow: Flow,
    ids: HashMap<String, usize>,
    group_ids: HashMap<String, usize>,
    open: Vec<usize>,
    order: usize,
}

/// Начало связи до подписи: наконечник слева, вид линии и чем она закроется.
struct Open {
    tail: Head,
    stroke: Stroke,
    line: char,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, prefix: &str) -> bool {
        let rest = self.rest.strip_prefix(prefix);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn eat_while(&mut self, f: impl Fn(char) -> bool) -> usize {
        let len = self.rest.find(|c| !f(c)).unwrap_or(self.rest.len());
        self.rest = &self.rest[len..];
        len
    }

    fn spaces(&mut self) {
        self.eat_while(|c| c == ' ' || c == '\t');
    }

    /// Пробелы, переводы строк, `;` и комментарии между описаниями.
    fn blank(&mut self) {
        loop {
            self.eat_while(|c| c.is_whitespace() || c == ';');
            if !self.rest.starts_with("%%") {
                return;
            }
            self.line();
        }
    }

    /// Остаток строки.
    fn line(&mut self) -> &'a str {
        let end = self.rest.find('\n').unwrap_or(self.rest.len());
        let (line, rest) = self.rest.split_at(end);
        self.rest = rest;
        line.trim()
    }

    /// Остаток описания: до конца строки или `;`.
    fn tail(&mut self) -> &'a str {
        let mut quoted = false;
        let end = self.rest.find(|c| {
            quoted ^= c == '"';
            c == '\n' || c == ';' && !quoted
        });
        let (tail, rest) = self.rest.split_at(end.unwrap_or(self.rest.len()));
        self.rest = rest;
        tail.trim()
    }

    fn header(&mut self) -> Option<()> {
        self.blank();
        let head = self.tail();
        let mut words = head.split_whitespace();
        let kind = words.next()?.to_lowercase();
        if !matches!(kind.as_str(), "graph" | "flowchart" | "flowchart-elk") {
            return None;
        }
        if let Some(word) = words.next() {
            self.flow.dir = Dir::parse(word)?;
        }
        words.next().is_none().then_some(())
    }

    /// Одно описание. `false`: текст кончился.
    fn statement(&mut self) -> Option<bool> {
        self.blank();
        if self.rest.is_empty() {
            return Some(false);
        }
        let word = self.rest.split([' ', '\t', '\r', '\n', ';']).next()?;
        match word {
            "subgraph" => {
                self.eat(word);
                let title = self.tail();
                self.subgraph(title);
            }
            "end" => {
                self.eat(word);
                self.open.pop()?;
            }
            "direction" => {
                self.eat(word);
                let dir = Dir::parse(self.tail())?;
                match self.open.last() {
                    Some(group) => self.flow.groups[*group].dir = Some(dir),
                    None => self.flow.dir = dir,
                }
            }
            "classDef" | "class" | "style" | "linkStyle" | "click" => {
                self.tail();
            }
            _ if word.starts_with("accTitle") || word.starts_with("accDescr") => {
                let line = self.line();
                if line.ends_with('{') {
                    self.rest = &self.rest[self.rest.find('}')? + 1..];
                }
            }
            _ => self.chain()?,
        }
        let small = self.flow.nodes.len() + self.flow.groups.len() <= MAX_NODES
            && self.flow.edges.len() <= MAX_EDGES;
        small.then_some(true)
    }

    fn next_order(&mut self) -> usize {
        self.order += 1;
        self.order
    }

    fn subgraph(&mut self, text: &str) {
        let (id, title) = match text.split_once('[') {
            Some((id, title)) => (id.trim(), title.trim_end().trim_end_matches(']')),
            None => (text.trim_matches('"'), text),
        };
        let group = self.flow.groups.len();
        let order = self.next_order();
        self.flow.groups.push(Group {
            title: clean(title).replace('\n', " "),
            parent: self.open.last().copied(),
            dir: None,
            order,
        });
        if !id.is_empty() {
            self.group_ids.entry(id.to_owned()).or_insert(group);
        }
        self.open.push(group);
    }

    /// `A & B --> C --> D`.
    fn chain(&mut self) -> Option<()> {
        let mut from = self.nodes()?;
        loop {
            self.spaces();
            if self.rest.is_empty() || self.rest.starts_with(['\r', '\n', ';', '%']) {
                return Some(());
            }
            let (tail, head, stroke, label) = self.link()?;
            // После связи узел может стоять на следующей строке.
            self.eat_while(char::is_whitespace);
            let to = self.nodes()?;
            for &a in &from {
                for &b in &to {
                    self.flow.edges.push(Edge {
                        from: End::Node(a),
                        to: End::Node(b),
                        tail,
                        head,
                        stroke,
                        label: label.clone(),
                    });
                }
            }
            if self.flow.edges.len() > MAX_EDGES {
                return None;
            }
            from = to;
        }
    }

    fn nodes(&mut self) -> Option<Vec<usize>> {
        let mut out = vec![self.node()?];
        loop {
            let before = self.rest;
            self.spaces();
            if !self.eat("&") {
                self.rest = before;
                return Some(out);
            }
            self.eat_while(char::is_whitespace);
            out.push(self.node()?);
        }
    }

    fn node(&mut self) -> Option<usize> {
        let id = self.id()?;
        let node = match self.ids.get(id) {
            Some(node) => *node,
            None => {
                let order = self.next_order();
                self.flow.nodes.push(Node {
                    text: id.to_owned(),
                    shape: Shape::Box,
                    group: None,
                    order,
                });
                self.ids.insert(id.to_owned(), self.flow.nodes.len() - 1);
                self.flow.nodes.len() - 1
            }
        };
        if self.flow.nodes[node].group.is_none() {
            self.flow.nodes[node].group = self.open.last().copied();
        }
        if self.eat("@{") {
            self.attributes(node)?;
        } else if let Some((shape, text)) = self.shape()? {
            self.flow.nodes[node].shape = shape;
            self.flow.nodes[node].text = text;
        }
        if self.eat(":::") {
            self.eat_while(|c| c.is_alphanumeric() || c == '_' || c == '-');
        }
        Some(node)
    }

    /// Дефис и точка входят в имя только между буквами: дальше может быть связь.
    fn id(&mut self) -> Option<&'a str> {
        let mut end = 0;
        let mut chars = self.rest.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let inner = matches!(c, '-' | '.')
                && at > 0
                && chars.peek().is_some_and(|(_, next)| next.is_alphanumeric());
            if !(c.is_alphanumeric() || c == '_' || inner) {
                break;
            }
            end = at + c.len_utf8();
        }
        let (id, rest) = self.rest.split_at(end);
        self.rest = rest;
        (!id.is_empty()).then_some(id)
    }

    fn shape(&mut self) -> Option<Option<(Shape, String)>> {
        const UP: Option<char> = Some('╱');
        const DOWN: Option<char> = Some('╲');
        // Длинные скобки раньше коротких.
        const SHAPES: &[(&str, &str, Shape)] = &[
            ("(((", ")))", Shape::DoubleCircle),
            ("((", "))", Shape::Circle),
            ("([", "])", Shape::Stadium),
            ("(", ")", Shape::Round),
            ("[[", "]]", Shape::Subroutine),
            ("[(", ")]", Shape::Cylinder),
            ("[/", "/]", Shape::Slanted([UP, None, None, UP])),
            ("[/", "\\]", Shape::Slanted([UP, DOWN, None, None])),
            ("[\\", "\\]", Shape::Slanted([None, DOWN, DOWN, None])),
            ("[\\", "/]", Shape::Slanted([None, None, DOWN, UP])),
            ("[", "]", Shape::Box),
            ("{{", "}}", Shape::Hexagon),
            ("{", "}", Shape::Diamond),
            (">", "]", Shape::Flag),
        ];
        let mut opened = false;
        for (open, close, shape) in SHAPES {
            let Some(inner) = self.rest.strip_prefix(open) else {
                continue;
            };
            opened = true;
            let quoted = inner.trim_start().strip_prefix('"');
            let (text, rest) = match quoted {
                Some(text) => {
                    let (text, rest) = text.split_once('"')?;
                    match rest.trim_start().strip_prefix(close) {
                        Some(rest) => (text, rest),
                        None => continue,
                    }
                }
                None => match inner.split_once(close) {
                    Some((text, rest)) if !text.contains('\n') => (text, rest),
                    _ => continue,
                },
            };
            self.rest = rest;
            return Some(Some((*shape, clean(text))));
        }
        (!opened).then_some(None)
    }

    /// `A@{ shape: cyl, label: "Текст" }`.
    fn attributes(&mut self, node: usize) -> Option<()> {
        let mut quoted = false;
        let end = self.rest.find(|c| {
            quoted ^= c == '"';
            c == '}' && !quoted
        })?;
        let (inner, rest) = self.rest.split_at(end);
        self.rest = &rest[1..];
        let mut quoted = false;
        let parts = inner.split(|c| {
            quoted ^= c == '"';
            (c == ',' || c == '\n') && !quoted
        });
        for part in parts {
            let Some((name, value)) = part.split_once(':') else {
                continue;
            };
            let value = value.trim();
            let node = &mut self.flow.nodes[node];
            match name.trim() {
                "label" => node.text = clean(value),
                "shape" => {
                    node.shape = match value.trim_matches('"') {
                        "rounded" | "event" => Shape::Round,
                        "stadium" | "pill" | "terminal" => Shape::Stadium,
                        "subproc" | "subprocess" | "subroutine" | "fr-rect" => Shape::Subroutine,
                        "cyl" | "cylinder" | "database" | "db" => Shape::Cylinder,
                        "circle" | "circ" => Shape::Circle,
                        "dbl-circ" | "double-circle" => Shape::DoubleCircle,
                        "diam" | "diamond" | "decision" | "question" => Shape::Diamond,
                        "hex" | "hexagon" | "prepare" => Shape::Hexagon,
                        _ => Shape::Box,
                    }
                }
                _ => {}
            }
        }
        Some(())
    }

    fn link(&mut self) -> Option<(Head, Head, Stroke, String)> {
        // Имя связи: `A e1@--> B`.
        if let Some((name, rest)) = self.rest.split_once('@')
            && !name.is_empty()
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        {
            self.rest = rest;
        }
        if self.rest.starts_with("~~~") {
            self.eat_while(|c| c == '~');
            return Some((Head::None, Head::None, Stroke::Hidden, String::new()));
        }
        let open = self.link_start()?;
        let mut label = String::new();
        let head = match self.link_end(&open, true) {
            Some(head) => head,
            None => {
                // `-- текст -->`: подпись до закрывающей линии.
                let text = self.rest;
                let mut quoted = false;
                loop {
                    let c = self.rest.chars().next().filter(|c| *c != '\n')?;
                    quoted ^= c == '"';
                    let end = text.len() - self.rest.len();
                    if !quoted
                        && c == open.line
                        && let Some(head) = self.link_end(&open, false)
                    {
                        label = clean(&text[..end]);
                        break head;
                    }
                    self.rest = &self.rest[c.len_utf8()..];
                }
            }
        };
        self.spaces();
        if self.eat("|") {
            let (text, rest) = match self.rest.trim_start().strip_prefix('"') {
                Some(quoted) => {
                    let (text, rest) = quoted.split_once('"')?;
                    (text, rest.trim_start().strip_prefix('|')?)
                }
                None => self.rest.split_once('|')?,
            };
            label = clean(text);
            self.rest = rest;
        }
        Some((open.tail, head, open.stroke, label))
    }

    fn link_start(&mut self) -> Option<Open> {
        let line = self.rest.trim_start_matches(['<', 'x', 'o']);
        let tail = match &self.rest[..self.rest.len() - line.len()] {
            "" => Head::None,
            "<" => Head::Arrow,
            "x" => Head::Cross,
            "o" => Head::Circle,
            _ => return None,
        };
        let (start, stroke, close) = [
            ("--", Stroke::Light, '-'),
            ("==", Stroke::Heavy, '='),
            ("-.", Stroke::Dotted, '.'),
        ]
        .into_iter()
        .find(|(start, ..)| line.starts_with(start))?;
        self.rest = &line[start.len()..];
        Some(Open {
            tail,
            stroke,
            line: close,
        })
    }

    /// Конец связи. `joined`: сразу после начала, без подписи.
    fn link_end(&mut self, open: &Open, joined: bool) -> Option<Head> {
        let before = self.rest;
        let run = self.eat_while(|c| c == open.line);
        let solid = if open.stroke == Stroke::Dotted {
            // `-.-`, `-..->`, а после подписи `.-` и `.->`.
            (joined || run > 0) && self.eat("-")
        } else {
            run >= 2 || joined
        };
        if solid {
            let head = [(">", Head::Arrow), ("x", Head::Cross), ("o", Head::Circle)]
                .into_iter()
                .find(|(sign, _)| self.eat(sign));
            if let Some((_, head)) = head {
                return Some(head);
            }
            // Линия без наконечника длиннее той, что открывает подпись.
            let least = if joined { 1 } else { 3 };
            if open.stroke == Stroke::Dotted || run >= least {
                return Some(Head::None);
            }
        }
        self.rest = before;
        None
    }

    /// Имена групп в связях разрешаются в конце: группа может быть описана позже.
    fn finish(mut self) -> Option<Flow> {
        if !self.open.is_empty() {
            return None;
        }
        let mut groups: HashMap<usize, usize> = HashMap::new();
        for (id, group) in &self.group_ids {
            if let Some(node) = self.ids.get(id) {
                groups.insert(*node, *group);
            }
        }
        // Узлы, которые оказались группами, убираются, остальные сдвигаются.
        let mut places = Vec::new();
        let mut kept = 0;
        for node in 0..self.flow.nodes.len() {
            match groups.get(&node) {
                Some(group) => places.push(End::Group(*group)),
                None => {
                    places.push(End::Node(kept));
                    kept += 1;
                }
            }
        }
        let mut number = 0;
        self.flow.nodes.retain(|_| {
            number += 1;
            !groups.contains_key(&(number - 1))
        });
        for edge in &mut self.flow.edges {
            for end in [&mut edge.from, &mut edge.to] {
                if let End::Node(node) = *end {
                    *end = places[node];
                }
            }
        }
        // Связь группы с её же содержимым нарисовать негде.
        let flow = self.flow;
        let nested = |e: &Edge| flow.is_inside(e.from, e.to) || flow.is_inside(e.to, e.from);
        if flow.nodes.is_empty() || flow.edges.iter().any(nested) {
            return None;
        }
        Some(flow)
    }
}

impl Flow {
    pub fn parent(&self, end: End) -> Option<usize> {
        match end {
            End::Node(node) => self.nodes[node].group,
            End::Group(group) => self.groups[group].parent,
        }
    }

    /// Находится ли `end` внутри группы `outer` или совпадает с ней.
    fn is_inside(&self, end: End, outer: End) -> bool {
        matches!(outer, End::Group(_))
            && std::iter::successors(Some(end), |e| self.parent(*e).map(End::Group))
                .any(|e| e == outer)
    }

    /// Что стоит на месте `end` прямо внутри группы `group`.
    pub fn lift(&self, end: End, group: Option<usize>) -> Option<End> {
        std::iter::successors(Some(end), |e| self.parent(*e).map(End::Group))
            .find(|e| self.parent(*e) == group)
    }
}

/// Текст подписи: без кавычек и разметки, `<br>` становится переводом строки.
fn clean(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    let markdown = text.strip_prefix('`').and_then(|t| t.strip_suffix('`'));
    let text = match markdown {
        Some(text) => text.replace("**", ""),
        None => text.to_owned(),
    };
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && rest[1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic())
            && let Some(end) = rest.find('>')
        {
            if rest[1..].to_lowercase().starts_with("br") {
                out.push('\n');
            }
            rest = &rest[end + 1..];
            continue;
        }
        if rest.starts_with("\\n") {
            out.push('\n');
            rest = &rest[2..];
            continue;
        }
        if matches!(c, '#' | '&')
            && let Some(end) = rest.find(';').filter(|end| *end <= 8)
            && let Some(sign) = entity(rest[1..end].trim_start_matches('#'))
        {
            out.push(sign);
            rest = &rest[end + 1..];
            continue;
        }
        out.push(if c == '\t' { ' ' } else { c });
        rest = &rest[c.len_utf8()..];
    }
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    lines.join("\n").trim().to_owned()
}

fn entity(name: &str) -> Option<char> {
    match name {
        "quot" => Some('"'),
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "nbsp" => Some(' '),
        "apos" => Some('\''),
        _ => name.parse().ok().and_then(char::from_u32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges(text: &str) -> Vec<(String, String, Head, Head, Stroke, String)> {
        let flow = parse(&format!("graph LR\n{text}")).unwrap_or_else(|| panic!("{text}"));
        let name = |end: End| match end {
            End::Node(n) => flow.nodes[n].text.clone(),
            End::Group(g) => format!("group {}", flow.groups[g].title),
        };
        flow.edges
            .iter()
            .map(|e| {
                let label = e.label.clone();
                (name(e.from), name(e.to), e.tail, e.head, e.stroke, label)
            })
            .collect()
    }

    #[test]
    fn links_of_all_kinds() {
        use Head::{Arrow, Circle, Cross, None};
        use Stroke::{Dotted, Heavy, Hidden, Light};
        let cases = [
            ("A-->B", None, Arrow, Light, ""),
            ("A --- B", None, None, Light, ""),
            ("A ----> B", None, Arrow, Light, ""),
            ("A <--> B", Arrow, Arrow, Light, ""),
            ("A o--o B", Circle, Circle, Light, ""),
            ("A x--x B", Cross, Cross, Light, ""),
            ("A -.-> B", None, Arrow, Dotted, ""),
            ("A -.- B", None, None, Dotted, ""),
            ("A ==> B", None, Arrow, Heavy, ""),
            ("A === B", None, None, Heavy, ""),
            ("A ~~~ B", None, None, Hidden, ""),
            ("A -->|да| B", None, Arrow, Light, "да"),
            ("A -->|\"a | b\"| B", None, Arrow, Light, "a | b"),
            ("A -- да, нет --> B", None, Arrow, Light, "да, нет"),
            ("A -- да --- B", None, None, Light, "да"),
            ("A -- из-за --> B", None, Arrow, Light, "из-за"),
            ("A -. да .-> B", None, Arrow, Dotted, "да"),
            ("A == да ==> B", None, Arrow, Heavy, "да"),
            ("A <-- да --> B", Arrow, Arrow, Light, "да"),
            ("A e1@--> B", None, Arrow, Light, ""),
        ];
        for (text, tail, head, stroke, label) in cases {
            let want = ("A".into(), "B".into(), tail, head, stroke, label.into());
            assert_eq!(edges(text), [want], "{text}");
        }
    }

    #[test]
    fn chains_groups_and_names() {
        let ends = |text: &str| -> Vec<(String, String)> {
            edges(text).into_iter().map(|e| (e.0, e.1)).collect()
        };
        let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(
            ends("A & B --> C --> D"),
            [pair("A", "C"), pair("B", "C"), pair("C", "D")]
        );
        assert_eq!(
            ends("a-1 --> b.2; b.2-->c"),
            [pair("a-1", "b.2"), pair("b.2", "c")]
        );
        assert_eq!(
            ends("A --> G\nsubgraph G [Группа]\nB\nend"),
            [pair("A", "group Группа")]
        );
        assert_eq!(
            ends("A[\"x; y\"] --> B:::big %% что-то"),
            [pair("x; y", "B")]
        );
    }

    #[test]
    fn shapes_and_texts() {
        let cases = [
            ("A[текст]", Shape::Box, "текст"),
            ("A(\"a (b)\")", Shape::Round, "a (b)"),
            ("A([x])", Shape::Stadium, "x"),
            ("A[[x]]", Shape::Subroutine, "x"),
            ("A[(\"База\")]", Shape::Cylinder, "База"),
            ("A((x))", Shape::Circle, "x"),
            ("A(((x)))", Shape::DoubleCircle, "x"),
            ("A{x?}", Shape::Diamond, "x?"),
            ("A{{x}}", Shape::Hexagon, "x"),
            ("A>x]", Shape::Flag, "x"),
            ("A@{ shape: cyl, label: \"a, b\" }", Shape::Cylinder, "a, b"),
            (
                "A[a<br/>b<b>c</b> #35;1 PKCS#11]",
                Shape::Box,
                "a\nbc #1 PKCS#11",
            ),
            ("A[\"`**x** y`\"]", Shape::Box, "x y"),
        ];
        for (text, shape, label) in cases {
            let flow = parse(&format!("graph TD\n{text}")).unwrap_or_else(|| panic!("{text}"));
            assert_eq!(flow.nodes[0].shape, shape, "{text}");
            assert_eq!(flow.nodes[0].text, label, "{text}");
        }
    }

    #[test]
    fn unknown_text_is_not_guessed() {
        for text in [
            "",
            "sequenceDiagram\nA->>B: x",
            "graph LR",
            "graph XX\nA",
            "graph LR\nA -->",
            "graph LR\nA[x",
            "graph LR\nA B",
            "graph LR\nA -- x\nB",
            "graph LR\nsubgraph G\nA",
            "graph LR\nA\nend",
            "graph LR\nsubgraph G\nA --> G\nend",
        ] {
            assert!(parse(text).is_none(), "{text}");
        }
    }
}
