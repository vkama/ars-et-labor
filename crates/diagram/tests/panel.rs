//! Da planilha às folhas, com um quadro inventado e contas refeitas à mão.

use ars_diagram::{
    calc::{self, Verdict},
    netlist::{Connection, Element, Netlist, State},
    panel::Panel,
    report::Report,
    sheet, source,
    starter::Starter,
    units::*,
};
use std::fs;

const PANEL: &str = "Projeto;Teste\nCliente;Ninguém\nQuadro;QD\nTensão entre fases (V);380\nFrequência (Hz);60\nDisjuntor geral (A);40\nSeção da entrada (mm²);10\nQueda máxima (%);4\n";
const CIRCUITS: &str = "Circuito;Descrição;Tipo;Fases;Potência;Fator de potência;Disjuntor (A);Curva;Seção (mm²);Comprimento (m)\n\
C1;Luz;Iluminação;A;1200 W;0,95;10;B;1,5;25\n\
C4;Estufa;Outro;AB;4,5 kW;1;16;B;2,5;12\n\
C6;Bomba;Motor;ABC;3 cv;0,82;10;D;2,5;35\n";
const MOTORS: &str = "Motor;Circuito;Rendimento (%);Contator (A);Relé mínimo (A);Relé máximo (A);Disjuntor do comando (A);Tensão da bobina (V)\nM1;C6;83;9;4;6,3;2;220\n";

fn read(files: &[&str]) -> Result<Panel, Vec<String>> {
    let folder = tempfile::tempdir().unwrap();
    let paths: Vec<_> = files
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let path = folder.path().join(format!("fonte-{}.csv", i + 1));
            fs::write(&path, text).unwrap();
            path
        })
        .collect();
    Panel::new(source::read(&paths).unwrap())
}

fn example() -> Report {
    Report::new(read(&[PANEL, CIRCUITS, MOTORS]).unwrap(), "hoje")
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.01, "{a} ≠ {b}");
}

#[test]
fn values_keep_their_origin() {
    let panel = read(&[PANEL, CIRCUITS, MOTORS]).unwrap();
    assert_eq!(panel.circuits[2].power.value, Watts(3. * 735.49875));
    assert_eq!(panel.circuits[2].power.origin.to_string(), "fonte-2.csv, E4");
    assert_eq!(panel.voltage.origin.to_string(), "fonte-1.csv, B4");
}

#[test]
fn currents_match_the_hand_calculation() {
    let report = example();
    let currents: Vec<f64> = report.results.circuits.iter().map(|c| c.current.0).collect();
    near(currents[0], 5.757); // 1200 / (219,393 · 0,95)
    near(currents[1], 11.842); // 4500 / 380
    near(currents[2], 4.926); // 2206,5 / (√3 · 380 · 0,82 · 0,83)
    // Fase A: 5,757∠-18,19° + 11,842∠30° + 4,926∠-34,92° = 19,765 + j1,304.
    near(report.results.totals.phases[0].0, 19.808);
    // Só a C1 usa o neutro.
    near(report.results.totals.neutral.0, 5.757);
    near(report.results.totals.active.0, 1200. + 4500. + 3. * 735.49875 / 0.83);
}

#[test]
fn sources_that_disagree_are_not_chosen_silently() {
    let other = "Circuito;Potência (kW)\nC4;5\n";
    let problems = read(&[PANEL, CIRCUITS, MOTORS, other]).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("fontes discordam"));
    assert!(problems[0].contains("fonte-2.csv, E3") && problems[0].contains("fonte-4.csv, B2"));
    // O mesmo valor em outra unidade não é discordância.
    assert!(read(&[PANEL, CIRCUITS, MOTORS, "Circuito;Potência (kW)\nC4;4,5\n"]).is_ok());
}

#[test]
fn problems_come_all_at_once() {
    let circuits = CIRCUITS.replace("1200 W", "1200 VA").replace(";0,82;", ";;").replace("AB", "AD");
    let problems = read(&[PANEL, &circuits, MOTORS]).unwrap_err().join("\n");
    for expected in ["\"VA\" não é unidade", "C6: falta fator de potência", "\"AD\" não é"] {
        assert!(problems.contains(expected), "{expected}: {problems}");
    }
}

#[test]
fn windows_1252_and_missing_values() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("antigo.csv");
    let bytes: Vec<u8> = PANEL.chars().map(|c| c as u8).collect();
    fs::write(&path, bytes).unwrap();
    let problems = Panel::new(source::read(&[&path]).unwrap()).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("tabela de circuitos"));
}

