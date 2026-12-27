//! Partida direta de um motor trifásico: a lista de ligações, as folhas de força e de comando, e
//! a conferência, que liga e desliga o circuito em todas as situações antes de alguém montá-lo.

use crate::{
    calc::{Check, Results},
    netlist::{Component, Element, Netlist, State},
    panel::Panel,
    sheet::{Align, P, Rect, Sheet, Tone},
    single_line::{breaker_tag, computed, fact},
    symbols::{self, TALL},
    units::number,
};
use std::collections::BTreeSet;

/// Etiquetas dos componentes de uma partida.
#[derive(Clone, Debug)]
pub struct Tags {
    pub motor: String,
    /// O mesmo disjuntor do unifilar.
    pub breaker: String,
    pub contactor: String,
    pub relay: String,
    pub control: String,
    pub stop: String,
    pub start: String,
    pub running: String,
    pub tripped: String,
}

/// Uma partida e tudo o que se sabe dela.
#[derive(Clone, Debug)]
pub struct Starter {
    pub tags: Tags,
    pub netlist: Netlist,
}

impl Starter {
    /// `circuit` é o índice do circuito e `number` conta as partidas a partir de zero.
    pub fn new(panel: &Panel, results: &Results, circuit: usize, number_: usize) -> Option<Self> {
        let data = &panel.circuits[circuit];
        let motor = data.motor.as_ref()?;
        let n = number_ + 1;
        let tags = Tags {
            motor: motor.tag.clone(),
            breaker: breaker_tag(circuit),
            contactor: format!("KM{n}"),
            relay: format!("FT{n}"),
            control: format!("QC{n}"),
            stop: format!("S{}", 2 * n - 2),
            start: format!("S{}", 2 * n - 1),
            running: format!("H{}", 2 * n - 1),
            tripped: format!("H{}", 2 * n),
        };
        let current = computed(
            "Corrente do motor",
            format!("{} A", number(results.circuits[circuit].current.0, 2)),
            "Ib, na memória de cálculo",
        );
        let mut list = Netlist::default();
        let mut add = |tag: &str, name: &str, facts| {
            list.components.push(Component { tag: tag.into(), name: name.into(), facts });
        };
        add("X", "Alimentação", vec![fact("Tensão entre fases", &panel.voltage), fact("Frequência", &panel.frequency)]);
        add(&tags.breaker, "Disjuntor do motor", vec![fact("Corrente nominal", &data.breaker), current.clone()]);
        add(&tags.contactor, "Contator", vec![fact("Corrente em AC-3", &motor.contactor), fact("Tensão da bobina", &motor.coil), current.clone()]);
        add(&tags.relay, "Relé térmico", vec![fact("Ajuste mínimo", &motor.relay_min), fact("Ajuste máximo", &motor.relay_max), computed("Ajustar em", format!("{} A", number(results.circuits[circuit].current.0, 2)), "corrente do motor")]);
        add(&motor.tag, "Motor trifásico", vec![fact("Potência no eixo", &data.power), fact("Rendimento", &motor.efficiency), fact("Fator de potência", &data.power_factor), current]);
        add(&tags.control, "Disjuntor do comando", vec![fact("Corrente nominal", &motor.control_breaker)]);
        add(&tags.stop, "Botão desliga (NF)", vec![]);
        add(&tags.start, "Botão liga (NA)", vec![]);
        add(&tags.running, "Sinaleiro: ligado", vec![]);
        add(&tags.tripped, "Sinaleiro: relé atuado", vec![]);

        let t = &tags;
        for (pin, potential) in [("L1", "L1"), ("L2", "L2"), ("L3", "L3"), ("N", "N"), ("PE", "PE")] {
            list.sources.push((format!("X:{pin}"), potential));
        }
        let mut contact = |tag: &str, by: &str, from: &str, to: &str, normally_open| {
            list.elements.push(Element::Contact { from: format!("{tag}:{from}"), to: format!("{tag}:{to}"), normally_open, by: by.into() });
        };
        for (from, to) in [("1", "2"), ("3", "4"), ("5", "6")] {
            contact(&t.breaker, &t.breaker, from, to, true);
            contact(&t.contactor, &t.contactor, from, to, true);
            // O elemento térmico conduz sempre; quem desliga é o contato 95-96.
            contact(&t.relay, "", from, to, false);
        }
        contact(&t.control, &t.control, "1", "2", true);
        contact(&t.relay, &t.relay, "95", "96", false);
        contact(&t.relay, &t.relay, "97", "98", true);
        contact(&t.stop, &t.stop, "11", "12", false);
        contact(&t.start, &t.start, "13", "14", true);
        contact(&t.contactor, &t.contactor, "13", "14", true);
        contact(&t.contactor, &t.contactor, "23", "24", true);
        for (tag, from, to) in [(&t.contactor, "A1", "A2"), (&t.running, "X1", "X2"), (&t.tripped, "X1", "X2")] {
            list.elements.push(Element::Load { from: format!("{tag}:{from}"), to: format!("{tag}:{to}"), tag: tag.clone() });
        }
        let m = &t.motor;
        list.elements.push(Element::Motor { tag: m.clone(), terminals: ["U", "V", "W"].map(|pin| format!("{m}:{pin}")) });

        let (q, km, ft, qc) = (&t.breaker, &t.contactor, &t.relay, &t.control);
        let (s0, s1, h1, h2) = (&t.stop, &t.start, &t.running, &t.tripped);
        let mut net = |name: &str, pins: &[String]| {
            let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
            list.net(name, &pins);
        };
        for (i, (pole, load)) in [("1", "2"), ("3", "4"), ("5", "6")].into_iter().zip(["U", "V", "W"]).enumerate() {
            let phase = i + 1;
            net(&format!("L{phase}"), &[format!("X:L{phase}"), format!("{q}:{}", pole.0)]);
            let mut pins = vec![format!("{q}:{}", pole.1), format!("{km}:{}", pole.0)];
            if i == 0 {
                pins.push(format!("{qc}:1"));
            }
            net(&format!("1L{phase}"), &pins);
            net(&format!("2L{phase}"), &[format!("{km}:{}", pole.1), format!("{ft}:{}", pole.0)]);
            net(load, &[format!("{ft}:{}", pole.1), format!("{m}:{load}")]);
        }
        net("PE", &["X:PE".into(), format!("{m}:PE")]);
        net("N", &["X:N".into(), format!("{km}:A2"), format!("{h1}:X2"), format!("{h2}:X2")]);
        net("1", &[format!("{qc}:2"), format!("{ft}:95"), format!("{ft}:97"), format!("{km}:23")]);
        net("2", &[format!("{ft}:96"), format!("{s0}:11")]);
        net("3", &[format!("{s0}:12"), format!("{s1}:13"), format!("{km}:13")]);
        net("4", &[format!("{s1}:14"), format!("{km}:14"), format!("{km}:A1")]);
        net("5", &[format!("{km}:24"), format!("{h1}:X1")]);
        net("6", &[format!("{ft}:98"), format!("{h2}:X1")]);
        Some(Self { tags, netlist: list })
    }

