//! Раскладка блок-схемы по слоям.
//!
//! Каждая группа раскладывается отдельно и в своей внешней группе стоит как
//! один большой узел. Связь через рамку группы состоит из двух частей, которые
//! встречаются на рамке. Подписи занимают собственные слои между узлами,
//! поэтому ни с чем не пересекаются.
//!
//! Расстояния считаются вдоль направления схемы (`main`) и поперёк (`cross`):
//! так одна раскладка годится и для LR, и для TD.

use std::collections::{HashMap, HashSet};

use super::canvas::{Canvas, Stroke};
use super::flow::{Dir, Edge, End, Flow, Head, Shape};
use crate::layout;
use crate::style::Tone;

/// Предел для вершин одного уровня вместе с поворотами длинных связей.
const MAX_PLACES: usize = 1500;
const MAX_CELLS: usize = 1_000_000;
const SWEEPS: usize = 12;

const FRAME: Tone = Tone::Dim;
const LINE: Tone = Tone::Function;
const LABEL: Tone = Tone::String;

/// Точка, из которой выходят одинаковые связи одного узла.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    end: End,
    head: Head,
    /// Наконечник на другом конце.
    far: Head,
    stroke: Stroke,
    /// Номер связи, если она идёт отдельно от остальных.
    alone: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Low,
    High,
}

/// Связь между двумя местами одного уровня.
struct Link<'a> {
    from: usize,
    to: usize,
    edge: &'a Edge,
    keys: (Key, Key),
}

/// Связь, которая выходит из группы наружу.
type Outer = (Side, Key);

/// Готовая прямоугольная часть схемы и точки, где к ней подходят связи.
struct Block {
    canvas: Canvas,
    ports: [Vec<(Key, usize)>; 2],
}

enum Kind {
    Item(usize),
    Line,
    Label(Vec<String>),
    Port(Side, Key),
}

struct Place {
    kind: Kind,
    layer: usize,
    main: usize,
    cross: usize,
}

/// Часть связи между соседними слоями.
struct Segment {
    low: usize,
    high: usize,
    low_key: Option<Key>,
    high_key: Option<Key>,
    stroke: Stroke,
}

/// Линии из одной точки, которым нужен поворот.
#[derive(Clone)]
struct Net {
    from: usize,
    to: Vec<usize>,
    stroke: Stroke,
    segments: Vec<usize>,
    /// Половина обхода: номер обхода и первая ли это половина.
    detour: Option<(usize, bool)>,
}

/// Рисует схему не шире `width`.
pub fn draw(flow: &Flow, width: usize) -> Option<Canvas> {
    let keys = keys(flow);
    // Сначала как написано, потом с узкими подписями, потом в другую сторону.
    for (dir, limit) in [
        (flow.dir, 32),
        (flow.dir, 18),
        (flow.dir.turned(), 32),
        (flow.dir.turned(), 18),
        (flow.dir.turned(), 10),
        (flow.dir, 10),
    ] {
        let canvas = Layout {
            flow,
            keys: &keys,
            limit,
        }
        .level(None, dir, &[])?
        .canvas;
        if canvas.width <= width {
            return Some(canvas);
        }
    }
    None
}

/// Линии сливаются только с одной стороны, у начала или у конца. Иначе по
/// рисунку не понять, какие узлы связаны.
fn keys(flow: &Flow) -> Vec<(Key, Key)> {
    let mut counts: HashMap<Key, usize> = HashMap::new();
    let mut keys = Vec::new();
    for edge in &flow.edges {
        let key = |end, head, far| Key {
            end,
            head,
            far,
            stroke: edge.stroke,
            alone: None,
        };
        let pair = (
            key(edge.from, edge.tail, edge.head),
            key(edge.to, edge.head, edge.tail),
        );
        *counts.entry(pair.0).or_default() += 1;
        *counts.entry(pair.1).or_default() += 1;
        keys.push(pair);
    }
    for (number, (from, to)) in keys.iter_mut().enumerate() {
        let (a, b) = (counts[from], counts[to]);
        if a > 1 && b > 1 {
            let alone = if a < b { from } else { to };
            alone.alone = Some(number);
        }
    }
    keys
}

struct Layout<'a> {
    flow: &'a Flow,
    /// Точки начала и конца каждой связи.
    keys: &'a [(Key, Key)],
    /// Самая длинная строка подписи.
    limit: usize,
}