#[test]
fn missing_cable_capacity_is_said_not_assumed() {
    let report = example();
    let unknown: Vec<_> = report.pending();
    assert_eq!(unknown.len(), 3);
    assert!(unknown.iter().all(|check| check.verdict == Verdict::Unknown));
}

#[test]
fn limits_fail_when_exceeded() {
    let panel = read(&[PANEL, &CIRCUITS.replace("0,95;10;", "0,95;5;"), &MOTORS.replace("6,3", "4,5")]).unwrap();
    let failed: Vec<_> = calc::run(&panel).checks.into_iter().filter(|c| c.verdict == Verdict::Fail).collect();
    let subjects: Vec<_> = failed.iter().map(|check| check.subject.as_str()).collect();
    assert_eq!(subjects, ["C1", "M1"]);
}

const STAR_DELTA: &str = "Motor;Circuito;Partida;Rendimento (%);Contator de rede (A);Contator triângulo (A);Contator estrela (A);Relé mínimo (A);Relé máximo (A);Disjuntor do comando (A);Tensão da bobina (V);Tensão em triângulo (V);Tempo em estrela (s)\nM2;C7;Estrela-triângulo;89;12;12;9;7;10;2;220;380;6\n";

/// Uma partida direta e uma estrela-triângulo no mesmo quadro.
fn both(star_delta: &str) -> Result<Report, Vec<String>> {
    let circuits = format!("{CIRCUITS}C7;Compressor;Motor;ABC;10 cv;0,85;20;D;4;20\n");
    Ok(Report::new(read(&[&PANEL.replace(";40", ";50"), &circuits, MOTORS, star_delta])?, "hoje"))
}

/// Estraga a partida e devolve as conferências que perceberam.
fn sabotage(change: impl FnOnce(&mut Netlist)) -> Vec<String> {
    sabotaged(example().starters.remove(0), change)
}

fn sabotage_star_delta(change: impl FnOnce(&mut Netlist)) -> Vec<String> {
    sabotaged(both(STAR_DELTA).unwrap().starters.remove(1), change)
}

fn sabotaged(mut starter: Starter, change: impl FnOnce(&mut Netlist)) -> Vec<String> {
    change(&mut starter.netlist);
    let checks = starter.verify().into_iter();
    checks.filter(|check| check.verdict == Verdict::Fail).map(|check| check.text).collect()
}

fn rewire(list: &mut Netlist, pin: &str, to: &str) {
    for net in &mut list.nets {
        net.pins.retain(|other| other != pin);
    }
    list.nets.iter_mut().find(|net| net.name == to).unwrap().pins.push(pin.into());
}

#[test]
fn a_sound_starter_passes() {
    assert!(sabotage(|_| {}).is_empty());
}

#[test]
fn wiring_mistakes_are_caught() {
    let found = |failures: &[String], text: &str| failures.iter().any(|f| f.contains(text));
    let no_seal = sabotage(|list| rewire(list, "KM1:14", "5"));
    assert!(found(&no_seal, "(selo)"), "{no_seal:?}");
    let relay_bypassed = sabotage(|list| rewire(list, "S0:11", "1"));
    assert!(found(&relay_bypassed, "relé térmico desliga"), "{relay_bypassed:?}");
    let seal_skips_stop = sabotage(|list| rewire(list, "KM1:13", "2"));
    assert!(found(&seal_skips_stop, "Apertar S0 desliga"), "{seal_skips_stop:?}");
    let same_phase = sabotage(|list| {
        rewire(list, "Q3:3", "L1");
    });
    assert!(found(&same_phase, "três fases distintas"), "{same_phase:?}");
    let short = sabotage(|list| rewire(list, "S1:14", "N"));
    assert!(found(&short, "curto direto"), "{short:?}");
    let wrong_contact = sabotage(|list| {
        for element in &mut list.elements {
            if let Element::Contact { from, normally_open, .. } = element
                && from == "S1:13"
            {
                *normally_open = false;
            }
        }
    });
    assert!(found(&wrong_contact, "não parte o motor"), "{wrong_contact:?}");
    // O próprio contato NF alimentando a bobina: a campainha.
    let buzzer = sabotage(|list| {
        for element in &mut list.elements {
            if let Element::Contact { from, normally_open, .. } = element
                && from == "KM1:13"
            {
                *normally_open = false;
            }
        }
    });
    assert!(found(&buzzer, "oscilação"), "{buzzer:?}");
}