    /// Disjuntores ligados e nenhum botão apertado.
    pub fn ready(&self) -> BTreeSet<String> {
        [&self.tags.breaker, &self.tags.control].into_iter().cloned().collect()
    }

    /// Faz o que um eletricista faria na bancada, e depois varre todas as combinações.
    pub fn verify(&self) -> Vec<Check> {
        let t = &self.tags;
        let list = &self.netlist;
        let ready = self.ready();
        let with = |tags: &[&String]| -> BTreeSet<String> { ready.iter().chain(tags.iter().copied()).cloned().collect() };
        let without = |tag: &String| -> BTreeSet<String> { ready.iter().filter(|other| *other != tag).cloned().collect() };
        let runs = |state: &State| {
            state.is_on(&t.contactor)
                && state.motors.get(&t.motor).is_some_and(|p| p[0] != p[1] && p[1] != p[2] && p[0] != p[2])
        };
        let stopped = |state: &State| !state.is_on(&t.contactor) && !state.motors.contains_key(&t.motor);

        let mut checks = Vec::new();
        let mut check = |text: &str, pass: bool| checks.push(Check::new(&t.motor, text.to_owned(), pass));
        check("Todo borne está em exatamente uma ligação", list.loose_pins().is_empty());
        let idle = list.settle(&ready, &State::default());
        check("Energizar os disjuntores não parte o motor", stopped(&idle));
        let pressed = list.settle(&with(&[&t.start]), &idle);
        check(&format!("Apertar {} liga o motor com três fases distintas", t.start), runs(&pressed));
        let running = list.settle(&ready, &pressed);
        check(&format!("Soltar {} mantém ligado (selo)", t.start), runs(&running) && running.is_on(&t.running));
        let stopping = list.settle(&with(&[&t.stop]), &running);
        let after = list.settle(&ready, &stopping);
        check(&format!("Apertar {} desliga, e soltar não religa", t.stop), stopped(&stopping) && stopped(&after) && runs(&running));
        let both = list.settle(&with(&[&t.stop, &t.start]), &running);
        check("Com os dois botões apertados, desligar vence", stopped(&both));
        let tripped = list.settle(&with(&[&t.relay]), &running);
        let reset = list.settle(&ready, &tripped);
        check(&format!("O relé térmico desliga o motor e acende {}", t.tripped), stopped(&tripped) && tripped.is_on(&t.tripped));
        check("Rearmar o relé térmico não religa sozinho", stopped(&reset));
        let outage = [&t.breaker, &t.control].iter().all(|tag| {
            let off = list.settle(&without(tag), &running);
            !off.is_on(&t.contactor) && stopped(&list.settle(&ready, &off))
        });
        check("Faltar energia e voltar não religa sozinho", outage);

        let inputs = [&t.breaker, &t.control, &t.stop, &t.start, &t.relay];
        let (mut short, mut unstable, mut unexpected) = (false, false, false);
        for before in [&State::default(), &running] {
            for mask in 0u32..1 << inputs.len() {
                let chosen = inputs.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1);
                let held = chosen.map(|(_, tag)| (*tag).clone()).collect();
                let state = list.settle(&held, before);
                short |= state.short_circuit();
                unstable |= state.unstable;
                unexpected |= state.motors.contains_key(&t.motor) && !state.is_on(&t.contactor);
            }
        }
        let cases = 2 << inputs.len();
        check(&format!("Nenhum curto direto nas {cases} combinações"), !short);
        check(&format!("Nenhuma oscilação nas {cases} combinações"), !unstable);
        check("O motor nunca recebe tensão com o contator aberto", !unexpected);
        checks
    }

    fn table(&self, sheet: &mut Sheet, x: f32, y: f32, tags: &[&String]) {
        sheet.text(P(x, y), 2.9, Align::Left, Tone::Ink, "Componentes");
        let mut y = y + 5.5;
        for tag in tags {
            let Some(component) = self.netlist.component(tag) else { continue };
            sheet.text(P(x, y), 2.5, Align::Left, Tone::Ink, *tag);
            sheet.text(P(x + 14., y), 2.5, Align::Left, Tone::Ink, &component.name);
            let own = component.facts.iter().filter(|fact| !fact.origin.starts_with("calc")).take(3);
            let facts: Vec<_> = own.map(|fact| format!("{}: {}", fact.name, fact.value)).collect();
            if !facts.is_empty() {
                y += 3.6;
                sheet.text(P(x + 14., y), 2.1, Align::Left, Tone::Soft, facts.join(" · "));
            }
            sheet.soft_line(0.1, &[P(x, y + 1.5), P(285., y + 1.5)]);
            y += 5.4;
        }
    }

    pub fn draw_power(&self, state: Option<&State>, control_page: usize) -> Sheet {
        let t = &self.tags;
        let list = &self.netlist;
        let on = |tag: &str| state.is_some_and(|state| state.is_on(tag));
        let mut sheet = Sheet::new(format!("Partida direta {} · força", t.motor));
        let s = &mut sheet;
        let xs = [72., 84., 96.];
        let poles = [["1", "2"], ["3", "4"], ["5", "6"]];
        let (pe, neutral) = (118., 130.);
        let center = P(84., 142.);
        let r = 15f32;
        s.component("X", Rect { min: P(66., 12.), max: P(136., 24.) }, |s| {
            for (name, x) in ["L1", "L2", "L3", "PE", "N"].into_iter().zip([xs[0], xs[1], xs[2], pe, neutral]) {
                s.circle(0.3, P(x, 21.), 0.9);
                s.pin(format!("X:{name}"), P(x, 21.9));
                s.text(P(x, 18.), 2.9, Align::Center, Tone::Ink, name);
            }
        });
        let (q, km, ft) = (32., 62., 92.);
        for (i, x) in xs.into_iter().enumerate() {
            let phase = i + 1;
            let side = (i as f32 - 1.) * 12.;
            let end = center.1 - (r * r - side * side).sqrt();
            s.wire(list, &format!("L{phase}"), 0.45, &[P(x, 21.9), P(x, q)]);
            s.wire(list, &format!("1L{phase}"), 0.45, &[P(x, q + TALL), P(x, km)]);
            s.wire(list, &format!("2L{phase}"), 0.45, &[P(x, km + TALL), P(x, ft)]);
            s.wire(list, ["U", "V", "W"][i], 0.45, &[P(x, ft + TALL), P(x, end)]);
            s.pin(format!("{}:{}", t.motor, ["U", "V", "W"][i]), P(x, end));
            let (shift, align) = if i == 0 { (-1., Align::Right) } else { (1., Align::Left) };
            s.text(P(x + shift, end - 1.4), 2.2, align, Tone::Soft, ["U", "V", "W"][i]);
        }
        let label = |s: &mut Sheet, y: f32, tag: &str, name: &str| {
            s.text(P(62., y + 6.5), 3.2, Align::Right, Tone::Ink, tag);
            s.text(P(62., y + 10.3), 2.2, Align::Right, Tone::Soft, name);
        };
        let linked = |s: &mut Sheet, y: f32, closed: bool| {
            let shift = if closed { 0. } else { -1.4 };
            s.dashed(0.25, &[P(xs[0] + shift, y + 6.8), P(xs[2] + shift, y + 6.8)]);
        };
        let wide = |y: f32| Rect { min: P(36., y), max: P(102., y + TALL) };
        s.component(&t.breaker, wide(q), |s| {
            for (x, names) in xs.into_iter().zip(poles) {
                symbols::contact(s, x, q, true, on(&t.breaker));
                symbols::breaker_mark(s, x, q);
                symbols::pins(s, &t.breaker, x, q, names);
            }
            linked(s, q, on(&t.breaker));
            label(s, q, &t.breaker, "disjuntor");
        });
        s.component(&t.contactor, wide(km), |s| {
            for (x, names) in xs.into_iter().zip(poles) {
                symbols::contact(s, x, km, true, on(&t.contactor));
                symbols::contactor_mark(s, x, km);
                symbols::pins(s, &t.contactor, x, km, names);
            }
            linked(s, km, on(&t.contactor));
            label(s, km, &t.contactor, "contator");
        });
        s.component(&t.relay, wide(ft), |s| {
            s.rect(0.45, P(xs[0] - 4., ft + 3.), P(xs[2] + 5., ft + 11.));
            for (x, names) in xs.into_iter().zip(poles) {
                symbols::heater(s, x, ft);
                symbols::pins(s, &t.relay, x, ft, names);
            }
            label(s, ft, &t.relay, "relé térmico");
        });
        s.component(&t.motor, Rect { min: P(center.0 - r, center.1 - r), max: P(center.0 + r, center.1 + r) }, |s| {
            symbols::motor(s, center, r);
            s.pin(format!("{}:PE", t.motor), P(center.0 + r, center.1));
        });
        s.text(P(62., center.1 + 1.), 3.2, Align::Right, Tone::Ink, &t.motor);
        s.wire(list, "PE", 0.45, &[P(pe, 21.9), P(pe, center.1), P(center.0 + r, center.1)]);
        let tap = q + TALL + 8.;
        s.dot(list, "1L1", P(xs[0], tap));
        s.wire(list, "1L1", 0.3, &[P(xs[0], tap), P(46., tap)]);
        s.off_page("1L1", P(46., tap), P(-1., 0.), &format!("comando, folha {control_page}"));
        s.wire(list, "N", 0.3, &[P(neutral, 21.9), P(neutral, 34.)]);
        s.off_page("N", P(neutral, 34.), P(0., 1.), &format!("comando, folha {control_page}"));
        self.table(s, 176., 20., &[&t.breaker, &t.contactor, &t.relay, &t.motor]);
        sheet
    }

    pub fn draw_control(&self, state: Option<&State>, power_page: usize, checks: &[Check]) -> Sheet {
        let t = &self.tags;
        let list = &self.netlist;
        let on = |tag: &str| state.is_some_and(|state| state.is_on(tag));
        let mut sheet = Sheet::new(format!("Partida direta {} · comando", t.motor));
        let s = &mut sheet;
        let (feed, main, seal, run, trip) = (28., 58., 82., 112., 146.);
        let (top, n) = (46., 160.);
        let (r1, r2, r3, r4) = (52., 76., 102., 134.);

        let button = |s: &mut Sheet, tag: &str, x: f32, y: f32, names: [&str; 2], open: bool, name: &str| {
            s.component(tag, symbols::area(x, y, 17., 6.), |s| {
                symbols::contact(s, x, y, open, on(tag) == open);
                symbols::push_button(s, x, y, open);
                symbols::pins(s, tag, x, y, names);
                s.text(P(x - 9., y + 6.6), 2.9, Align::Right, Tone::Ink, tag);
                s.text(P(x - 9., y + 9.8), 2.1, Align::Right, Tone::Soft, name);
            });
        };
        let thermal = |s: &mut Sheet, x: f32, y: f32, names: [&str; 2], open: bool| {
            s.component(&t.relay, symbols::area(x, y, 17., 6.), |s| {
                symbols::contact(s, x, y, open, on(&t.relay) == open);
                symbols::thermal_mark(s, x, y, open);
                symbols::pins(s, &t.relay, x, y, names);
                s.text(P(x - 9.6, y + 7.8), 2.9, Align::Right, Tone::Ink, &t.relay);
            });
        };
        let auxiliary = |s: &mut Sheet, x: f32, y: f32, names: [&str; 2]| {
            s.component(&t.contactor, symbols::area(x, y, 12., 6.), |s| {
                symbols::contact(s, x, y, true, on(&t.contactor));
                symbols::pins(s, &t.contactor, x, y, names);
                s.text(P(x - 4., y + 7.8), 2.9, Align::Right, Tone::Ink, &t.contactor);
            });
        };
        let lamp = |s: &mut Sheet, tag: &str, x: f32, name: &str| {
            s.component(tag, symbols::area(x, r4, 5., 16.), |s| {
                if on(tag) {
                    s.fill(crate::sheet::arc(P(x, r4 + 7.), 3., 0., 360.), Tone::Good);
                }
                symbols::lamp(s, x, r4);
                symbols::pins(s, tag, x, r4, ["X1", "X2"]);
                s.text(P(x + 4.5, r4 + 7.), 2.9, Align::Left, Tone::Ink, tag);
                s.text(P(x + 4.5, r4 + 10.2), 2.1, Align::Left, Tone::Soft, name);
            });
        };

        s.off_page("1L1", P(feed, 19.), P(0., -1.), &format!("1L1, folha {power_page}"));
        s.wire(list, "1L1", 0.3, &[P(feed, 19.), P(feed, 24.)]);
        s.component(&t.control, symbols::area(feed, 24., 5., 14.), |s| {
            symbols::contact(s, feed, 24., true, on(&t.control));
            symbols::breaker_mark(s, feed, 24.);
            symbols::pins(s, &t.control, feed, 24., ["1", "2"]);
            s.text(P(feed + 4., 31.8), 2.9, Align::Left, Tone::Ink, &t.control);
        });
        s.wire(list, "1", 0.3, &[P(feed, 24. + TALL), P(feed, top), P(trip, top), P(trip, r1)]);
        for x in [main, run] {
            s.dot(list, "1", P(x, top));
            s.wire(list, "1", 0.3, &[P(x, top), P(x, r1)]);
        }
        thermal(s, main, r1, ["95", "96"], false);
        thermal(s, trip, r1, ["97", "98"], true);
        auxiliary(s, run, r1, ["23", "24"]);
        s.wire(list, "2", 0.3, &[P(main, r1 + TALL), P(main, r2)]);
        button(s, &t.stop, main, r2, ["11", "12"], false, "desliga");
        let (upper, lower) = (r2 + TALL + 6., r3 + TALL + 6.);
        s.wire(list, "3", 0.3, &[P(main, r2 + TALL), P(main, r3)]);
        s.dot(list, "3", P(main, upper));
        s.wire(list, "3", 0.3, &[P(main, upper), P(seal, upper), P(seal, r3)]);
        button(s, &t.start, main, r3, ["13", "14"], true, "liga");
        auxiliary(s, seal, r3, ["13", "14"]);
        s.wire(list, "4", 0.3, &[P(main, r3 + TALL), P(main, r4)]);
        s.dot(list, "4", P(main, lower));
        s.wire(list, "4", 0.3, &[P(main, lower), P(seal, lower), P(seal, r3 + TALL)]);
        s.component(&t.contactor, symbols::area(main, r4, 6., 18.), |s| {
            if on(&t.contactor) {
                s.fill(vec![P(main - 5., r4 + 4.2), P(main + 5., r4 + 4.2), P(main + 5., r4 + 9.8), P(main - 5., r4 + 9.8)], Tone::Good);
            }
            symbols::coil(s, main, r4);
            symbols::pins(s, &t.contactor, main, r4, ["A1", "A2"]);
            s.text(P(main + 6.5, r4 + 7.), 2.9, Align::Left, Tone::Ink, &t.contactor);
            s.text(P(main + 6.5, r4 + 10.4), 2.1, Align::Left, Tone::Soft, format!("polos: folha {power_page}"));
        });
        s.wire(list, "5", 0.3, &[P(run, r1 + TALL), P(run, r4)]);
        s.wire(list, "6", 0.3, &[P(trip, r1 + TALL), P(trip, r4)]);
        lamp(s, &t.running, run, "ligado");
        lamp(s, &t.tripped, trip, "relé atuado");
        s.wire(list, "N", 0.3, &[P(feed, n), P(trip, n), P(trip, r4 + TALL)]);
        s.off_page("N", P(feed, n), P(-1., 0.), "");
        s.text(P(feed, n + 4.), 2.2, Align::Left, Tone::Soft, format!("N, folha {power_page}"));
        for x in [main, run] {
            s.wire(list, "N", 0.3, &[P(x, r4 + TALL), P(x, n)]);
            s.dot(list, "N", P(x, n));
        }
        // Números dos condutores.
        for (name, at) in [("1", P(40., top)), ("2", P(main + 1.5, 72.)), ("3", P(main + 1.5, 94.)), ("4", P(main + 1.5, 129.5)), ("5", P(run + 1.5, 100.)), ("6", P(trip + 1.5, 100.))] {
            s.text(P(at.0, at.1 - 1.), 2.4, Align::Left, Tone::Ink, name);
        }
        self.table(s, 186., 20., &[&t.control, &t.contactor, &t.relay, &t.stop, &t.start, &t.running, &t.tripped]);
        s.text(P(186., 88.), 2.9, Align::Left, Tone::Ink, "Conferência do circuito, por simulação");
        for (i, check) in checks.iter().enumerate() {
            let y = 93.5 + 5. * i as f32;
            crate::report::mark(s, P(186., y), check.verdict);
            s.text(P(191., y), 2.4, Align::Left, Tone::Ink, &check.text);
        }
        s.text(P(186., 96. + 5. * checks.len() as f32), 2.1, Align::Left, Tone::Soft, "Só continuidade: não simula tempos nem correntes de curto.");
        sheet
    }
}
