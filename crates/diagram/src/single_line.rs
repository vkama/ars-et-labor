//! Diagrama unifilar, montado a partir do quadro.

use crate::{
    calc::Results,
    netlist::{Component, Element, Fact, Netlist, State},
    panel::{Circuit, Kind, Panel},
    sheet::{Align, P, Rect, Sheet, Tone, WIDTH, wrap},
    source::Traced,
    symbols::{self, TALL},
    units::{Quantity, number},
};

/// Circuitos por folha; os demais continuam na seguinte.
const PER_SHEET: usize = 7;

pub fn breaker_tag(index: usize) -> String {
    format!("Q{}", index + 1)
}

pub fn cable_tag(index: usize) -> String {
    format!("W{}", index + 1)
}

pub fn fact<T: Quantity>(name: &str, traced: &Traced<T>) -> Fact {
    Fact { name: name.into(), value: traced.value.show(), origin: traced.origin.to_string() }
}

pub fn text_fact(name: &str, traced: &Traced<String>) -> Fact {
    Fact { name: name.into(), value: traced.value.clone(), origin: traced.origin.to_string() }
}

pub fn computed(name: &str, value: String, how: &str) -> Fact {
    Fact { name: name.into(), value, origin: format!("calculado: {how}") }
}

pub fn netlist(panel: &Panel, results: &Results) -> Netlist {
    let mut list = Netlist::default();
    let totals = &results.totals;
    list.components.push(Component {
        tag: "REDE".into(),
        name: "Entrada de energia".into(),
        facts: vec![fact("Tensão entre fases", &panel.voltage), fact("Frequência", &panel.frequency), fact("Seção da entrada", &panel.section)],
    });
    let mut facts = vec![fact("Corrente nominal", &panel.breaker)];
    for (phase, current) in ["Fase A", "Fase B", "Fase C"].iter().zip(totals.phases) {
        facts.push(computed(phase, format!("{} A", number(current.0, 2)), "soma dos fasores"));
    }
    facts.push(computed("Neutro", format!("{} A", number(totals.neutral.0, 2)), "soma dos fasores"));
    list.components.push(Component { tag: "Q0".into(), name: "Disjuntor geral".into(), facts });
    list.sources.push(("REDE:1".into(), "Energia"));
    let contact = |list: &mut Netlist, tag: &str| {
        list.elements.push(Element::Contact {
            from: format!("{tag}:1"),
            to: format!("{tag}:2"),
            normally_open: true,
            by: tag.to_owned(),
        });
    };
    contact(&mut list, "Q0");
    list.net("entrada", &["REDE:1", "Q0:1"]);
    let mut bar = vec!["Q0:2".to_owned()];
    for (i, circuit) in panel.circuits.iter().enumerate() {
        let (breaker, cable, load) = (breaker_tag(i), cable_tag(i), &circuit.tag);
        let result = &results.circuits[i];
        contact(&mut list, &breaker);
        bar.push(format!("{breaker}:1"));
        list.net(&format!("{load}.1"), &[&format!("{breaker}:2"), &format!("{cable}:1")]);
        list.net(&format!("{load}.2"), &[&format!("{cable}:2"), &format!("{load}:1")]);
        let current = computed("Corrente de projeto", format!("{} A", number(result.current.0, 2)), "Ib, na memória de cálculo");
        list.components.push(Component {
            tag: breaker,
            name: format!("Disjuntor do circuito {load}"),
            facts: vec![fact("Corrente nominal", &circuit.breaker), text_fact("Curva", &circuit.curve), current.clone()],
        });
        let mut facts = vec![fact("Seção", &circuit.section), fact("Comprimento", &circuit.length)];
        facts.extend(circuit.capacity.as_ref().map(|iz| fact("Capacidade (Iz)", iz)));
        facts.push(computed(
            "Queda de tensão",
            format!("{} V ({})", number(result.drop.0, 2), result.drop_ratio.percent()),
            "ΔV, na memória de cálculo",
        ));
        list.components.push(Component { tag: cable, name: format!("Cabo do circuito {load}"), facts });
        let mut facts = vec![
            fact("Potência", &circuit.power),
            fact("Fator de potência", &circuit.power_factor),
            Fact { name: "Fases".into(), value: circuit.phases.value.label().into(), origin: circuit.phases.origin.to_string() },
        ];
        facts.extend(circuit.motor.as_ref().map(|motor| fact("Rendimento", &motor.efficiency)));
        facts.push(current);
        list.components.push(Component { tag: load.clone(), name: circuit.name.value.clone(), facts });
    }
    let bar: Vec<&str> = bar.iter().map(String::as_str).collect();
    list.net("barramento", &bar);
    list
}