#[test]
fn star_delta_runs_in_star_and_then_in_delta() {
    let report = both(STAR_DELTA).unwrap();
    assert!(report.pending().iter().all(|check| check.verdict == Verdict::Unknown), "{:?}", report.pending());
    let starter = &report.starters[1];
    let star_delta = starter.star_delta.as_ref().unwrap();
    // As etiquetas continuam de onde a primeira partida parou.
    assert_eq!([&starter.tags.contactor, &star_delta.delta, &star_delta.star], ["KM2", "KM3", "KM4"]);
    let mut held = starter.ready();
    held.insert("S3".into());
    let pressed = starter.netlist.settle(&held, &State::default());
    held.remove("S3");
    let star = starter.netlist.settle(&held, &pressed);
    assert_eq!(star.motors["M2"].connection, Connection::Star);
    held.insert(star_delta.elapsed.clone());
    let delta = starter.netlist.settle(&held, &star);
    assert_eq!(delta.motors["M2"].connection, Connection::Delta);
    assert_eq!(delta.motors["M2"].phases, ["L1", "L2", "L3"]);
    assert!(!delta.is_on("KM4") && delta.is_on("KM3"));
}

#[test]
fn star_delta_currents_match_the_hand_calculation() {
    let report = both(STAR_DELTA).unwrap();
    // 7354,99 / (√3 · 380 · 0,85 · 0,89) = 14,772; dividido por √3 = 8,529; por 3 = 4,924.
    near(report.results.circuits[3].current.0, 14.772);
    let texts: Vec<_> = report.results.checks.iter().filter(|c| c.subject == "M2").map(|c| c.text.as_str()).collect();
    assert!(texts.contains(&"Corrente ≤ contator triângulo em AC-3: 8,53 A ≤ 12 A"), "{texts:?}");
    assert!(texts.contains(&"Corrente ≤ contator estrela em AC-3: 4,92 A ≤ 9 A"), "{texts:?}");
    assert!(texts.contains(&"Corrente na faixa do relé térmico: 7 A ≤ 8,53 A ≤ 10 A"), "{texts:?}");
}

#[test]
fn star_delta_needs_its_data_and_the_right_motor() {
    // Motor 220/380 V em rede de 380 V queimaria em triângulo.
    let report = both(&STAR_DELTA.replace(";380;6", ";220;6")).unwrap();
    let failed: Vec<_> = report.pending().into_iter().filter(|c| c.verdict == Verdict::Fail).collect();
    assert_eq!(failed.len(), 1);
    assert!(failed[0].text.contains("em triângulo"));
    let problems = both(&STAR_DELTA.replace(";380;6", ";;")).unwrap_err().join("\n");
    assert!(problems.contains("falta tensão em triângulo") && problems.contains("falta tempo em estrela"), "{problems}");
    let problems = both(&STAR_DELTA.replace("Estrela-triângulo", "Soft starter")).unwrap_err().join("\n");
    assert!(problems.contains("\"Soft starter\" não é direta nem estrela-triângulo"), "{problems}");
}

#[test]
fn star_delta_mistakes_are_caught() {
    let caught = |text: &str, change: &dyn Fn(&mut Netlist)| {
        let failures = sabotage_star_delta(change);
        assert!(failures.iter().any(|f| f.contains(text)), "{text}: {failures:?}");
    };
    assert!(sabotage_star_delta(|_| {}).is_empty());
    // Sem intertravamento, um contator estrela preso leva ao curto.
    caught("preso fechado", &|list| rewire(list, "KM3:A1", "7"));
    // Uma ponta trocada em triângulo deixa um enrolamento com a mesma fase dos dois lados.
    caught("de estrela para triângulo", &|list| {
        rewire(list, "KM3:2", "U2");
        rewire(list, "KM3:4", "W2");
    });
    // A estrela sem um dos polos.
    caught("em estrela", &|list| rewire(list, "KM4:5", "PE"));
    // O contator de rede sem retenção cai na troca.
    caught("de estrela para triângulo", &|list| rewire(list, "KM2:24", "PE"));
    // Triângulo e estrela comandados juntos.
    caught("nunca fecham juntos", &|list| {
        rewire(list, "KM3:A1", "4");
        rewire(list, "KM4:A1", "4");
    });
}