impl Layout<'_> {
    fn level(&self, group: Option<usize>, dir: Dir, outer: &[Outer]) -> Option<Block> {
        let items = self.items(group);
        let index: HashMap<End, usize> = items.iter().enumerate().map(|(i, e)| (*e, i)).collect();
        let find = |end: End| self.flow.lift(end, group).map(|end| index[&end]);
        let mut links = Vec::new();
        for (edge, keys) in self.flow.edges.iter().zip(self.keys) {
            if let (Some(a), Some(b)) = (find(edge.from), find(edge.to))
                && a != b
            {
                links.push(Link {
                    from: a,
                    to: b,
                    edge,
                    keys: *keys,
                });
            }
        }
        let ranks = ranks(items.len(), &links, dir.is_reversed());
        let mut level = Level::new(dir, &items, &ranks);
        level.add_labels(&links, &ranks, self.limit, outer);
        for (item, rank) in ranks.iter().enumerate() {
            level.add(Kind::Item(item), level.of_rank[*rank]);
        }
        for link in &links {
            level.add_link(link, &ranks, self.limit);
        }
        for (side, key) in outer {
            level.add_outer(*side, *key, find(key.end)?);
        }
        if level.places.len() > MAX_PLACES {
            return None;
        }
        // Размеры узлов зависят от числа связей с каждой стороны.
        for (number, item) in items.iter().enumerate() {
            let keys = level.keys(number);
            let block = match item {
                End::Node(node) => self.node(*node, dir, &keys),
                End::Group(inner) => {
                    let own = |key: &Key| key.end == *item;
                    let mut crossing = Vec::new();
                    for (side, keys) in [Side::Low, Side::High].into_iter().zip(&keys) {
                        crossing.extend(keys.iter().filter(|k| !own(k)).map(|k| (side, *k)));
                    }
                    // Своё направление у группы бывает, только если связи не
                    // проходят через её рамку. Так же делает и сам Mermaid.
                    let turned = self.flow.groups[*inner].dir;
                    let dir = turned.filter(|_| crossing.is_empty()).unwrap_or(dir);
                    self.level(Some(*inner), dir, &crossing)?
                }
            };
            level.set_block(number, block, &keys);
        }
        level.arrange();
        level.spread_ports();
        let position = level.position();
        let block = level.paint(&position)?;
        match group {
            Some(group) => framed(block, &self.flow.groups[group].title, dir, self.limit),
            None => Some(block),
        }
    }

    /// Узлы и группы прямо внутри `group` в порядке появления.
    fn items(&self, group: Option<usize>) -> Vec<End> {
        let flow = self.flow;
        let nodes = (0..flow.nodes.len()).map(|n| (flow.nodes[n].order, End::Node(n)));
        let groups = (0..flow.groups.len()).map(|g| (flow.groups[g].order, End::Group(g)));
        let mut items: Vec<_> = nodes
            .chain(groups)
            .filter(|(_, end)| flow.parent(*end) == group)
            .collect();
        items.sort_by_key(|(order, _)| *order);
        items.into_iter().map(|(_, end)| end).collect()
    }

    fn node(&self, number: usize, dir: Dir, keys: &[Vec<Key>; 2]) -> Block {
        let node = &self.flow.nodes[number];
        let mut lines = wrap(&node.text, self.limit);
        // Связь узла с самим собой пишется внутри него.
        let own = |e: &&Edge| e.from == End::Node(number) && e.to == e.from;
        for edge in self.flow.edges.iter().filter(own) {
            let label = edge.label.replace('\n', " ");
            lines.extend(wrap(&format!("↺ {label}"), self.limit));
        }
        let ports = keys[0].len().max(keys[1].len());
        let text = lines.iter().map(|l| layout::width(l, 1)).max().unwrap_or(0);
        let lid = usize::from(node.shape == Shape::Cylinder);
        let (width, height) = if dir.is_horizontal() {
            (text + 4, (lines.len() + lid).max(ports) + 2)
        } else {
            ((text + 4).max(2 * ports + 1), lines.len() + lid + 2)
        };
        let mut canvas = Canvas::new(width, height);
        canvas.frame(FRAME);
        let (right, bottom) = (width - 1, height - 1);
        let corners = match node.shape {
            Shape::Box | Shape::Subroutine => [None; 4],
            Shape::Round | Shape::Stadium | Shape::Cylinder | Shape::Circle => {
                ['╭', '╮', '╰', '╯'].map(Some)
            }
            Shape::DoubleCircle => ['╔', '╗', '╚', '╝'].map(Some),
            Shape::Diamond | Shape::Hexagon => ['╱', '╲', '╲', '╱'].map(Some),
            Shape::Flag => [Some('╲'), None, Some('╱'), None],
            Shape::Slanted(corners) => corners,
        };
        let places = [(0, 0), (right, 0), (0, bottom), (right, bottom)];
        for ((x, y), corner) in places.into_iter().zip(corners) {
            if let Some(corner) = corner {
                canvas.text(x, y, corner.encode_utf8(&mut [0; 4]), FRAME);
            }
        }
        match node.shape {
            Shape::Cylinder => canvas.horizontal(0, right, 1, Stroke::Light, FRAME),
            Shape::Subroutine | Shape::DoubleCircle => {
                for y in 1..bottom {
                    canvas.text(0, y, "║", FRAME);
                    canvas.text(right, y, "║", FRAME);
                }
            }
            _ => {}
        }
        let top = 1 + lid + (height - 2 - lid - lines.len()) / 2;
        for (row, line) in lines.iter().enumerate() {
            let x = (width - layout::width(line, 1)) / 2;
            canvas.text(x, top + row, line, Tone::Text);
        }
        Block {
            canvas,
            ports: Default::default(),
        }
    }
}

/// Номера слоёв узлов. Связи, замыкающие цикл, идут против направления схемы.
fn ranks(count: usize, links: &[Link], reversed: bool) -> Vec<usize> {
    fn visit(node: usize, links: &[Link], state: &mut [u8], forward: &mut Vec<(usize, usize)>) {
        state[node] = 1;
        for link in links.iter().filter(|l| l.from == node) {
            if state[link.to] == 1 {
                forward.push((link.to, node));
                continue;
            }
            forward.push((node, link.to));
            if state[link.to] == 0 {
                visit(link.to, links, state, forward);
            }
        }
        state[node] = 2;
    }
    let mut state = vec![0; count];
    let mut forward = Vec::new();
    // Начинать лучше с узлов, в которые ничего не входит.
    let entered: HashSet<usize> = links.iter().map(|l| l.to).collect();
    for first in [true, false] {
        for node in 0..count {
            if state[node] == 0 && !(first && entered.contains(&node)) {
                visit(node, links, &mut state, &mut forward);
            }
        }
    }
    let mut ranks = vec![0; count];
    let mut changed = true;
    while changed {
        changed = false;
        for &(a, b) in &forward {
            if ranks[b] <= ranks[a] {
                ranks[b] = ranks[a] + 1;
                changed = true;
            }
        }
    }
    // Начальный узел стоит рядом с тем, к чему ведёт.
    for node in 0..count {
        if forward.iter().all(|(_, b)| *b != node) {
            let next = forward.iter().filter(|(a, _)| *a == node);
            ranks[node] = next.map(|(_, b)| ranks[*b] - 1).min().unwrap_or(0);
        }
    }
    let last = ranks.iter().copied().max().unwrap_or(0);
    if reversed {
        for rank in &mut ranks {
            *rank = last - *rank;
        }
    }
    ranks
}

/// Один уровень вложенности во время раскладки.
struct Level {
    dir: Dir,
    items: Vec<End>,
    places: Vec<Place>,
    segments: Vec<Segment>,
    blocks: Vec<Block>,
    /// Места по слоям в порядке поперёк схемы.
    layers: Vec<Vec<usize>>,
    /// Номер слоя для каждого ранга.
    of_rank: Vec<usize>,
    /// Слой подписей после ранга, если он есть.
    label_layer: Vec<Option<usize>>,
    /// Для каждой связи с подписью: после какого ранга она стоит.
    label_gap: HashMap<*const Edge, usize>,
}

impl Level {
    fn new(dir: Dir, items: &[End], ranks: &[usize]) -> Self {
        let count = ranks.iter().max().map_or(0, |r| r + 1);
        Self {
            dir,
            items: items.to_vec(),
            places: Vec::new(),
            segments: Vec::new(),
            blocks: Vec::new(),
            layers: Vec::new(),
            of_rank: vec![0; count],
            label_layer: vec![None; count],
            label_gap: HashMap::new(),
        }
    }

    /// Выбирает места подписей и нумерует слои.
    fn add_labels(&mut self, links: &[Link], ranks: &[usize], limit: usize, outer: &[Outer]) {
        let mut labelled: Vec<_> = links.iter().filter(|l| !l.edge.label.is_empty()).collect();
        // Короткие связи выбирать не могут, длинные ставят подпись рядом с их.
        labelled.sort_by_key(|l| ranks[l.from].abs_diff(ranks[l.to]));
        let mut widths = vec![0; self.of_rank.len()];
        for link in labelled {
            let (from, to) = (ranks[link.from], ranks[link.to]);
            let gap = if from < to {
                (from..to).rev().max_by_key(|gap| widths[*gap])
            } else {
                (to..from).max_by_key(|gap| widths[*gap])
            };
            let gap = gap.expect("ends have different ranks");
            let width = wrap(&link.edge.label, limit)
                .iter()
                .map(|l| layout::width(l, 1))
                .max();
            widths[gap] = widths[gap].max(width.unwrap_or(0));
            self.label_gap.insert(std::ptr::from_ref(link.edge), gap);
        }
        let mut layer = usize::from(outer.iter().any(|(side, _)| *side == Side::Low));
        for (rank, width) in widths.iter().enumerate() {
            self.of_rank[rank] = layer;
            layer += 1;
            if *width > 0 {
                self.label_layer[rank] = Some(layer);
                layer += 1;
            }
        }
        layer += usize::from(outer.iter().any(|(side, _)| *side == Side::High));
        self.layers = vec![Vec::new(); layer];
    }

