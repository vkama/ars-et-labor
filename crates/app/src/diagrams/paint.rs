//! Desenha uma folha com a GPUI. Fios retos viram retângulos, que a placa desenha em lote;
//! curvas e diagonais viram caminhos.

use super::{View, solid::Solid};
use ars_diagram::{
    netlist::State,
    sheet::{Align, HEIGHT, P, Part, Shape, Sheet, Tone, WIDTH, arc, text_width},
};
use gpui_kit::*;
use std::sync::Arc;

pub struct Colors {
    paper: Hsla,
    ink: Hsla,
    soft: Hsla,
    good: Hsla,
    bad: Hsla,
    selected: Hsla,
    /// Condutores com potencial de fase.
    live: Hsla,
    neutral: Hsla,
}

impl Colors {
    /// Sempre as do papel branco, mesmo com o app no tema escuro.
    pub fn paper() -> Self {
        let color = |hex: u32| -> Hsla { rgb(hex).into() };
        Self {
            paper: color(0xffffff),
            ink: color(0x111816),
            soft: color(0x55605c),
            good: color(0x0c7a69),
            bad: color(0xb42318),
            selected: color(0x0c7a69),
            live: color(0xd9480f),
            neutral: color(0x1c7ed6),
        }
    }

    fn tone(&self, tone: Tone) -> Hsla {
        match tone {
            Tone::Ink => self.ink,
            Tone::Soft => self.soft,
            Tone::Good => self.good,
            Tone::Bad => self.bad,
        }
    }
}

pub enum Content {
    Sheet { sheet: Arc<Sheet>, state: Option<State>, selected: Option<String> },
    Solid(Arc<Solid>, (f32, f32)),
}

impl Content {
    pub fn paint(&self, area: Bounds<Pixels>, view: View, colors: &Colors, window: &mut Window, cx: &mut App) {
        match self {
            Self::Solid(solid, angles) => solid.paint(area, *angles, window),
            Self::Sheet { sheet, state, selected } => {
                paint_sheet(sheet, state.as_ref(), selected.as_deref(), area, view, colors, window, cx);
            }
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn paint_sheet(
    sheet: &Sheet,
    state: Option<&State>,
    selected: Option<&str>,
    area: Bounds<Pixels>,
    view: View,
    colors: &Colors,
    window: &mut Window,
    cx: &mut App,
) {
    let scale = view.scale;
    let at = |p: P| area.origin + point(px(view.origin.x + p.0 * scale), px(view.origin.y + p.1 * scale));
    let paper = Bounds::from_corners(at(P(0., 0.)), at(P(WIDTH, HEIGHT)));
    window.paint_quad(fill(paper, colors.paper));
    let font = font("Inter");
    for item in &sheet.items {
        let mut energized = false;
        let color = match &item.part {
            Some(Part::Component(tag)) if selected == Some(tag) => colors.selected,
            Some(Part::Net(net)) => match state.and_then(|state| state.potentials.get(*net)?.first()) {
                Some(&"PE") | None => colors.tone(item.tone),
                Some(&"N") => colors.neutral,
                Some(_) => {
                    energized = true;
                    colors.live
                }
            },
            _ => colors.tone(item.tone),
        };
        match &item.shape {
            Shape::Line { points, width, dashed } => {
                // Nunca mais fino que um pixel, para a folha inteira continuar legível.
                let width = (width * scale * if energized { 1.6 } else { 1. }).max(1.);
                let straight = points.windows(2).all(|w| w[0].0 == w[1].0 || w[0].1 == w[1].1);
                if straight && !dashed {
                    for pair in points.windows(2) {
                        let (a, b) = (at(pair[0]), at(pair[1]));
                        let half = px(width / 2.);
                        let min = point(a.x.min(b.x) - half, a.y.min(b.y) - half);
                        let max = point(a.x.max(b.x) + half, a.y.max(b.y) + half);
                        let quad = Bounds::from_corners(min, max);
                        if quad.intersects(&area) {
                            window.paint_quad(fill(quad, color));
                        }
                    }
                    continue;
                }
                let mut path = PathBuilder::stroke(px(width));
                if *dashed {
                    path = path.dash_array(&[px(1.2 * scale), px(0.8 * scale)]);
                }
                trace(&mut path, points, at);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
            Shape::Arc { center, radius, from, to, width } => {
                let mut path = PathBuilder::stroke(px((width * scale).max(1.)));
                trace(&mut path, &arc(*center, *radius, *from, *to), at);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
            Shape::Fill(points) => {
                let mut path = PathBuilder::fill();
                trace(&mut path, points, at);
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
            Shape::Text { at: base, size, align, text } => {
                let shift = match align {
                    Align::Left => 0.,
                    Align::Center => 0.5,
                    Align::Right => 1.,
                };
                let width = text_width(text, *size);
                let left = base.0 - shift * width;
                let place = Bounds::from_corners(at(P(left, base.1 - size)), at(P(left + width, base.1 + size * 0.3)));
                let pixels = size * scale;
                if pixels < 2.5 || !place.intersects(&area) {
                    continue;
                }
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let line = window.text_system().shape_line(text.clone().into(), px(pixels), &[run], None);
                let origin = at(P(left, base.1)) - point(px(0.), line.ascent);
                let _ = line.paint(origin, line.ascent + line.descent, TextAlign::Left, None, window, cx);
            }
        }
    }
}

fn trace(path: &mut PathBuilder, points: &[P], at: impl Fn(P) -> Point<Pixels>) {
    for (i, point) in points.iter().enumerate() {
        match i {
            0 => path.move_to(at(*point)),
            _ => path.line_to(at(*point)),
        }
    }
}