/// `state` mostra os contatos como estão agora; sem ele, todos em repouso.
pub fn draw(panel: &Panel, results: &Results, list: &Netlist, state: Option<&State>) -> Vec<Sheet> {
    let count = panel.circuits.len().div_ceil(PER_SHEET);
    let on = |tag: &str| state.is_some_and(|state| state.is_on(tag));
    let breaker = |sheet: &mut Sheet, tag: &str, x: f32, y: f32, labels: &[String]| {
        sheet.component(tag, symbols::area(x, y, 5., 16.), |sheet| {
            symbols::contact(sheet, x, y, true, on(tag));
            symbols::breaker_mark(sheet, x, y);
            sheet.pin(format!("{tag}:1"), P(x, y));
            sheet.pin(format!("{tag}:2"), P(x, y + TALL));
            sheet.text(P(x + 3., y + 5.), 2.9, Align::Left, Tone::Ink, tag);
            for (i, label) in labels.iter().enumerate() {
                sheet.text(P(x + 3., y + 8.8 + 3.4 * i as f32), 2.4, Align::Left, Tone::Soft, label);
            }
        });
    };
    let mut sheets = Vec::new();
    for (page, circuits) in panel.circuits.chunks(PER_SHEET).enumerate() {
        let title = match count {
            1 => "Diagrama unifilar".to_owned(),
            _ => format!("Diagrama unifilar ({} de {count})", page + 1),
        };
        let mut sheet = Sheet::new(title);
        let s = &mut sheet;
        let (left, right) = (16., WIDTH - 16.);
        let step = (right - left) / circuits.len().max(4) as f32;
        let column = |i: usize| left + step * (i as f32 + 0.5) - 6.;
        let bar_y = 62.;
        let supply = column(0);
        if page == 0 {
            s.component("REDE", Rect { min: P(supply - 5., 14.), max: P(supply + 60., 26.) }, |s| {
                s.pin("REDE:1", P(supply, 24.));
                s.line(0.45, &[P(supply - 2., 17.), P(supply + 2., 17.), P(supply, 24.), P(supply - 2., 17.)]);
                let v = panel.voltage.value.0;
                s.text(P(supply + 5., 19.), 2.9, Align::Left, Tone::Ink, format!("{} V · {}", number(v, 1), panel.frequency.value.show()));
                s.text(P(supply + 5., 23.), 2.4, Align::Left, Tone::Soft, format!("{} V entre fase e neutro · 3F+N+PE · {}", number(panel.phase_voltage().0, 1), panel.section.value.show()));
            });
            s.wire(list, "entrada", 0.45, &[P(supply, 24.), P(supply, 34.)]);
            breaker(s, "Q0", supply, 34., &[panel.breaker.value.show(), "3 polos".into()]);
            s.wire(list, "barramento", 0.45, &[P(supply, 34. + TALL), P(supply, bar_y)]);
            s.dot(list, "barramento", P(supply, bar_y));
        } else {
            s.off_page("barramento", P(left - 2., bar_y), P(-1., 0.), "");
        }
        s.wire(list, "barramento", 1.1, &[P(left - 2., bar_y), P(right, bar_y)]);
        if page + 1 < count {
            s.off_page("barramento", P(right, bar_y), P(1., 0.), "");
        }
        s.text(P(right, bar_y - 2.5), 2.6, Align::Right, Tone::Ink, format!("Barramento {}", panel.name.value));

        let totals = &results.totals;
        let rows = [
            ("Potência ativa", totals.active.show()),
            ("Potência aparente", totals.apparent.show()),
            ("Fase A", format!("{} A", number(totals.phases[0].0, 2))),
            ("Fase B", format!("{} A", number(totals.phases[1].0, 2))),
            ("Fase C", format!("{} A", number(totals.phases[2].0, 2))),
            ("Neutro", format!("{} A", number(totals.neutral.0, 2))),
        ];
        s.text(P(right - 62., 18.), 2.9, Align::Left, Tone::Ink, "Com todas as cargas ligadas");
        for (i, (name, value)) in rows.iter().enumerate() {
            let y = 23.5 + 4.4 * i as f32;
            s.text(P(right - 62., y), 2.5, Align::Left, Tone::Soft, *name);
            s.text(P(right, y), 2.5, Align::Right, Tone::Ink, value);
            s.soft_line(0.1, &[P(right - 62., y + 1.3), P(right, y + 1.3)]);
        }

        for (i, circuit) in circuits.iter().enumerate() {
            let index = page * PER_SHEET + i;
            let x = column(i);
            let (q, w, tag) = (breaker_tag(index), cable_tag(index), circuit.tag.as_str());
            s.wire(list, "barramento", 0.45, &[P(x, bar_y), P(x, 68.)]);
            s.dot(list, "barramento", P(x, bar_y));
            let poles = circuit.phases.value.poles();
            let labels = [format!("{} · curva {}", circuit.breaker.value.show(), circuit.curve.value), format!("{poles} polo{}", if poles > 1 { "s" } else { "" })];
            breaker(s, &q, x, 68., &labels);
            let (top, bottom) = (68. + TALL, 124.);
            s.wire(list, &format!("{tag}.1"), 0.45, &[P(x, top), P(x, top + 6.)]);
            s.component(&w, Rect { min: P(x - 4., top + 6.), max: P(x + 28., bottom - 6.) }, |s| {
                s.pin(format!("{w}:1"), P(x, top + 6.));
                s.pin(format!("{w}:2"), P(x, bottom - 6.));
                s.line(0.45, &[P(x, top + 6.), P(x, bottom - 6.)]);
                symbols::conductors(s, x, top + 11., poles);
                s.text(P(x + 3., top + 11.), 2.9, Align::Left, Tone::Ink, &w);
                let section = circuit.section.value.show();
                let lines = [circuit.phases.value.conductors().to_owned(), section, circuit.length.value.show(), format!("ΔV {}", results.circuits[index].drop_ratio.percent())];
                for (i, line) in lines.into_iter().enumerate() {
                    s.text(P(x + 3., top + 15. + 3.5 * i as f32), 2.4, Align::Left, Tone::Soft, line);
                }
            });
            s.wire(list, &format!("{tag}.2"), 0.45, &[P(x, bottom - 6.), P(x, bottom)]);
            draw_load(s, circuit, x, bottom, step, &format!("Ib = {} A", number(results.circuits[index].current.0, 2)));
        }
        sheets.push(sheet);
    }
    sheets
}