    fn add(&mut self, kind: Kind, layer: usize) -> usize {
        let (main, cross) = match &kind {
            Kind::Label(lines) => {
                let width = lines.iter().map(|l| layout::width(l, 1)).max().unwrap_or(0);
                if self.dir.is_horizontal() {
                    (width + 2, lines.len())
                } else {
                    (lines.len(), width)
                }
            }
            _ => (1, 1),
        };
        self.places.push(Place {
            kind,
            layer,
            main,
            cross,
        });
        self.layers[layer].push(self.places.len() - 1);
        self.places.len() - 1
    }

    /// Узлы добавляются первыми, поэтому номер узла равен номеру его места.
    fn add_link(&mut self, link: &Link, ranks: &[usize], limit: usize) {
        let edge = link.edge;
        let mut low = (link.from, link.keys.0);
        let mut high = (link.to, link.keys.1);
        if ranks[low.0] > ranks[high.0] {
            std::mem::swap(&mut low, &mut high);
        }
        let gap = self.label_gap.get(&std::ptr::from_ref(edge));
        let label = gap.map(|gap| {
            let layer = self.label_layer[*gap].expect("labels have a layer");
            (layer, wrap(&edge.label, limit))
        });
        self.connect(
            (low.0, Some(low.1)),
            (high.0, Some(high.1)),
            edge.stroke,
            label,
        );
    }

    fn add_outer(&mut self, side: Side, key: Key, item: usize) {
        let layer = match side {
            Side::Low => 0,
            Side::High => self.layers.len() - 1,
        };
        let port = self.add(Kind::Port(side, key), layer);
        let (port, item) = ((port, None), (item, Some(key)));
        match side {
            Side::Low => self.connect(port, item, key.stroke, None),
            Side::High => self.connect(item, port, key.stroke, None),
        }
    }

    /// Ведёт связь через все слои между её концами.
    fn connect(
        &mut self,
        low: (usize, Option<Key>),
        high: (usize, Option<Key>),
        stroke: Stroke,
        label: Option<(usize, Vec<String>)>,
    ) {
        let mut last = low;
        let mut label = label;
        for layer in self.places[low.0].layer + 1..self.places[high.0].layer {
            let kind = match label.take_if(|(at, _)| *at == layer) {
                Some((_, lines)) => Kind::Label(lines),
                None => Kind::Line,
            };
            let place = self.add(kind, layer);
            self.join(last, (place, None), stroke);
            last = (place, None);
        }
        self.join(last, high, stroke);
    }

    fn join(&mut self, low: (usize, Option<Key>), high: (usize, Option<Key>), stroke: Stroke) {
        self.segments.push(Segment {
            low: low.0,
            high: high.0,
            low_key: low.1,
            high_key: high.1,
            stroke,
        });
    }

    /// Точки узла: со стороны начала схемы и со стороны конца.
    fn keys(&self, item: usize) -> [Vec<Key>; 2] {
        let mut keys: [Vec<Key>; 2] = Default::default();
        for s in &self.segments {
            let ends = [(s.high, s.high_key), (s.low, s.low_key)];
            for (side, (place, key)) in ends.into_iter().enumerate() {
                if let Some(key) = key.filter(|k| place == item && !keys[side].contains(k)) {
                    keys[side].push(key);
                }
            }
        }
        keys
    }

    fn set_block(&mut self, item: usize, mut block: Block, keys: &[Vec<Key>; 2]) {
        let (width, height) = (block.canvas.width, block.canvas.height);
        let (main, cross) = if self.dir.is_horizontal() {
            (width, height)
        } else {
            (height, width)
        };
        (self.places[item].main, self.places[item].cross) = (main, cross);
        // Свободные точки: у узла все, у группы те, где связь ведёт к ней самой.
        for (ports, keys) in block.ports.iter_mut().zip(keys) {
            let mut free: Vec<Key> = keys.clone();
            free.retain(|key| ports.iter().all(|(known, _)| known != key));
            let count = free.len();
            let inner: Vec<usize> = ports.iter().map(|(_, port)| *port).collect();
            for (number, key) in free.into_iter().enumerate() {
                let wanted = 1 + (2 * number + 1) * cross.saturating_sub(2) / (2 * count);
                let busy = |at: usize| ports.iter().any(|(_, port)| *port == at);
                // Вплотную к чужой линии точка ставится, только если иначе никак.
                let close = |at: usize| inner.iter().any(|port| port.abs_diff(at) < 3);
                let nearest = (1..cross.max(2) - 1).filter(|at| !busy(*at));
                let at = nearest.min_by_key(|at| (close(*at), at.abs_diff(wanted)));
                let at = at.unwrap_or(0);
                ports.push((key, at));
            }
        }
        self.blocks.push(block);
    }

    /// Где поперёк места `place` подходит связь.
    fn port(&self, place: usize, side: Side, key: Option<Key>) -> usize {
        match (&self.places[place].kind, key) {
            (Kind::Item(item), Some(key)) => {
                let ports = &self.blocks[*item].ports[side as usize];
                let port = ports.iter().find(|(known, _)| *known == key);
                port.map_or(0, |(_, at)| *at)
            }
            (Kind::Label(_), _) => (self.places[place].cross - 1) / 2,
            _ => 0,
        }
    }

    fn ends(&self, s: &Segment) -> (usize, usize) {
        (
            self.port(s.low, Side::High, s.low_key),
            self.port(s.high, Side::Low, s.high_key),
        )
    }

    // --- Порядок внутри слоёв ---

    /// Переставляет места в слоях, чтобы связи пересекались реже.
    fn arrange(&mut self) {
        let mut best = (self.crossings(), self.layers.clone());
        for sweep in 0..SWEEPS {
            if best.0 == 0 {
                break;
            }
            let down = sweep % 2 == 0;
            let count = self.layers.len();
            for step in 1..count {
                let layer = if down { step } else { count - 1 - step };
                self.sort_layer(layer, down);
            }
            let crossings = self.crossings();
            if crossings < best.0 {
                best = (crossings, self.layers.clone());
            }
        }
        self.layers = best.1;
    }

    /// Порядковые места с долей внутри узла.
    fn order(&self) -> Vec<f64> {
        let mut order = vec![0.0; self.places.len()];
        for layer in &self.layers {
            for (number, place) in layer.iter().enumerate() {
                order[*place] = number as f64;
            }
        }
        order
    }

    fn share(&self, place: usize, port: usize) -> f64 {
        port as f64 / self.places[place].cross as f64
    }

