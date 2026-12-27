//! Cria a planilha fictícia de exemplo e gera o PDF e as imagens.
//!
//! `cargo run -p ars-diagram --example gerar -- <pasta de saída>`

use anyhow::{Context as _, Result};
use ars_diagram::{export, report::Report};
use resvg::{tiny_skia, usvg};
use rust_xlsxwriter::{Format, Workbook};
use std::{fs, path::Path, sync::Arc};

const NOTE: &str = "FICTÍCIO: exemplo inventado, não usar em obra";

fn spreadsheet(path: &Path) -> Result<()> {
    let mut book = Workbook::new();
    let bold = Format::new().set_bold();
    let sheet = book.add_worksheet().set_name("Quadro")?;
    sheet.set_column_width(0, 28)?.set_column_width(1, 44)?;
    let texts = [("Projeto", "Oficina de exemplo"), ("Cliente", "Cliente fictício"), ("Quadro", "QD-01"), ("Observação", NOTE)];
    let numbers = [("Tensão entre fases (V)", 380.), ("Frequência (Hz)", 60.), ("Disjuntor geral (A)", 50.), ("Seção da entrada (mm²)", 16.), ("Queda máxima (%)", 4.)];
    for (row, (name, value)) in texts.iter().enumerate() {
        sheet.write_with_format(row as u32, 0, *name, &bold)?.write(row as u32, 1, *value)?;
    }
    for (i, (name, value)) in numbers.iter().enumerate() {
        let row = (texts.len() + i) as u32;
        sheet.write_with_format(row, 0, *name, &bold)?.write(row, 1, *value)?;
    }

    let sheet = book.add_worksheet().set_name("Circuitos")?;
    let headers = ["Circuito", "Descrição", "Tipo", "Fases", "Potência (W)", "Fator de potência", "Disjuntor (A)", "Curva", "Seção (mm²)", "Comprimento (m)", "Iz (A)"];
    for (column, header) in headers.iter().enumerate() {
        sheet.write_with_format(0, column as u16, *header, &bold)?;
    }
    sheet.set_column_width(1, 30)?;
    #[rustfmt::skip]
    #[allow(clippy::type_complexity)]
    let circuits: [(&str, &str, &str, &str, f64, f64, f64, &str, f64, f64, Option<f64>); 7] = [
        ("C1", "Iluminação da oficina", "Iluminação", "A", 1200., 0.95, 10., "B", 1.5, 25., Some(15.)),
        ("C2", "Tomadas da bancada", "Tomadas", "B", 2000., 0.90, 16., "C", 2.5, 18., Some(21.)),
        ("C3", "Tomadas do escritório", "Tomadas", "C", 1500., 0.90, 16., "C", 2.5, 30., Some(21.)),
        ("C4", "Estufa de secagem", "Aquecimento", "AB", 4500., 1.00, 16., "B", 2.5, 12., Some(21.)),
        ("C5", "Exaustor", "Outro", "C", 600., 0.80, 10., "C", 1.5, 22., None),
        ("C6", "Bomba d'água", "Motor", "ABC", 3., 0.82, 10., "D", 2.5, 35., Some(18.)),
        ("C7", "Compressor", "Motor", "ABC", 10., 0.85, 20., "D", 4., 20., Some(28.)),
    ];
    for (i, c) in circuits.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write(row, 0, c.0)?.write(row, 1, c.1)?.write(row, 2, c.2)?.write(row, 3, c.3)?;
        // Os motores vêm em cv, com a unidade na própria célula.
        match c.2 {
            "Motor" => sheet.write(row, 4, format!("{} cv", c.4))?,
            _ => sheet.write(row, 4, c.4)?,
        };
        sheet.write(row, 5, c.5)?.write(row, 6, c.6)?.write(row, 7, c.7)?.write(row, 8, c.8)?.write(row, 9, c.9)?;
        if let Some(capacity) = c.10 {
            sheet.write(row, 10, capacity)?;
        }
    }

    let sheet = book.add_worksheet().set_name("Motores")?;
    let headers = ["Motor", "Circuito", "Partida", "Rendimento (%)", "Contator AC-3 (A)", "Relé mínimo (A)", "Relé máximo (A)", "Disjuntor do comando (A)", "Tensão da bobina (V)", "Contator triângulo AC-3 (A)", "Contator estrela AC-3 (A)", "Tensão em triângulo (V)", "Tempo em estrela (s)"];
    for (column, header) in headers.iter().enumerate() {
        sheet.write_with_format(0, column as u16, *header, &bold)?;
    }
    let motors: [(&str, &str, &str, &[f64]); 2] = [
        ("M1", "C6", "Direta", &[83., 9., 4., 6.3, 2., 220.]),
        ("M2", "C7", "Estrela-triângulo", &[89., 12., 7., 10., 2., 220., 12., 9., 380., 6.]),
    ];
    for (i, (tag, circuit, start, values)) in motors.into_iter().enumerate() {
        let row = i as u32 + 1;
        sheet.write(row, 0, tag)?.write(row, 1, circuit)?.write(row, 2, start)?;
        for (i, value) in values.iter().enumerate() {
            sheet.write(row, i as u16 + 3, *value)?;
        }
    }
    book.save(path)?;
    Ok(())
}

fn main() -> Result<()> {
    let folder = std::env::args().nth(1).context("diga a pasta de saída")?;
    let folder = Path::new(&folder);
    fs::create_dir_all(folder)?;
    let source = folder.join("quadro-ficticio.xlsx");
    spreadsheet(&source)?;
    let report = Report::read(&[&source], "27/12/2026")?;
    let pdf = export::pdf(&report.sheets, &report.panel.project.value)?;
    fs::write(folder.join("quadro-ficticio.pdf"), pdf)?;
    fs::write(folder.join("quadro-ficticio.dxf"), ars_diagram::dxf::dxf(&report.sheets))?;

    let mut fonts = usvg::fontdb::Database::new();
    fonts.load_font_data(ars_diagram::sheet::FONT.to_vec());
    let options = usvg::Options { fontdb: Arc::new(fonts), ..usvg::Options::default() };
    for (i, sheet) in report.sheets.iter().enumerate() {
        let tree = usvg::Tree::from_str(&export::svg(sheet), &options)?;
        let scale = 2200. / tree.size().width();
        let height = (tree.size().height() * scale) as u32;
        let mut image = tiny_skia::Pixmap::new(2200, height).context("imagem")?;
        resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut image.as_mut());
        image.save_png(folder.join(format!("folha-{}.png", i + 1)))?;
    }
    println!("{} folhas em {}", report.sheets.len(), folder.display());
    for check in report.pending() {
        println!("{:?} {}: {}", check.verdict, check.subject, check.text);
    }
    Ok(())
}
