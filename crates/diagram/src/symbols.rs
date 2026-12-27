//! Símbolos no estilo da IEC 60617, desenhados à mão. Falta conferir com a norma.

use crate::sheet::{Align, P, Rect, Sheet, Tone};

/// Altura de um elemento, de borne a borne.
pub const TALL: f32 = 14.;
const THIN: f32 = 0.3;
const STRONG: f32 = 0.45;

pub fn area(x: f32, y: f32, left: f32, right: f32) -> Rect {
    Rect { min: P(x - left, y), max: P(x + right, y + TALL) }
}

/// Dois bornes na vertical, com os números ao lado.
pub fn pins(sheet: &mut Sheet, tag: &str, x: f32, y: f32, names: [&str; 2]) {
    for (name, at, dy) in [(names[0], y, 2.2), (names[1], y + TALL, -0.7)] {
        sheet.pin(format!("{tag}:{name}"), P(x, at));
        sheet.text(P(x + 0.8, at + dy), 1.9, Align::Left, Tone::Soft, name);
    }
}

/// Lâmina do contato. `closed` mostra se está conduzindo agora.
pub fn contact(sheet: &mut Sheet, x: f32, y: f32, normally_open: bool, closed: bool) {
    let (top, bottom) = (y + 4., y + 9.5);
    sheet.line(THIN, &[P(x, y), P(x, top)]);
    sheet.line(THIN, &[P(x, bottom), P(x, y + TALL)]);
    let tip = match (normally_open, closed) {
        (true, true) => P(x, top),
        (true, false) => P(x - 2.8, top + 0.2),
        (false, true) => P(x + 2.3, top - 0.7),
        (false, false) => P(x + 3.8, top + 1.4),
    };
    if !normally_open {
        sheet.line(THIN, &[P(x, top), P(x + 2.4, top)]);
    }
    sheet.line(STRONG, &[P(x, bottom), tip]);
}

/// O "x" que distingue o disjuntor de um contato comum.
pub fn breaker_mark(sheet: &mut Sheet, x: f32, y: f32) {
    let y = y + 4.;
    sheet.line(THIN, &[P(x - 1., y - 1.), P(x + 1., y + 1.)]);
    sheet.line(THIN, &[P(x - 1., y + 1.), P(x + 1., y - 1.)]);
}

/// O semicírculo do contato principal de um contator.
pub fn contactor_mark(sheet: &mut Sheet, x: f32, y: f32) {
    sheet.arc(THIN, P(x, y + 3.), 1., 90., 270.);
}

/// Haste e cabeça de uma botoeira, à esquerda do contato.
pub fn push_button(sheet: &mut Sheet, x: f32, y: f32, normally_open: bool) {
    let middle = y + 6.8;
    let blade = if normally_open { x - 1.4 } else { x + 1. };
    sheet.dashed(THIN, &[P(x - 7., middle), P(blade, middle)]);
    sheet.line(THIN, &[P(x - 6.2, middle - 1.8), P(x - 7., middle - 1.8), P(x - 7., middle + 1.8), P(x - 6.2, middle + 1.8)]);
}

/// Atuador térmico de um contato auxiliar do relé.
pub fn thermal_mark(sheet: &mut Sheet, x: f32, y: f32, normally_open: bool) {
    let middle = y + 6.8;
    let blade = if normally_open { x - 1.4 } else { x + 1. };
    sheet.dashed(THIN, &[P(x - 5., middle), P(blade, middle)]);
    let (left, right) = (x - 8.4, x - 5.);
    sheet.rect(THIN, P(left, middle - 1.7), P(right, middle + 1.7));
    let step = [P(left, middle + 0.8), P(left + 1., middle + 0.8), P(left + 1., middle - 0.8), P(left + 2.4, middle - 0.8), P(left + 2.4, middle + 0.8), P(right, middle + 0.8)];
    sheet.line(0.2, &step);
}

/// Elemento térmico de um polo.
pub fn heater(sheet: &mut Sheet, x: f32, y: f32) {
    let (a, b) = (y + 5., y + 9.);
    sheet.line(THIN, &[P(x, y), P(x, a), P(x + 1.8, a), P(x + 1.8, b), P(x, b), P(x, y + TALL)]);
}

pub fn coil(sheet: &mut Sheet, x: f32, y: f32) {
    sheet.line(THIN, &[P(x, y), P(x, y + 4.2)]);
    sheet.rect(STRONG, P(x - 5., y + 4.2), P(x + 5., y + 9.8));
    sheet.line(THIN, &[P(x, y + 9.8), P(x, y + TALL)]);
}

pub fn lamp(sheet: &mut Sheet, x: f32, y: f32) {
    let (center, r) = (P(x, y + 7.), 3.);
    sheet.line(THIN, &[P(x, y), P(x, y + 4.)]);
    sheet.line(THIN, &[P(x, y + 10.), P(x, y + TALL)]);
    cross(sheet, center, r);
}

/// Círculo com um "x" dentro.
pub fn cross(sheet: &mut Sheet, center: P, r: f32) {
    let d = r * std::f32::consts::FRAC_1_SQRT_2;
    sheet.circle(STRONG, center, r);
    sheet.line(THIN, &[P(center.0 - d, center.1 - d), P(center.0 + d, center.1 + d)]);
    sheet.line(THIN, &[P(center.0 - d, center.1 + d), P(center.0 + d, center.1 - d)]);
}

pub fn motor(sheet: &mut Sheet, center: P, r: f32) {
    sheet.circle(STRONG, center, r);
    sheet.text(P(center.0, center.1 + r * 0.05), r * 0.62, Align::Center, Tone::Ink, "M");
    sheet.text(P(center.0, center.1 + r * 0.6), r * 0.42, Align::Center, Tone::Ink, "3 ~");
}

/// Traços que contam os condutores num fio do unifilar.
pub fn conductors(sheet: &mut Sheet, x: f32, y: f32, count: usize) {
    for i in 0..count {
        let y = y + i as f32 * 1.3;
        sheet.line(THIN, &[P(x - 1.6, y + 0.9), P(x + 1.6, y - 0.9)]);
    }
}

/// Contato que espera o relé de tempo: a lâmina presa a um arco, à esquerda.
pub fn delay_mark(sheet: &mut Sheet, x: f32, y: f32, normally_open: bool) {
    let middle = y + 6.8;
    let blade = if normally_open { x - 1.4 } else { x + 1. };
    for dy in [-0.45, 0.45] {
        sheet.line(0.2, &[P(x - 5.4, middle + dy), P(blade, middle + dy)]);
    }
    sheet.arc(THIN, P(x - 3.6, middle), 1.9, 110., 250.);
}

/// Bobina de relé de tempo com retardo ao energizar: a caixa com "x" ao lado da bobina.
pub fn timer_coil(sheet: &mut Sheet, x: f32, y: f32) {
    coil(sheet, x, y);
    let (left, right, top, bottom) = (x - 8.6, x - 5., y + 4.2, y + 9.8);
    sheet.rect(STRONG, P(left, top), P(right, bottom));
    sheet.line(THIN, &[P(left, top), P(right, bottom)]);
    sheet.line(THIN, &[P(left, bottom), P(right, top)]);
}