    fn sort_layer(&mut self, layer: usize, down: bool) {
        let order = self.order();
        let mut sums: HashMap<usize, (f64, f64)> = HashMap::new();
        for s in &self.segments {
            let (low, high) = self.ends(s);
            let (place, other, port) = if down {
                (s.high, s.low, low)
            } else {
                (s.low, s.high, high)
            };
            if self.places[place].layer == layer {
                let sum = sums.entry(place).or_default();
                sum.0 += order[other] + self.share(other, port);
                sum.1 += 1.0;
            }
        }
        let mut places = std::mem::take(&mut self.layers[layer]);
        let key = |place: &usize| sums.get(place).map_or(order[*place], |(sum, n)| sum / n);
        places.sort_by(|a, b| key(a).total_cmp(&key(b)));
        self.layers[layer] = places;
    }

    fn crossings(&self) -> usize {
        let order = self.order();
        let mut gaps: Vec<Vec<(f64, f64)>> = vec![Vec::new(); self.layers.len()];
        for s in &self.segments {
            let (low, high) = self.ends(s);
            gaps[self.places[s.low].layer].push((
                order[s.low] + self.share(s.low, low),
                order[s.high] + self.share(s.high, high),
            ));
        }
        let crossed = |lines: &Vec<(f64, f64)>| {
            let mut count = 0;
            for (number, a) in lines.iter().enumerate() {
                let rest = &lines[number + 1..];
                count += rest
                    .iter()
                    .filter(|b| (a.0 - b.0) * (a.1 - b.1) < 0.0)
                    .count();
            }
            count
        };
        gaps.iter().map(crossed).sum()
    }

    /// Меняет местами точки узла, чтобы они шли в том же порядке, что и связи.
    fn spread_ports(&mut self) {
        let order = self.order();
        for item in 0..self.items.len() {
            if matches!(self.items[item], End::Group(_)) {
                continue;
            }
            for side in [Side::Low, Side::High] {
                let mut wanted: Vec<(Key, f64)> = Vec::new();
                for (key, _) in &self.blocks[item].ports[side as usize] {
                    let (mut sum, mut count) = (0.0, 0.0);
                    for s in &self.segments {
                        let (low, high) = self.ends(s);
                        let other = match side {
                            Side::Low if s.high == item && s.high_key == Some(*key) => (s.low, low),
                            Side::High if s.low == item && s.low_key == Some(*key) => {
                                (s.high, high)
                            }
                            _ => continue,
                        };
                        sum += order[other.0] + self.share(other.0, other.1);
                        count += 1.0;
                    }
                    wanted.push((*key, sum / f64::max(count, 1.0)));
                }
                wanted.sort_by(|a, b| a.1.total_cmp(&b.1));
                let ports = &mut self.blocks[item].ports[side as usize];
                let mut places: Vec<usize> = ports.iter().map(|(_, at)| *at).collect();
                places.sort_unstable();
                *ports = wanted.into_iter().map(|(key, _)| key).zip(places).collect();
            }
        }
    }

    // --- Положение поперёк схемы ---

    /// Сдвигает места так, чтобы связи были короче и прямее.
    fn position(&self) -> Vec<usize> {
        // Соседи каждого места: со стороны начала и со стороны конца.
        let mut near: [Vec<Vec<(usize, i64)>>; 2] = [
            vec![Vec::new(); self.places.len()],
            vec![Vec::new(); self.places.len()],
        ];
        for s in self.segments.iter() {
            let (low, high) = self.ends(s);
            let shift = low as i64 - high as i64;
            near[0][s.high].push((s.low, shift));
            near[1][s.low].push((s.high, -shift));
        }
        let mut at: Vec<i64> = vec![0; self.places.len()];
        for layer in &self.layers {
            let mut next = 0;
            for (number, place) in layer.iter().enumerate() {
                if number > 0 {
                    next += self.space(layer[number - 1], *place);
                }
                at[*place] = next;
                next += self.places[*place].cross as i64;
            }
        }
        let length = |at: &[i64]| -> i64 {
            let ends = near[0].iter().zip(at);
            ends.map(|(near, own)| bends(near, at, *own)).sum()
        };
        let mut best = (length(&at), at.clone());
        for sweep in 0..2 * SWEEPS {
            // Последние проходы учитывают обе стороны сразу.
            let sides: &[usize] = match sweep {
                s if s + 4 >= 2 * SWEEPS => &[0, 1],
                s if s % 2 == 0 => &[0],
                _ => &[1],
            };
            let count = self.layers.len();
            for step in 0..count {
                let layer = if sweep % 2 == 0 {
                    step
                } else {
                    count - 1 - step
                };
                self.settle(&self.layers[layer], sides, &near, &mut at);
            }
            let length = length(&at);
            if length < best.0 {
                best = (length, at.clone());
            }
        }
        let mut at = best.1;
        self.straighten(&near, &mut at);
        let least = at.iter().copied().min().unwrap_or(0);
        at.into_iter().map(|a| (a - least) as usize).collect()
    }

    /// Убирает изломы, для которых есть место: двигает линию целиком вместе с
    /// подписями на ней или один узел.
    fn straighten(&self, near: &[Vec<Vec<(usize, i64)>>; 2], at: &mut [i64]) {
        let mut slot = vec![(0, 0); self.places.len()];
        for (number, layer) in self.layers.iter().enumerate() {
            for (index, place) in layer.iter().enumerate() {
                slot[*place] = (number, index);
            }
        }
        let around = |place: usize| near[0][place].iter().chain(&near[1][place]);
        let is_item = |place: usize| matches!(self.places[place].kind, Kind::Item(_));
        for _ in 0..SWEEPS {
            let mut moved = false;
            for place in 0..self.places.len() {
                // Прямой участок, на котором стоит это место.
                let mut part = vec![place];
                let mut next = 0;
                while !is_item(place) && next < part.len() {
                    for (other, port) in around(part[next]) {
                        let straight = at[*other] + port == at[part[next]];
                        if straight && !is_item(*other) && !part.contains(other) {
                            part.push(*other);
                        }
                    }
                    next += 1;
                }
                let cost = |at: &[i64]| -> i64 {
                    part.iter().map(|p| bends(around(*p), at, at[*p])).sum()
                };
                let shifts: Vec<i64> = part
                    .iter()
                    .flat_map(|p| around(*p).map(|(other, port)| at[*other] + port - at[*p]))
                    .filter(|shift| *shift != 0)
                    .collect();
                let mut least = cost(at);
                for shift in shifts {
                    let fits = part.iter().all(|p| {
                        let (layer, index) = slot[*p];
                        let layer = &self.layers[layer];
                        let start = at[*p] + shift;
                        let before = index.checked_sub(1).map(|i| layer[i]);
                        let after = layer.get(index + 1);
                        before.is_none_or(|b| {
                            at[b] + self.places[b].cross as i64 + self.space(b, *p) <= start
                        }) && after.is_none_or(|a| {
                            start + self.places[*p].cross as i64 + self.space(*p, *a) <= at[*a]
                        })
                    });
                    if !fits {
                        continue;
                    }
                    part.iter().for_each(|p| at[*p] += shift);
                    let new = cost(at);
                    if new < least {
                        least = new;
                        moved = true;
                        break;
                    }
                    part.iter().for_each(|p| at[*p] -= shift);
                }
            }
            if !moved {
                break;
            }
        }
    }

