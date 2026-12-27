//! Grandezas físicas. Cada uma tem o seu tipo, então somar kW com kVA nem compila, e uma célula
//! com a unidade errada é recusada na leitura.

use std::ops::{Add, Div, Mul};

/// Uma grandeza guardada sempre na unidade base (W, V, A...).
pub trait Quantity: Copy {
    const NAME: &'static str;
    /// Unidades aceitas e quanto valem na unidade base. A primeira é a de exibição.
    const UNITS: &'static [(&'static str, f64)];
    fn new(base: f64) -> Self;
    fn base(self) -> f64;
    fn accepts(base: f64) -> bool {
        base.is_finite() && base > 0.
    }
    fn show(self) -> String {
        show(self.base(), Self::UNITS[0].0)
    }
}

macro_rules! quantity {
    ($(#[$doc:meta])* $type:ident, $name:literal, $units:expr) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
        pub struct $type(pub f64);

        impl Quantity for $type {
            const NAME: &'static str = $name;
            const UNITS: &'static [(&'static str, f64)] = $units;
            fn new(base: f64) -> Self { Self(base) }
            fn base(self) -> f64 { self.0 }
        }

        impl Add for $type {
            type Output = Self;
            fn add(self, other: Self) -> Self { Self(self.0 + other.0) }
        }

        impl Mul<f64> for $type {
            type Output = Self;
            fn mul(self, factor: f64) -> Self { Self(self.0 * factor) }
        }

        impl Div for $type {
            type Output = f64;
            fn div(self, other: Self) -> f64 { self.0 / other.0 }
        }
    };
}

quantity!(Watts, "potência ativa", &[("W", 1.), ("kW", 1e3), ("MW", 1e6), ("cv", 735.49875)]);
quantity!(VoltAmperes, "potência aparente", &[("VA", 1.), ("kVA", 1e3), ("MVA", 1e6)]);
quantity!(Volts, "tensão", &[("V", 1.), ("kV", 1e3)]);
quantity!(Amperes, "corrente", &[("A", 1.), ("mA", 1e-3), ("kA", 1e3)]);
quantity!(Meters, "comprimento", &[("m", 1.), ("km", 1e3), ("cm", 1e-2)]);
quantity!(SquareMillimeters, "seção", &[("mm²", 1.), ("mm2", 1.)]);
quantity!(Seconds, "tempo", &[("s", 1.), ("min", 60.)]);
quantity!(Hertz, "frequência", &[("Hz", 1.)]);

/// Fator entre 0 e 1: fator de potência, rendimento ou queda percentual.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct Ratio(pub f64);

impl Quantity for Ratio {
    const NAME: &'static str = "fator de 0 a 1";
    const UNITS: &'static [(&'static str, f64)] = &[("", 1.), ("%", 0.01)];
    fn new(base: f64) -> Self {
        Self(base)
    }
    fn base(self) -> f64 {
        self.0
    }
    fn accepts(base: f64) -> bool {
        base > 0. && base <= 1.
    }
    fn show(self) -> String {
        number(self.0, 3)
    }
}

impl Ratio {
    pub fn percent(self) -> String {
        format!("{} %", number(self.0 * 100., 2))
    }
}

/// Número com vírgula decimal, sem zeros sobrando.
pub fn number(value: f64, digits: usize) -> String {
    let text = format!("{value:.digits$}");
    let text = match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.'),
        false => &text,
    };
    text.replace('.', ",")
}

fn show(value: f64, unit: &str) -> String {
    let (value, prefix) = match value.abs() >= 1000. && !unit.starts_with("mm") {
        true => (value / 1000., "k"),
        false => (value, ""),
    };
    format!("{} {prefix}{unit}", number(value, 2))
}

