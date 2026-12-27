//! Uma folha em milímetros, com o y para baixo. A tela, o PDF e o SVG desenham os mesmos itens.

use crate::netlist::{Groups, Netlist};
use std::{collections::BTreeMap, sync::LazyLock};

pub const WIDTH: f32 = 297.;
pub const HEIGHT: f32 = 210.;
pub const MARGIN: f32 = 7.;
/// Onde começa o carimbo.
pub const TITLE_TOP: f32 = 179.;

pub const FONT: &[u8] = include_bytes!("../assets/Inter-Regular.ttf");
static FACE: LazyLock<ttf_parser::Face<'static>> =
    LazyLock::new(|| ttf_parser::Face::parse(FONT, 0).expect("fonte embutida"));

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct P(pub f32, pub f32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    Ink,
    Soft,
    Good,
    Bad,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Component(String),
    /// Índice em `Netlist::nets`.
    Net(usize),
}

#[derive(Clone, Debug)]
pub enum Shape {
    Line { points: Vec<P>, width: f32, dashed: bool },
    Fill(Vec<P>),
    /// Em graus, no sentido horário a partir da direita.
    Arc { center: P, radius: f32, from: f32, to: f32, width: f32 },
    /// `at` é a linha de base.
    Text { at: P, size: f32, align: Align, text: String },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub shape: Shape,
    pub tone: Tone,
    pub part: Option<Part>,
    /// Índice em `Sheet::areas`, se for de um componente.
    pub area: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub min: P,
    pub max: P,
}

impl Rect {
    pub fn contains(&self, p: P) -> bool {
        p.0 >= self.min.0 && p.0 <= self.max.0 && p.1 >= self.min.1 && p.1 <= self.max.1
    }
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub title: String,
    pub items: Vec<Item>,
    /// Onde cada borne caiu. Os que começam com "@" ligam uma folha a outra.
    pub pins: Vec<(String, P)>,
    /// Área clicável de cada componente.
    pub areas: Vec<(String, Rect)>,
    dots: Vec<P>,
    area: Option<usize>,
    part: Option<Part>,
}

pub fn text_width(text: &str, size: f32) -> f32 {
    let advance = |c| {
        let glyph = FACE.glyph_index(c)?;
        FACE.glyph_hor_advance(glyph)
    };
    let units: u32 = text.chars().filter_map(advance).map(u32::from).sum();
    units as f32 * size / FACE.units_per_em() as f32
}

/// Quebra em linhas que cabem em `width`.
pub fn wrap(text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if text_width(&format!("{line} {word}"), size) <= width => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

impl Sheet {
    pub fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), ..Self::default() }
    }

    /// Tudo o que for desenhado em `draw` pertence ao componente.
    pub fn component(&mut self, tag: &str, area: Rect, draw: impl FnOnce(&mut Self)) {
        self.areas.push((tag.to_owned(), area));
        let outer = self.part.replace(Part::Component(tag.to_owned()));
        let outside = self.area.replace(self.areas.len() - 1);
        draw(self);
        self.area = outside;
        self.part = outer;
    }

    fn push(&mut self, shape: Shape, tone: Tone) {
        self.items.push(Item { shape, tone, part: self.part.clone(), area: self.area });
    }

    pub fn line(&mut self, width: f32, points: &[P]) {
        self.push(Shape::Line { points: points.to_vec(), width, dashed: false }, Tone::Ink);
    }

    pub fn soft_line(&mut self, width: f32, points: &[P]) {
        self.push(Shape::Line { points: points.to_vec(), width, dashed: false }, Tone::Soft);
    }

    pub fn dashed(&mut self, width: f32, points: &[P]) {
        self.push(Shape::Line { points: points.to_vec(), width, dashed: true }, Tone::Ink);
    }

    pub fn rect(&mut self, width: f32, min: P, max: P) {
        self.line(width, &[min, P(max.0, min.1), max, P(min.0, max.1), min]);
    }

    /// Arco em graus, no sentido horário a partir da direita.
    pub fn arc(&mut self, width: f32, center: P, radius: f32, from: f32, to: f32) {
        self.push(Shape::Arc { center, radius, from, to, width }, Tone::Ink);
    }

    pub fn circle(&mut self, width: f32, center: P, radius: f32) {
        self.arc(width, center, radius, 0., 360.);
    }

    pub fn fill(&mut self, points: Vec<P>, tone: Tone) {
        self.push(Shape::Fill(points), tone);
    }

    pub fn text(&mut self, at: P, size: f32, align: Align, tone: Tone, text: impl Into<String>) {
        self.push(Shape::Text { at, size, align, text: text.into() }, tone);
    }

    pub fn pin(&mut self, name: impl Into<String>, at: P) {
        self.pins.push((name.into(), at));
    }

    /// Condutor de uma ligação.
    pub fn wire(&mut self, netlist: &Netlist, net: &str, width: f32, points: &[P]) {
        self.on_net(netlist, net, |sheet| sheet.line(width, points));
    }

    /// Emenda. Sem ela, fios que se cruzam não se ligam.
    pub fn dot(&mut self, netlist: &Netlist, net: &str, at: P) {
        self.dots.push(at);
        self.on_net(netlist, net, |sheet| sheet.fill(arc(at, 0.75, 0., 360.), Tone::Ink));
    }

    fn on_net(&mut self, netlist: &Netlist, net: &str, draw: impl FnOnce(&mut Self)) {
        let index = netlist.nets.iter().position(|other| other.name == net);
        let outer = std::mem::replace(&mut self.part, index.map(Part::Net));
        draw(self);
        self.part = outer;
    }

    /// Seta para outra folha, que continua a mesma ligação.
    pub fn off_page(&mut self, name: &str, at: P, direction: P, label: &str) {
        self.pin(format!("@{name}"), at);
        let P(dx, dy) = direction;
        let tip = P(at.0 + dx * 3., at.1 + dy * 3.);
        self.line(0.3, &[P(at.0 + dy * 1.3, at.1 + dx * 1.3), tip, P(at.0 - dy * 1.3, at.1 - dx * 1.3), P(at.0 + dy * 1.3, at.1 + dx * 1.3)]);
        let (place, align) = match (dx < 0., dx > 0., dy < 0.) {
            (true, ..) => (P(tip.0 - 1.5, tip.1 + 0.8), Align::Right),
            (_, true, _) => (P(tip.0 + 1.5, tip.1 + 0.8), Align::Left),
            (.., true) => (P(tip.0, tip.1 - 1.5), Align::Center),
            _ => (P(tip.0, tip.1 + 3.2), Align::Center),
        };
        self.text(place, 2.2, align, Tone::Soft, label);
    }

    pub fn component_at(&self, p: P) -> Option<&str> {
        let hit = self.areas.iter().rev().find(|(_, area)| area.contains(p));
        hit.map(|(tag, _)| tag.as_str())
    }
}