    /// Свободное место между соседями в слое.
    fn space(&self, a: usize, b: usize) -> i64 {
        if self.dir.is_horizontal() {
            return 1;
        }
        let item = |p: usize| matches!(self.places[p].kind, Kind::Item(_));
        if item(a) && item(b) { 3 } else { 2 }
    }

    /// Ставит места слоя как можно ближе к соседям, не меняя их порядка.
    fn settle(
        &self,
        layer: &[usize],
        sides: &[usize],
        near: &[Vec<Vec<(usize, i64)>>; 2],
        at: &mut [i64],
    ) {
        // Отрезки мест, которые стоят вплотную: сумма желаемых мест, вес, число.
        let mut runs: Vec<(f64, f64, usize)> = Vec::new();
        let mut shifts = Vec::new();
        let mut shift = 0;
        for (number, &place) in layer.iter().enumerate() {
            if number > 0 {
                let last = layer[number - 1];
                shift += self.places[last].cross as i64 + self.space(last, place);
            }
            shifts.push(shift);
            let mut wanted: Vec<i64> = sides
                .iter()
                .flat_map(|side| &near[*side][place])
                .map(|(other, port)| at[*other] + port)
                .collect();
            wanted.sort_unstable();
            let (goal, weight) = match wanted.len() {
                0 => (at[place] as f64, 0.1),
                n => {
                    let middle = (wanted[(n - 1) / 2] + wanted[n / 2]) as f64 / 2.0;
                    let line = matches!(self.places[place].kind, Kind::Line);
                    (middle, n as f64 * if line { 4.0 } else { 1.0 })
                }
            };
            runs.push(((goal - shift as f64) * weight, weight, 1));
            while let [.., a, b] = runs[..]
                && a.0 / a.1 > b.0 / b.1
            {
                runs.truncate(runs.len() - 2);
                runs.push((a.0 + b.0, a.1 + b.1, a.2 + b.2));
            }
        }
        let goals = runs
            .iter()
            .flat_map(|(sum, weight, count)| std::iter::repeat_n((sum / weight).round(), *count));
        for ((place, shift), goal) in layer.iter().zip(shifts).zip(goals) {
            at[*place] = goal as i64 + shift;
        }
    }

    // --- Линии и рисование ---

    fn paint(&self, at: &[usize]) -> Option<Block> {
        let mut cross = 1;
        for (place, at) in self.places.iter().zip(at) {
            cross = cross.max(at + place.cross);
        }
        // Повороты между слоями: дорожка и линии на ней.
        let mut tracks = Vec::new();
        for layer in 0..self.layers.len() {
            tracks.push(self.route(layer, at, &mut cross));
        }
        // Начало каждого слоя вдоль схемы.
        let mut starts = Vec::new();
        let mut sizes = Vec::new();
        let mut main = 0;
        for (number, layer) in self.layers.iter().enumerate() {
            let size = layer
                .iter()
                .map(|p| self.places[*p].main)
                .max()
                .unwrap_or(1);
            starts.push(main);
            sizes.push(size);
            main += size;
            if number + 1 < self.layers.len() {
                main += self.gap(number, tracks[number].len());
            }
        }
        let horizontal = self.dir.is_horizontal();
        let (width, height) = if horizontal {
            (main, cross)
        } else {
            (cross, main)
        };
        if width.saturating_mul(height) > MAX_CELLS {
            return None;
        }
        let mut pen = Pen {
            canvas: Canvas::new(width, height),
            horizontal,
        };
        let mut ports: [Vec<(Key, usize)>; 2] = Default::default();
        // Границы каждого места вдоль схемы, концы включены.
        let mut spans = Vec::new();
        for (place, at) in self.places.iter().zip(at) {
            let (start, size) = (starts[place.layer], sizes[place.layer]);
            let main = start + (size - place.main) / 2;
            match &place.kind {
                Kind::Item(item) => {
                    let (x, y) = pen.place(main, *at);
                    pen.canvas.paste(&self.blocks[*item].canvas, x, y);
                }
                Kind::Label(lines) => {
                    let (x, y) = pen.place(main, *at);
                    let room = if horizontal { place.main } else { place.cross };
                    for (row, line) in lines.iter().enumerate() {
                        let left = (room - layout::width(line, 1)) / 2;
                        pen.canvas.text(x + left, y + row, line, LABEL);
                    }
                    if horizontal {
                        // Линия не касается подписи.
                        let y = y + (place.cross - 1) / 2;
                        pen.canvas.text(x, y, " ", LABEL);
                        pen.canvas.text(x + room - 1, y, " ", LABEL);
                    }
                }
                Kind::Line => {}
                Kind::Port(side, key) => ports[*side as usize].push((*key, *at)),
            }
            spans.push(match place.kind {
                Kind::Line => (start, start + size - 1),
                _ => (main, main + place.main - 1),
            });
        }
        self.paint_lines(&mut pen, at, &spans, &starts, &sizes, &tracks);
        Some(Block {
            canvas: pen.canvas,
            ports,
        })
    }

