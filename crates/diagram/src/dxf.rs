//! DXF para CAD, no formato R12, que o AutoCAD e quase todo programa de desenho abrem.
//! Uma unidade vale 1 mm. As folhas ficam lado a lado, cada símbolo é um bloco, e os textos são
//! textos de verdade, fora dos blocos para poderem ser editados.

use crate::sheet::{Align, HEIGHT, Item, P, Part, Shape, Sheet, Tone, WIDTH};
use std::fmt::{Display, Write as _};

/// Espaço entre duas folhas.
const GAP: f32 = 30.;
/// O DXF mede a altura das maiúsculas; a folha, o corpo da fonte.
const CAPITALS: f32 = 0.727;

/// Nome e cor (7 é preto ou branco, conforme o fundo do CAD).
const LAYERS: [(&str, u8); 5] = [("FIOS", 7), ("SIMBOLOS", 7), ("TEXTOS", 7), ("FOLHA", 8), ("CONFERENCIA", 3)];

struct Out(String);

impl Out {
    fn put(&mut self, code: u16, value: impl Display) {
        let _ = write!(self.0, "{code:>3}\r\n{value}\r\n");
    }
    fn point(&mut self, code: u16, P(x, y): P) {
        self.put(code, format_args!("{x:.4}"));
        self.put(code + 10, format_args!("{y:.4}"));
        self.put(code + 20, "0.0");
    }
    fn start(&mut self, kind: &str, layer: &str) {
        self.put(0, kind);
        self.put(8, layer);
    }
    fn polyline(&mut self, layer: &str, points: &[P], width: f32, bulge: f32, dashed: bool) {
        let closed = points.len() > 2 && points.first() == points.last() || bulge != 0.;
        let points = if closed && bulge == 0. { &points[1..] } else { points };
        self.start("POLYLINE", layer);
        if dashed {
            self.put(6, "TRACEJADA");
        }
        self.put(66, 1);
        self.point(10, P(0., 0.));
        self.put(70, u8::from(closed));
        self.put(40, format_args!("{width:.3}"));
        self.put(41, format_args!("{width:.3}"));
        for point in points {
            self.start("VERTEX", layer);
            self.point(10, *point);
            if bulge != 0. {
                self.put(42, bulge);
            }
        }
        self.start("SEQEND", layer);
    }
}

/// O R12 é ASCII; o resto vai no código que o AutoCAD entende dentro de textos.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            ' '..='~' => out.push(c),
            c => {
                let _ = write!(out, "\\U+{:04X}", c as u32);
            }
        }
    }
    out
}

fn layer(item: &Item) -> &'static str {
    match (&item.shape, &item.part, item.tone) {
        (_, _, Tone::Good | Tone::Bad) => "CONFERENCIA",
        (Shape::Text { .. }, ..) => "TEXTOS",
        (_, Some(Part::Net(_)), _) => "FIOS",
        (_, Some(Part::Component(_)), _) => "SIMBOLOS",
        _ => "FOLHA",
    }
}

fn draw(out: &mut Out, item: &Item, place: &dyn Fn(P) -> P) {
    let layer = layer(item);
    match &item.shape {
        Shape::Line { points, width, dashed } => {
            let points: Vec<P> = points.iter().map(|p| place(*p)).collect();
            out.polyline(layer, &points, *width, 0., *dashed);
        }
        Shape::Arc { center, radius, from, to, .. } => {
            let full = to - from >= 360.;
            out.start(if full { "CIRCLE" } else { "ARC" }, layer);
            out.point(10, place(*center));
            out.put(40, radius);
            if !full {
                // O y do DXF aponta para cima, então o sentido se inverte.
                out.put(50, (-to).rem_euclid(360.));
                out.put(51, (-from).rem_euclid(360.));
            }
        }
        // Só as emendas são cheias: duas meias-voltas com a espessura do raio.
        Shape::Fill(points) => {
            let (min, max) = points.iter().fold((f32::MAX, f32::MIN), |(min, max), p| (min.min(p.0), max.max(p.0)));
            let radius = (max - min) / 2.;
            let P(x, y) = place(P((min + max) / 2., points[0].1));
            out.polyline(layer, &[P(x - radius / 2., y), P(x + radius / 2., y)], radius, 1., false);
        }
        Shape::Text { at, size, align, text } => {
            out.start("TEXT", layer);
            if item.tone == Tone::Soft {
                out.put(62, 8);
            }
            let at = place(*at);
            out.point(10, at);
            out.put(40, format_args!("{:.3}", size * CAPITALS));
            out.put(1, escape(text));
            out.put(7, "ARS");
            let align = match align {
                Align::Left => return,
                Align::Center => 1,
                Align::Right => 2,
            };
            out.put(72, align);
            out.point(11, at);
        }
    }
}