pub fn arc(center: P, radius: f32, from: f32, to: f32) -> Vec<P> {
    let steps = ((to - from).abs() / 7.5).ceil().max(1.) as usize;
    (0..=steps)
        .map(|i| {
            let angle = (from + (to - from) * i as f32 / steps as f32).to_radians();
            P(center.0 + radius * angle.cos(), center.1 + radius * angle.sin())
        })
        .collect()
}

fn near(a: P, b: P) -> bool {
    (a.0 - b.0).hypot(a.1 - b.1) < 0.02
}

fn on_segment(p: P, a: P, b: P) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx.hypot(dy);
    if length < 1e-4 {
        return near(p, a);
    }
    let along = ((p.0 - a.0) * dx + (p.1 - a.1) * dy) / length;
    let away = ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / length;
    away < 0.02 && (-0.02..=length + 0.02).contains(&along)
}

/// Relê o desenho como um eletricista leria, só pela geometria, e compara com a lista de ligações.
/// Devolve as diferenças; vazio quer dizer que o desenho mostra exatamente o circuito.
pub fn compare(netlist: &Netlist, sheets: &[&Sheet]) -> Vec<String> {
    let mut wires: Vec<(usize, &[P])> = Vec::new();
    let mut points: Vec<(usize, &str, P)> = Vec::new();
    for (page, sheet) in sheets.iter().enumerate() {
        for item in &sheet.items {
            if let (Shape::Line { points, .. }, Some(Part::Net(_))) = (&item.shape, &item.part) {
                wires.push((page, points));
            }
        }
        points.extend(sheet.pins.iter().map(|(name, at)| (page, name.as_str(), *at)));
    }
    let mut groups = Groups::new(wires.len() + points.len());
    let ends = |wire: &[P]| [wire[0], wire[wire.len() - 1]];
    let touches = |p: P, wire: &[P]| wire.windows(2).any(|w| on_segment(p, w[0], w[1]));
    for (i, &(page, wire)) in wires.iter().enumerate() {
        for (j, &(other_page, other)) in wires.iter().enumerate().skip(i + 1) {
            let joined = ends(wire).iter().any(|&a| ends(other).iter().any(|&b| near(a, b)))
                || sheets[page].dots.iter().any(|&dot| touches(dot, wire) && touches(dot, other));
            if page == other_page && joined {
                groups.join(i, j);
            }
        }
    }
    let first = wires.len();
    for (i, &(page, name, at)) in points.iter().enumerate() {
        for (j, &(wire_page, wire)) in wires.iter().enumerate() {
            if page == wire_page && touches(at, wire) {
                groups.join(first + i, j);
            }
        }
        for (k, &(_, other, _)) in points.iter().enumerate().skip(i + 1) {
            if name.starts_with('@') && name == other {
                groups.join(first + i, first + k);
            }
        }
    }
    let mut drawn: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for (i, &(_, name, _)) in points.iter().enumerate() {
        if !name.starts_with('@') {
            drawn.entry(groups.find(first + i)).or_default().push(name);
        }
    }
    let sorted = |mut pins: Vec<&str>| {
        pins.sort_unstable();
        pins.dedup();
        pins.join(", ")
    };
    let drawn: Vec<String> = drawn.into_values().map(sorted).collect();
    let listed: Vec<String> = netlist
        .nets
        .iter()
        .map(|net| sorted(net.pins.iter().map(String::as_str).collect()))
        .collect();
    let missing = listed.iter().filter(|net| !drawn.contains(net));
    let extra = drawn.iter().filter(|net| !listed.contains(net));
    missing
        .map(|net| format!("não está no desenho: {net}"))
        .chain(extra.map(|net| format!("só está no desenho: {net}")))
        .collect()
}