    fn paint_lines(
        &self,
        pen: &mut Pen,
        at: &[usize],
        spans: &[(usize, usize)],
        starts: &[usize],
        sizes: &[usize],
        tracks: &[Vec<Vec<Net>>],
    ) {
        // Повороты каждой части: дорожка и строка, на которую она переходит.
        let mut turns: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.segments.len()];
        for (layer, tracks) in tracks.iter().enumerate() {
            let first = starts[layer] + sizes[layer] + self.before(layer);
            for (number, nets) in tracks.iter().enumerate() {
                let track = first + number * self.pitch();
                for net in nets {
                    for (&segment, &to) in net.segments.iter().zip(&net.to) {
                        turns[segment].push((track, to));
                    }
                }
            }
        }
        for (s, mut turns) in self.segments.iter().zip(turns) {
            let (low, high) = self.ends(s);
            let (mut row, last) = (at[s.low] + low, at[s.high] + high);
            let mut main = spans[s.low].1;
            // Линия проходит под подписью и рамкой узла, но не под стрелкой.
            let tail = self.head(s.low, s.low_key);
            let head = self.head(s.high, s.high_key);
            if tail != Head::None {
                main += 1;
                pen.head(tail, main, row, Side::Low);
            }
            turns.sort_unstable();
            for (track, to) in turns {
                pen.along(main, track, row, s.stroke);
                pen.across(row, to, track, s.stroke);
                (main, row) = (track, to);
            }
            let (start, end) = spans[s.high];
            let shift = usize::from(head != Head::None);
            pen.along(main, start - shift, last, s.stroke);
            pen.head(head, start - shift, last, Side::High);
            if matches!(self.places[s.high].kind, Kind::Line) {
                pen.along(start, end, last, s.stroke);
            }
        }
    }

    /// Наконечник у места. Если связь ведёт внутрь группы, он нарисован там.
    fn head(&self, place: usize, key: Option<Key>) -> Head {
        match key {
            Some(key) if key.stroke != Stroke::Hidden && self.items[place] == key.end => key.head,
            _ => Head::None,
        }
    }

    /// Есть ли в слое узлы: рядом с ними нужно место для стрелок.
    fn has_items(&self, layer: usize) -> bool {
        let mut places = self.layers[layer].iter();
        places.any(|p| matches!(self.places[*p].kind, Kind::Item(_)))
    }

    /// Место между слоем и первой дорожкой.
    fn before(&self, layer: usize) -> usize {
        if self.has_items(layer) {
            self.pitch()
        } else {
            0
        }
    }

    fn pitch(&self) -> usize {
        if self.dir.is_horizontal() { 2 } else { 1 }
    }

    fn gap(&self, layer: usize, tracks: usize) -> usize {
        let lanes = match tracks {
            0 => 0,
            n => (n - 1) * self.pitch() + 1,
        };
        let after = match self.has_items(layer + 1) {
            true => self.pitch(),
            false => 0,
        };
        let gap = self.before(layer) + lanes + after;
        let port = |layer: usize| {
            let first = self.layers[layer].first();
            first.is_some_and(|p| matches!(self.places[*p].kind, Kind::Port(..)))
        };
        // У рамки группы стрелка помещается в самой точке выхода.
        if tracks == 0 && (port(layer) || port(layer + 1)) {
            return gap.saturating_sub(1);
        }
        gap.max(1)
    }

    /// Раскладывает повороты после слоя по дорожкам, чтобы разные линии не
    /// сливались. Возвращает линии по дорожкам.
    fn route(&self, layer: usize, at: &[usize], cross: &mut usize) -> Vec<Vec<Net>> {
        let mut nets: Vec<Net> = Vec::new();
        let mut owners: HashMap<(usize, usize, Stroke), usize> = HashMap::new();
        let mut rows = HashSet::new();
        for (number, s) in self.segments.iter().enumerate() {
            if self.places[s.low].layer != layer || s.stroke == Stroke::Hidden {
                continue;
            }
            let (low, high) = self.ends(s);
            let (from, to) = (at[s.low] + low, at[s.high] + high);
            rows.extend([from, to]);
            let net = *owners.entry((s.low, from, s.stroke)).or_insert_with(|| {
                nets.push(Net {
                    from,
                    to: Vec::new(),
                    stroke: s.stroke,
                    segments: Vec::new(),
                    detour: None,
                });
                nets.len() - 1
            });
            nets[net].to.push(to);
            nets[net].segments.push(number);
        }
        nets.retain(|n| n.to.iter().any(|to| *to != n.from));
        let mut tracks: Vec<Vec<Net>> = Vec::new();
        let mut detours = 0;
        while !nets.is_empty() {
            let mut ready: Vec<usize> = (0..nets.len())
                .filter(|n| !nets.iter().any(|other| other.precedes(&nets[*n])))
                .collect();
            if ready.is_empty() {
                // Линии ждут друг друга по кругу: одна из них идёт в обход.
                let chosen = (0..nets.len())
                    .filter(|n| nets[*n].detour.is_none())
                    .min_by_key(|n| nets[*n].to.len());
                let Some(chosen) = chosen else {
                    tracks.extend(nets.drain(..).map(|n| vec![n]));
                    break;
                };
                let net = nets.swap_remove(chosen);
                let free = (0..=*cross).filter(|row| !rows.contains(row));
                let row = free.min_by_key(|row| row.abs_diff(net.from));
                let row = row.unwrap_or(*cross + 1);
                *cross = (*cross).max(row + 1);
                rows.insert(row);
                nets.push(Net {
                    to: vec![row; net.to.len()],
                    detour: Some((detours, true)),
                    ..net.clone()
                });
                nets.push(Net {
                    from: row,
                    detour: Some((detours, false)),
                    ..net
                });
                detours += 1;
                continue;
            }
            // Раньше поворачивают те, кто так меньше пересекает остальных.
            ready.sort_by_key(|n| {
                let net = &nets[*n];
                let cost =
                    |other: &Net| net.crossed_by(other) as i64 - other.crossed_by(net) as i64;
                nets.iter().map(cost).sum::<i64>()
            });
            let mut track: Vec<usize> = Vec::new();
            for n in ready {
                if track.iter().all(|other| !nets[*other].touches(&nets[n])) {
                    track.push(n);
                }
            }
            tracks.push(track.iter().map(|n| nets[*n].clone()).collect());
            let mut number = 0;
            nets.retain(|_| {
                number += 1;
                !track.contains(&(number - 1))
            });
        }
        tracks
    }
}

impl Net {
    fn span(&self) -> (usize, usize) {
        let ends = self.to.iter().chain([&self.from]);
        let low = ends.clone().min().copied().unwrap_or(0);
        (low, ends.max().copied().unwrap_or(0))
    }

    /// Должна ли эта линия повернуть раньше: иначе они лягут на одну строку.
    fn precedes(&self, other: &Net) -> bool {
        match (self.detour, other.detour) {
            (Some(a), Some(b)) if a.0 == b.0 => a.1 && !b.1,
            _ => other.to.contains(&self.from) && !std::ptr::eq(self, other),
        }
    }

    /// Сколько пересечений добавит `other`, если повернёт позже.
    fn crossed_by(&self, other: &Net) -> usize {
        let inside = |net: &Net, row: usize| {
            let (low, high) = net.span();
            low < row && row < high
        };
        let own = self.to.iter().filter(|to| inside(other, **to)).count();
        usize::from(inside(self, other.from)) + own
    }

    fn touches(&self, other: &Net) -> bool {
        let (a, b) = (self.span(), other.span());
        let (start, end) = (a.0.max(b.0), a.1.min(b.1));
        // Две линии могут сойтись в общем конце.
        let meet = start == end
            && self.stroke == other.stroke
            && [self, other]
                .iter()
                .all(|n| n.to.iter().all(|to| *to == start));
        start <= end && !meet
    }
}

/// Рисует в направлениях схемы.
struct Pen {
    canvas: Canvas,
    horizontal: bool,
}

impl Pen {
    fn place(&self, main: usize, cross: usize) -> (usize, usize) {
        if self.horizontal {
            (main, cross)
        } else {
            (cross, main)
        }
    }

    fn along(&mut self, from: usize, to: usize, cross: usize, stroke: Stroke) {
        if self.horizontal {
            self.canvas.horizontal(from, to, cross, stroke, LINE);
        } else {
            self.canvas.vertical(cross, from, to, stroke, LINE);
        }
    }

    /// Поворот: линия поперёк схемы, на концах соединённая с остальными.
    fn across(&mut self, from: usize, to: usize, main: usize, stroke: Stroke) {
        if self.horizontal {
            self.canvas.vertical(main, from, to, stroke, LINE);
        } else {
            self.canvas.horizontal(from, to, main, stroke, LINE);
        }
        for cross in [from, to] {
            let (x, y) = self.place(main, cross);
            self.canvas.joint(x, y);
        }
    }

