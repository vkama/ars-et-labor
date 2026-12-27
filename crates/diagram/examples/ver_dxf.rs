//! Lê um DXF com outra biblioteca e o desenha, para conferir o que um CAD receberia.
//!
//! `cargo run -p ars-diagram --example ver_dxf -- <arquivo.dxf> <imagem.png>`

use anyhow::{Context as _, Result};
use dxf::{
    Drawing,
    entities::{Entity, EntityType},
    enums::HorizontalTextJustification,
};
use resvg::{tiny_skia, usvg};
use std::{fmt::Write as _, sync::Arc};

fn draw(out: &mut String, entity: &Entity, (dx, dy): (f64, f64)) {
    let at = |p: &dxf::Point| (p.x + dx, 210. - p.y - dy);
    let _ = match &entity.specific {
        EntityType::Polyline(line) => {
            let points: Vec<_> = line.vertices().map(|v| (at(&v.location), v.bulge)).collect();
            let list: Vec<_> = points.iter().map(|((x, y), _)| format!("{x},{y}")).collect();
            if points[0].1 != 0. {
                let ((a, y), (b, _)) = (points[0].0, points[1].0);
                write!(out, "<circle cx=\"{}\" cy=\"{y}\" r=\"{}\" fill=\"#000\"/>", (a + b) / 2., (b - a).abs())
            } else {
                let kind = if line.is_closed() { "polygon" } else { "polyline" };
                write!(out, "<{kind} points=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\"{}\"/>", list.join(" "), line.default_starting_width)
            }
        }
        EntityType::Circle(circle) => {
            let (x, y) = at(&circle.center);
            write!(out, "<circle cx=\"{x}\" cy=\"{y}\" r=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\".3\"/>", circle.radius)
        }
        EntityType::Arc(arc) => {
            let (x, y) = at(&arc.center);
            let sweep = (arc.end_angle - arc.start_angle).rem_euclid(360.);
            let points: Vec<_> = (0..=24)
                .map(|i| (arc.start_angle + sweep * f64::from(i) / 24.).to_radians())
                .map(|a| format!("{},{}", x + arc.radius * a.cos(), y - arc.radius * a.sin()))
                .collect();
            write!(out, "<polyline points=\"{}\" fill=\"none\" stroke=\"#000\" stroke-width=\".3\"/>", points.join(" "))
        }
        EntityType::Text(text) => {
            let (anchor, point) = match text.horizontal_text_justification {
                HorizontalTextJustification::Center => ("middle", &text.second_alignment_point),
                HorizontalTextJustification::Right => ("end", &text.second_alignment_point),
                _ => ("start", &text.location),
            };
            let (x, y) = at(point);
            let mut value = text.value.clone();
            while let Some(start) = value.find("\\U+") {
                let code = u32::from_str_radix(&value[start + 3..start + 7], 16).ok().and_then(char::from_u32);
                value.replace_range(start..start + 7, &code.unwrap_or('?').to_string());
            }
            let value = value.replace('&', "&amp;").replace('<', "&lt;");
            write!(out, "<text x=\"{x}\" y=\"{y}\" font-size=\"{}\" text-anchor=\"{anchor}\">{value}</text>", text.text_height / 0.716)
        }
        other => write!(out, "<!-- não tratado: {other:?} -->"),
    };
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let drawing = Drawing::load_file(args.next().context("diga o DXF")?)?;
    let target = args.next().context("diga a imagem")?;
    // Três folhas por imagem, a partir da que for pedida.
    let first: f32 = args.next().map_or(Ok(1.), |page| page.parse())?;
    let (left, width) = ((first - 1.) * 327., 951.);
    let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{left} 0 {width} 210\" width=\"{width}\" height=\"210\" font-family=\"Arial\"><rect x=\"{left}\" width=\"100%\" height=\"100%\" fill=\"#fff\"/>");
    for entity in drawing.entities() {
        match &entity.specific {
            EntityType::Insert(insert) => {
                let block = drawing.blocks().find(|block| block.name == insert.name).context("bloco sem definição")?;
                for part in &block.entities {
                    draw(&mut out, part, (insert.location.x, insert.location.y));
                }
            }
            _ => draw(&mut out, entity, (0., 0.)),
        }
    }
    out += "</svg>";
    println!("{} entidades, {} blocos, não tratadas: {}", drawing.entities().count(), drawing.blocks().count(), out.matches("não tratado").count());
    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_system_fonts();
    let tree = usvg::Tree::from_str(&out, &usvg::Options { fontdb: Arc::new(fonts), ..Default::default() })?;
    let scale = 4.;
    let mut image = tiny_skia::Pixmap::new((width * scale) as u32, (210. * scale) as u32).context("imagem")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut image.as_mut());
    image.save_png(target)?;
    Ok(())
}