/// Separa "30 kW" em número e unidade.
pub fn parse(text: &str) -> Result<(f64, Option<&str>), String> {
    let text = text.trim();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, ',' | '.' | '-' | '+')))
        .unwrap_or(text.len());
    let (digits, unit) = (&text[..end], text[end..].trim());
    let plain = match (digits.matches(',').count(), digits.matches('.').count()) {
        (1, dots) => {
            let (whole, _) = digits.split_once(',').unwrap_or_default();
            let grouped = whole.split('.').skip(1).all(|group| group.len() == 3);
            if digits.rfind('.') > digits.find(',') || (dots > 0 && !grouped) {
                return Err(format!("não entendi o número \"{digits}\""));
            }
            digits.replace('.', "").replace(',', ".")
        }
        // "1.500" pode ser mil e quinhentos ou um e meio; quem sabe é o autor da planilha.
        (0, 1) if digits.split_once('.').is_some_and(|(_, f)| f.len() == 3) => {
            return Err(format!(
                "\"{digits}\" é ambíguo: escreva {} ou {}",
                digits.replace('.', ""),
                digits.replace('.', ",")
            ));
        }
        (0, 0 | 1) => digits.to_owned(),
        _ => return Err(format!("não entendi o número \"{digits}\"")),
    };
    let value = plain
        .parse()
        .map_err(|_| format!("esperava um número, achei \"{text}\""))?;
    Ok((value, Some(unit).filter(|unit| !unit.is_empty())))
}

/// Converte para a unidade base, recusando unidade ausente, desconhecida ou de outra grandeza.
pub fn convert<Q: Quantity>(value: f64, unit: Option<&str>) -> Result<Q, String> {
    let unit = unit.unwrap_or("");
    // "KW" passa por kW, mas mili e mega só se distinguem pela letra: "MA" não vira mA.
    let loose = !unit.starts_with(['m', 'M']);
    let same = |known: &str| known == unit || loose && known.eq_ignore_ascii_case(unit);
    let Some((_, factor)) = Q::UNITS.iter().find(|(known, _)| same(known)) else {
        let known: Vec<_> = Q::UNITS.iter().map(|(unit, _)| *unit).collect();
        let known = known.join(", ");
        return Err(match unit {
            "" => format!("falta a unidade de {} ({known})", Q::NAME),
            _ => format!("\"{unit}\" não é unidade de {} ({known})", Q::NAME),
        });
    };
    let base = value * factor;
    match Q::accepts(base) {
        true => Ok(Q::new(base)),
        false => Err(format!("{} não serve como {}", number(value, 3), Q::NAME)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brazilian_numbers() {
        assert_eq!(parse("0,92"), Ok((0.92, None)));
        assert_eq!(parse("1.234,5 kW"), Ok((1234.5, Some("kW"))));
        assert_eq!(parse("0.92"), Ok((0.92, None)));
        assert!(parse("1.500").unwrap_err().contains("ambíguo"));
        assert!(parse("1,2,3").is_err());
        assert!(parse("12.34,5").is_err());
        assert!(parse("abc").is_err());
    }

    #[test]
    fn units_are_checked() {
        assert_eq!(convert::<Watts>(30., Some("kW")), Ok(Watts(30_000.)));
        assert_eq!(convert::<Watts>(1., Some("cv")), Ok(Watts(735.49875)));
        assert!(convert::<Watts>(30., Some("kVA")).unwrap_err().contains("kVA"));
        assert!(convert::<Watts>(30., None).unwrap_err().contains("falta a unidade"));
        assert!(convert::<Ratio>(92., None).is_err());
        assert_eq!(convert::<Ratio>(92., Some("%")), Ok(Ratio(0.92)));
        assert!(convert::<Volts>(-1., Some("V")).is_err());
    }

    #[test]
    fn numbers_are_shown_with_a_comma() {
        assert_eq!(Watts(5500.).show(), "5,5 kW");
        assert_eq!(Amperes(10.).show(), "10 A");
        assert_eq!(number(100., 0), "100");
    }
}