    fn head(&mut self, head: Head, main: usize, cross: usize, side: Side) {
        let sign = match (head, self.horizontal, side) {
            (Head::None, ..) => return,
            (Head::Circle, ..) => "○",
            (Head::Cross, ..) => "×",
            (Head::Arrow, true, Side::Low) => "◄",
            (Head::Arrow, true, Side::High) => "►",
            (Head::Arrow, false, Side::Low) => "▲",
            (Head::Arrow, false, Side::High) => "▼",
        };
        let (x, y) = self.place(main, cross);
        self.canvas.text(x, y, sign, LINE);
    }
}

/// Длина поворотов к соседям. Каждый поворот сам по себе хуже длинной линии.
fn bends<'a>(near: impl IntoIterator<Item = &'a (usize, i64)>, at: &[i64], own: i64) -> i64 {
    let shifts = near
        .into_iter()
        .map(|(other, port)| (at[*other] + port - own).abs());
    shifts.map(|shift| shift + 8 * i64::from(shift > 0)).sum()
}

/// Обводит группу рамкой с заголовком и доводит связи до рамки.
fn framed(block: Block, title: &str, dir: Dir, limit: usize) -> Option<Block> {
    let title = wrap(title, limit.max(24)).join(" ");
    let length = match layout::width(&title, 1) {
        0 => 0,
        n => n + 2,
    };
    let inner = &block.canvas;
    let mut width = (inner.width + 4).max(length + 4);
    let height = inner.height + 2;
    let horizontal = dir.is_horizontal();
    let left = (width - inner.width) / 2;
    // Заголовок не должен попасть на связь, которая проходит через рамку.
    let free = |ports: &[(Key, usize)], width: usize| {
        (2..(width + 1).saturating_sub(length + 1)).find(|x| {
            let busy = |port: usize| (*x..x + length).contains(&(left + port));
            horizontal || !ports.iter().any(|(_, port)| busy(*port))
        })
    };
    let [low, high] = &block.ports;
    let (x, y) = match (free(low, width), free(high, width)) {
        (Some(x), _) => (x, 0),
        (None, Some(x)) => (x, height - 1),
        _ => {
            let x = width - 1;
            width += length + 1;
            (x, 0)
        }
    };
    if width.saturating_mul(height) > MAX_CELLS {
        return None;
    }
    let mut pen = Pen {
        canvas: Canvas::new(width, height),
        horizontal,
    };
    pen.canvas.frame(FRAME);
    pen.canvas.paste(inner, left, 1);
    let (shift, start, size, last) = if horizontal {
        (1, left, inner.width, width - 1)
    } else {
        (left, 1, inner.height, height - 1)
    };
    let mut ports: [Vec<(Key, usize)>; 2] = Default::default();
    for (key, at) in low {
        pen.along(0, start, at + shift, key.stroke);
        ports[0].push((*key, at + shift));
    }
    for (key, at) in high {
        pen.along(start + size - 1, last, at + shift, key.stroke);
        ports[1].push((*key, at + shift));
    }
    if length > 0 {
        pen.canvas.text(x, y, &format!(" {title} "), Tone::Heading);
    }
    Some(Block {
        canvas: pen.canvas,
        ports,
    })
}