#[test]
fn star_delta_drawing_is_read_back() {
    let report = both(STAR_DELTA).unwrap();
    let starter = &report.starters[1];
    let (power, control) = (starter.draw_power(None, 5), starter.draw_control(None, 4, &[]));
    assert_eq!(sheet::compare(&starter.netlist, &[&power, &control]), [""; 0]);
    for (sheet, other) in [(&power, &control), (&control, &power)] {
        for (i, item) in sheet.items.iter().enumerate() {
            if matches!(item.part, Some(sheet::Part::Net(_))) && matches!(item.shape, sheet::Shape::Line { .. }) {
                let mut broken = sheet.clone();
                broken.items.remove(i);
                assert!(!sheet::compare(&starter.netlist, &[&broken, other]).is_empty(), "fio {i} de {}", sheet.title);
            }
        }
    }
}

#[test]
fn the_drawing_is_read_back_from_its_geometry() {
    let report = example();
    let starter = &report.starters[0];
    let power = starter.draw_power(None, 3);
    let control = starter.draw_control(None, 2, &[]);
    assert_eq!(sheet::compare(&starter.netlist, &[&power, &control]), [""; 0]);
    // Sem um dos fios, o desenho deixa de mostrar o circuito.
    let mut broken = control.clone();
    let wire = |item: &sheet::Item| matches!(item.part, Some(sheet::Part::Net(_))) && matches!(item.shape, sheet::Shape::Line { .. });
    let last = broken.items.iter().rposition(wire).unwrap();
    broken.items.remove(last);
    assert!(!sheet::compare(&starter.netlist, &[&power, &broken]).is_empty());
    // Uma ligação a mais na lista também aparece.
    let mut list = starter.netlist.clone();
    rewire(&mut list, "H1:X2", "5");
    assert!(!sheet::compare(&list, &[&power, &control]).is_empty());
}

#[test]
fn many_circuits_continue_on_the_next_sheet() {
    let mut circuits = CIRCUITS.lines().take(2).collect::<Vec<_>>().join("\n");
    for i in 2..=16 {
        circuits += &format!("\nC{i};Luz;Iluminação;B;100 W;1;10;B;1,5;10");
    }
    let report = Report::new(read(&[PANEL, &circuits]).unwrap(), "hoje");
    assert_eq!(report.sheets.iter().filter(|s| s.title.contains("unifilar")).count(), 3);
    assert!(report.results.checks.iter().all(|check| check.verdict != Verdict::Fail));
}

/// Lido por outra biblioteca, o DXF tem os mesmos fios, símbolos e textos das folhas.
#[test]
fn the_dxf_says_the_same_as_the_sheets() {
    use dxf::{Drawing, entities::EntityType};
    let report = example();
    let text = ars_diagram::dxf::dxf(&report.sheets);
    assert!(text.is_ascii());
    let drawing = Drawing::load(&mut text.as_bytes()).unwrap();
    let on = |layer: &str| drawing.entities().filter(|e| e.common.layer == layer).count();
    let items = || report.sheets.iter().flat_map(|sheet| &sheet.items);
    let wires = items().filter(|i| matches!(i.part, Some(sheet::Part::Net(_)))).count();
    assert_eq!(on("FIOS"), wires);

    let texts = drawing.entities().filter(|e| matches!(e.specific, EntityType::Text(_))).count();
    assert_eq!(texts, items().filter(|i| matches!(i.shape, sheet::Shape::Text { .. })).count());

    // Cada fio, na folha certa e com o y para cima.
    let first = report.sheets[2].items.iter().find_map(|item| match (&item.part, &item.shape) {
        (Some(sheet::Part::Net(_)), sheet::Shape::Line { points, .. }) => Some(points.clone()),
        _ => None,
    });
    let start = first.unwrap()[0];
    let expected = (f64::from(start.0) + 2. * 327., 210. - f64::from(start.1));
    assert!(drawing.entities().any(|e| match &e.specific {
        EntityType::Polyline(line) => line.vertices().next().is_some_and(|v| {
            (v.location.x - expected.0).abs() < 0.001 && (v.location.y - expected.1).abs() < 0.001
        }),
        _ => false,
    }));
    // Todo símbolo inserido tem definição, e nenhuma se repete.
    let mut names: Vec<_> = drawing.blocks().map(|block| block.name.clone()).collect();
    for entity in drawing.entities() {
        if let EntityType::Insert(insert) = &entity.specific {
            assert!(names.contains(&insert.name), "{}", insert.name);
        }
    }
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), count);
}