fn draw_load(sheet: &mut Sheet, circuit: &Circuit, x: f32, y: f32, step: f32, current: &str) {
    let tag = &circuit.tag;
    sheet.component(tag, Rect { min: P(x - 6., y), max: P(x + step - 8., y + 44.) }, |s| {
        s.pin(format!("{tag}:1"), P(x, y));
        match circuit.kind {
            Kind::Motor => symbols::motor(s, P(x, y + 6.), 6.),
            Kind::Lighting => symbols::cross(s, P(x, y + 4.), 4.),
            Kind::Outlets => {
                s.arc(0.45, P(x, y + 4.), 4., 180., 360.);
                s.line(0.45, &[P(x - 4., y + 4.), P(x + 4., y + 4.)]);
            }
            Kind::Other => s.rect(0.45, P(x - 3., y), P(x + 3., y + 9.)),
        }
        let name = match &circuit.motor {
            Some(motor) => format!("{tag} · {}", motor.tag),
            None => tag.clone(),
        };
        s.text(P(x - 5., y + 18.), 3.4, Align::Left, Tone::Ink, name);
        let mut lines = wrap(&circuit.name.value, 2.5, step - 4.);
        lines.push(format!("{} · fp {}", circuit.power.value.show(), circuit.power_factor.value.show()));
        lines.push(format!("Fase{} {}", if circuit.phases.value.poles() > 1 { "s" } else { "" }, circuit.phases.value.label()));
        lines.push(current.to_owned());
        for (i, line) in lines.into_iter().enumerate() {
            s.text(P(x - 5., y + 22.5 + 3.8 * i as f32), 2.5, Align::Left, Tone::Soft, line);
        }
    });
}