fn wrap(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        for row in layout::rows(line, Some(limit), 1) {
            out.push(line[row.byte_start..row.byte_end].trim().to_owned());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::flow;
    use super::*;

    /// Псевдослучайные числа: схемы в проверках всегда одни и те же.
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }
    }

    fn random_flow(seed: u64, group_ends: bool) -> String {
        let mut random = Random(seed);
        let nodes = 2 + random.below(9);
        let groups = random.below(4);
        let mut text = format!("graph {}\n", ["LR", "TD", "RL", "BT"][random.below(4)]);
        let mut open = 0;
        for group in 0..groups {
            text += &format!("subgraph g{group} [Группа {group}]\n");
            open += 1;
            text += &format!("n{}\n", random.below(nodes));
            text += &format!("n{}\n", random.below(nodes));
            while open > 0 && random.below(3) > 0 {
                text += "end\n";
                open -= 1;
            }
        }
        text += &"end\n".repeat(open);
        for _ in 0..1 + random.below(14) {
            let name = |random: &mut Random| match random.below(8) {
                0 if group_ends && groups > 0 => format!("g{}", random.below(groups)),
                _ => format!("n{}", random.below(nodes)),
            };
            let link = ["-->", "---", "<-->", "-.->", "==>"][random.below(5)];
            let label = ["", "", "|да|", "|длинная подпись|"][random.below(4)];
            let (a, b) = (name(&mut random), name(&mut random));
            text += &format!("{a} {link}{label} {b}\n");
        }
        text
    }

    struct Picture {
        cells: Vec<Vec<(char, Tone)>>,
        /// Рамки узлов: левый верхний и правый нижний углы.
        boxes: Vec<(usize, usize, usize, usize)>,
    }

    impl Picture {
        fn new(flow: &Flow, canvas: &Canvas) -> Self {
            let row = |line: Vec<(String, Tone)>| -> Vec<(char, Tone)> {
                let cells = line
                    .iter()
                    .flat_map(|(t, tone)| t.chars().map(|c| (c, *tone)));
                let mut row: Vec<_> = cells.collect();
                row.resize(canvas.width, (' ', Tone::Text));
                row
            };
            let cells: Vec<Vec<_>> = canvas.lines().into_iter().map(row).collect();
            let mut picture = Self {
                cells,
                boxes: Vec::new(),
            };
            for node in &flow.nodes {
                picture.boxes.push(picture.find_box(&node.text));
            }
            picture
        }

        fn find_box(&self, name: &str) -> (usize, usize, usize, usize) {
            let name: Vec<char> = name.chars().collect();
            for (y, row) in self.cells.iter().enumerate() {
                for x in 2..row.len() - name.len() {
                    let same = name
                        .iter()
                        .zip(&row[x..])
                        .all(|(a, (b, tone))| a == b && *tone == Tone::Text);
                    let edge = |c: char| "│├┤".contains(c);
                    if !same || row[x + name.len()].0 != ' ' {
                        continue;
                    }
                    let left = (0..x).rev().find(|x| edge(row[*x].0)).unwrap();
                    let right = (x..row.len()).find(|x| edge(row[*x].0)).unwrap();
                    let top = (0..y)
                        .rev()
                        .find(|y| self.cells[*y][left].0 == '┌')
                        .unwrap();
                    let last = self.cells.len();
                    let bottom = (y..last).find(|y| self.cells[*y][left].0 == '└').unwrap();
                    return (left, top, right, bottom);
                }
            }
            panic!("no box {name:?}");
        }

        fn node_at(&self, x: usize, y: usize) -> Option<usize> {
            let mut boxes = self.boxes.iter();
            boxes.position(|b| b.0 <= x && x <= b.2 && b.1 <= y && y <= b.3)
        }

        /// Узлы, до которых можно дойти по линиям, начиная с точки у рамки.
        fn walk(&self, start: (usize, usize), step: (isize, isize)) -> Vec<usize> {
            let mut nodes = Vec::new();
            let mut seen = HashSet::new();
            let mut queue = vec![(start, step)];
            while let Some(((x, y), (dx, dy))) = queue.pop() {
                if !seen.insert(((x, y), (dx, dy))) {
                    continue;
                }
                let next = (x.checked_add_signed(dx), y.checked_add_signed(dy));
                let (Some(x), Some(y)) = next else {
                    panic!("line leaves the picture at {start:?}");
                };
                let (c, tone) = self.cells[y][x];
                if let Some(node) = self.node_at(x, y) {
                    nodes.push(node);
                    continue;
                }
                let sides: &[(isize, isize)] = match c {
                    _ if tone != LINE => &[(dx, dy)],
                    '│' | '┃' | '┆' if dx != 0 => &[(dx, dy)],
                    '│' | '┃' | '┆' => &[(0, 1), (0, -1)],
                    '─' | '━' | '┄' => {
                        assert!(dx != 0, "line ends at {x} {y}");
                        &[(1, 0), (-1, 0)]
                    }
                    '┌' | '┏' => &[(1, 0), (0, 1)],
                    '┐' | '┓' => &[(-1, 0), (0, 1)],
                    '└' | '┗' => &[(1, 0), (0, -1)],
                    '┘' | '┛' => &[(-1, 0), (0, -1)],
                    '├' | '┣' => &[(1, 0), (0, 1), (0, -1)],
                    '┤' | '┫' => &[(-1, 0), (0, 1), (0, -1)],
                    '┬' | '┳' => &[(1, 0), (-1, 0), (0, 1)],
                    '┴' | '┻' => &[(1, 0), (-1, 0), (0, -1)],
                    '┼' | '╋' => &[(1, 0), (-1, 0), (0, 1), (0, -1)],
                    _ => &[(dx, dy)],
                };
                let straight = sides.len() < 3 && sides.contains(&(dx, dy));
                assert!(
                    straight || sides.contains(&(-dx, -dy)),
                    "broken line at {x} {y}: {c}"
                );
                for side in sides {
                    if *side != (-dx, -dy) {
                        queue.push(((x, y), *side));
                    }
                }
            }
            nodes.sort_unstable();
            nodes.dedup();
            nodes
        }

        /// Наборы узлов, соединённых одной линией.
        fn lines(&self) -> HashSet<Vec<usize>> {
            let mut out = HashSet::new();
            for (node, b) in self.boxes.iter().enumerate() {
                let sides = (b.1..=b.3)
                    .flat_map(|y| [((b.0, y), (-1, 0)), ((b.2, y), (1, 0))])
                    .chain((b.0..=b.2).flat_map(|x| [((x, b.1), (0, -1)), ((x, b.3), (0, 1))]));
                for ((x, y), (dx, dy)) in sides {
                    let next = (x.checked_add_signed(dx), y.checked_add_signed(dy));
                    let (Some(nx), Some(ny)) = next else { continue };
                    let near = self.cells.get(ny).and_then(|row| row.get(nx));
                    let arrow = near.is_some_and(|(c, _)| "◄►▲▼".contains(*c));
                    let port = match (dx, dy) {
                        (-1, _) => "┤",
                        (1, _) => "├",
                        (_, -1) => "┴",
                        _ => "┬",
                    };
                    if arrow || port.contains(self.cells[y][x].0) {
                        let mut nodes = self.walk((x, y), (dx, dy));
                        nodes.push(node);
                        nodes.sort_unstable();
                        nodes.dedup();
                        out.insert(nodes);
                    }
                }
            }
            out
        }
    }

    /// Какие узлы должны быть соединены одной линией.
    fn expected(flow: &Flow) -> HashSet<Vec<usize>> {
        let mut out: HashMap<Key, Vec<usize>> = HashMap::new();
        for (number, (edge, (from, to))) in flow.edges.iter().zip(keys(flow)).enumerate() {
            let (End::Node(a), End::Node(b)) = (edge.from, edge.to) else {
                panic!("only nodes here");
            };
            if a == b {
                continue;
            }
            let shared = |key: &Key| {
                keys(flow)
                    .iter()
                    .filter(|k| k.0 == *key || k.1 == *key)
                    .count()
            };
            let key = match (shared(&from), shared(&to)) {
                (1, 1) => Key {
                    alone: Some(number),
                    ..from
                },
                (1, _) => to,
                _ => from,
            };
            out.entry(key).or_default().extend([a, b]);
        }
        let sets = out.into_values().map(|mut nodes| {
            nodes.sort_unstable();
            nodes.dedup();
            nodes
        });
        sets.collect()
    }

    #[test]
    fn lines_connect_what_the_text_says() {
        for seed in 0..300 {
            let text = random_flow(seed, false);
            let Some(flow) = flow::parse(&text) else {
                continue;
            };
            let canvas = draw(&flow, 10_000).expect(&text);
            let shown: Vec<String> = canvas
                .lines()
                .iter()
                .map(|l| l.iter().map(|(t, _)| t.as_str()).collect())
                .collect();
            let shown = format!("seed {seed}\n{text}\n{}", shown.join("\n"));
            let result = std::panic::catch_unwind(|| Picture::new(&flow, &canvas).lines());
            let lines = result.unwrap_or_else(|_| panic!("{shown}"));
            // Пучок может выходить с двух сторон узла: часть линий идёт назад.
            for nodes in &lines {
                let whole = expected(&flow);
                let known = whole.iter().any(|w| nodes.iter().all(|n| w.contains(n)));
                assert!(known, "extra line {nodes:?}\n{shown}");
            }
            for edge in &flow.edges {
                let (End::Node(a), End::Node(b)) = (edge.from, edge.to) else {
                    unreachable!()
                };
                let drawn = a == b || lines.iter().any(|l| l.contains(&a) && l.contains(&b));
                assert!(drawn, "no line {a} {b}\n{shown}");
            }
        }
    }

    #[test]
    fn any_width_and_group_ends_are_safe() {
        for seed in 0..300 {
            let text = random_flow(seed, true);
            let Some(flow) = flow::parse(&text) else {
                continue;
            };
            for width in [10, 40, 90, 200] {
                if let Some(canvas) = draw(&flow, width) {
                    assert!(canvas.width <= width);
                }
            }
        }
    }

    #[test]
    fn damaged_text_is_safe() {
        let text = "flowchart LR\n subgraph PC[\"Кл\"]\n T[\"漢字\"] <-->|\"a\"| C{{x}}\n end\n\
                    C -. да .-> S[(\"Б<br>Д\")] & Z@{ shape: cyl, label: \"я\" }\n S ==> PC; Z --x Z";
        let whole: Vec<char> = text.chars().collect();
        assert!(flow::parse(text).and_then(|f| draw(&f, 200)).is_some());
        for at in 0..whole.len() {
            for insert in [
                "",
                "\"",
                "]",
                "\n",
                "end\n",
                "--",
                "|",
                "é\u{301}",
                "\t",
                "\u{7}",
            ] {
                for skip in [0, 1, whole.len()] {
                    let tail = whole.iter().skip(at + skip);
                    let head = whole[..at].iter().collect::<String>();
                    let text = head + insert + &tail.collect::<String>();
                    if let Some(flow) = flow::parse(&text) {
                        draw(&flow, 100);
                    }
                }
            }
        }
    }
}
