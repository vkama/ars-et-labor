//! PDF vetorial, com texto pesquisável, e SVG. O DXF fica em `dxf`.

use crate::sheet::{Align, FONT, HEIGHT, Item, P, Shape, Sheet, Tone, WIDTH, arc, text_width};
use anyhow::{Context as _, Result, anyhow};
use krilla::{
    Document,
    color::rgb,
    geom::{PathBuilder, Point, Transform},
    metadata::Metadata,
    num::NormalizedF32,
    page::PageSettings,
    paint::{Fill, Stroke, StrokeDash},
    text::{Font, TextDirection},
};
use std::fmt::Write as _;

/// Pontos por milímetro.
const POINTS: f32 = 72. / 25.4;

fn color(tone: Tone) -> [u8; 3] {
    match tone {
        Tone::Ink => [0x11, 0x18, 0x16],
        Tone::Soft => [0x55, 0x60, 0x5c],
        Tone::Good => [0x0c, 0x7a, 0x69],
        Tone::Bad => [0xb4, 0x23, 0x18],
    }
}

fn start(at: P, size: f32, align: Align, text: &str) -> P {
    let shift = match align {
        Align::Left => 0.,
        Align::Center => 0.5,
        Align::Right => 1.,
    };
    P(at.0 - shift * text_width(text, size), at.1)
}

pub fn pdf(sheets: &[Sheet], title: &str) -> Result<Vec<u8>> {
    let font = Font::new(FONT.to_vec().into(), 0).context("fonte embutida")?;
    let mut document = Document::new();
    document.set_metadata(Metadata::new().title(title.to_owned()).creator("Ars et Labor".into()).language("pt-BR".into()));
    for sheet in sheets {
        let settings = PageSettings::from_wh(WIDTH * POINTS, HEIGHT * POINTS).context("tamanho da folha")?;
        let mut page = document.start_page_with(settings);
        let mut surface = page.surface();
        surface.push_transform(&Transform::from_scale(POINTS, POINTS));
        for Item { shape, tone, .. } in &sheet.items {
            let [r, g, b] = color(*tone);
            let paint = rgb::Color::new(r, g, b);
            let fill = Fill { paint: paint.into(), opacity: NormalizedF32::ONE, rule: Default::default() };
            let path = |points: &[P], close: bool| {
                let mut path = PathBuilder::new();
                for (i, point) in points.iter().enumerate() {
                    match i {
                        0 => path.move_to(point.0, point.1),
                        _ => path.line_to(point.0, point.1),
                    }
                }
                if close {
                    path.close();
                }
                path.finish()
            };
            match shape {
                Shape::Line { points, width, dashed } => {
                    surface.set_fill(None);
                    surface.set_stroke(Some(Stroke {
                        paint: paint.into(),
                        width: *width,
                        dash: dashed.then(|| StrokeDash { array: vec![1.2, 0.8], offset: 0. }),
                        ..Stroke::default()
                    }));
                    let closed = points.len() > 2 && points.first() == points.last();
                    if let Some(path) = path(points, closed) {
                        surface.draw_path(&path);
                    }
                }
                Shape::Arc { center, radius, from, to, width } => {
                    surface.set_fill(None);
                    surface.set_stroke(Some(Stroke { paint: paint.into(), width: *width, ..Stroke::default() }));
                    if let Some(path) = path(&arc(*center, *radius, *from, *to), to - from >= 360.) {
                        surface.draw_path(&path);
                    }
                }
                Shape::Fill(points) => {
                    surface.set_stroke(None);
                    surface.set_fill(Some(fill));
                    if let Some(path) = path(points, true) {
                        surface.draw_path(&path);
                    }
                }
                Shape::Text { at, size, align, text } => {
                    surface.set_stroke(None);
                    surface.set_fill(Some(fill));
                    let P(x, y) = start(*at, *size, *align, text);
                    surface.draw_text(Point::from_xy(x, y), font.clone(), *size, text, false, TextDirection::Auto);
                }
            }
        }
        surface.pop();
        surface.finish();
        page.finish();
    }
    document.finish().map_err(|error| anyhow!("não consegui gerar o PDF: {error:?}"))
}

pub fn svg(sheet: &Sheet) -> String {
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}mm\" height=\"{HEIGHT}mm\" viewBox=\"0 0 {WIDTH} {HEIGHT}\" font-family=\"Inter\"><rect width=\"100%\" height=\"100%\" fill=\"#fff\"/>"
    );
    for Item { shape, tone, .. } in &sheet.items {
        let [r, g, b] = color(*tone);
        let paint = format!("#{r:02x}{g:02x}{b:02x}");
        let list = |points: &[P]| points.iter().map(|p| format!("{},{}", p.0, p.1)).collect::<Vec<_>>().join(" ");
        let _ = match shape {
            Shape::Line { points, width, dashed } => {
                let dash = if *dashed { " stroke-dasharray=\"1.2 0.8\"" } else { "" };
                write!(out, "<polyline points=\"{}\" fill=\"none\" stroke=\"{paint}\" stroke-width=\"{width}\"{dash}/>", list(points))
            }
            Shape::Arc { center, radius, from, to, width } => {
                let points = list(&arc(*center, *radius, *from, *to));
                write!(out, "<polyline points=\"{points}\" fill=\"none\" stroke=\"{paint}\" stroke-width=\"{width}\"/>")
            }
            Shape::Fill(points) => write!(out, "<polygon points=\"{}\" fill=\"{paint}\"/>", list(points)),
            Shape::Text { at, size, align, text } => {
                let P(x, y) = start(*at, *size, *align, text);
                let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                write!(out, "<text x=\"{x}\" y=\"{y}\" font-size=\"{size}\" fill=\"{paint}\">{text}</text>")
            }
        };
    }
    out + "</svg>"
}