pub fn dxf(sheets: &[Sheet]) -> String {
    let mut out = Out(String::new());
    let end = P((WIDTH + GAP) * sheets.len() as f32 - GAP, HEIGHT);
    for (code, value) in [(0, "SECTION"), (2, "HEADER"), (9, "$ACADVER"), (1, "AC1009"), (9, "$EXTMIN")] {
        out.put(code, value);
    }
    out.point(10, P(0., 0.));
    out.put(9, "$EXTMAX");
    out.point(10, end);
    for (code, value) in [(0, "ENDSEC"), (0, "SECTION"), (2, "TABLES"), (0, "TABLE"), (2, "LTYPE"), (70, "2")] {
        out.put(code, value);
    }
    for (name, about, dashes) in [("CONTINUOUS", "Continua", &[][..]), ("TRACEJADA", "Tracejada", &[1.2, -0.8])] {
        out.put(0, "LTYPE");
        out.put(2, name);
        out.put(70, 0);
        out.put(3, about);
        out.put(72, 65);
        out.put(73, dashes.len());
        out.put(40, dashes.iter().map(|dash: &f32| dash.abs()).sum::<f32>());
        for dash in dashes {
            out.put(49, dash);
        }
    }
    for (code, value) in [(0, "ENDTAB"), (0, "TABLE"), (2, "LAYER"), (70, "5")] {
        out.put(code, value);
    }
    for (name, color) in LAYERS {
        out.put(0, "LAYER");
        out.put(2, name);
        out.put(70, 0);
        out.put(62, color);
        out.put(6, "CONTINUOUS");
    }
    for (code, value) in [(0, "ENDTAB"), (0, "TABLE"), (2, "STYLE"), (70, "1"), (0, "STYLE"), (2, "ARS"), (70, "0"), (40, "0.0"), (41, "1.0"), (50, "0.0"), (71, "0"), (42, "2.5"), (3, "arial.ttf"), (4, ""), (0, "ENDTAB"), (0, "ENDSEC"), (0, "SECTION"), (2, "BLOCKS")] {
        out.put(code, value);
    }

    let mut entities = Out(String::new());
    for (page, sheet) in sheets.iter().enumerate() {
        let shift = (WIDTH + GAP) * page as f32;
        let place = |p: P| P(p.0 + shift, HEIGHT - p.1);
        for (index, (tag, area)) in sheet.areas.iter().enumerate() {
            let origin = place(P(area.min.0, area.max.1));
            // Um símbolo é a sequência de itens da mesma área; a peça pode ter vários na folha.
            let mut parts = sheet.items.iter().filter(|item| item.area == Some(index) && !matches!(item.shape, Shape::Text { .. })).peekable();
            if parts.peek().is_none() {
                continue;
            }
            let name = format!("F{}_{}_{}", page + 1, tag.replace(|c: char| !c.is_ascii_alphanumeric(), "-"), index + 1);
            out.start("BLOCK", "0");
            out.put(2, &name);
            out.put(70, 0);
            out.point(10, P(0., 0.));
            out.put(3, &name);
            for item in parts {
                draw(&mut out, item, &|p| P(place(p).0 - origin.0, place(p).1 - origin.1));
            }
            out.start("ENDBLK", "0");
            entities.start("INSERT", "SIMBOLOS");
            entities.put(2, &name);
            entities.point(10, origin);
        }
        for item in &sheet.items {
            if item.area.is_none() || matches!(item.shape, Shape::Text { .. }) {
                draw(&mut entities, item, &place);
            }
        }
    }
    for (code, value) in [(0, "ENDSEC"), (0, "SECTION"), (2, "ENTITIES")] {
        out.put(code, value);
    }
    out.0 += &entities.0;
    out.put(0, "ENDSEC");
    out.put(0, "EOF");
    out.0
}
