//! O que a estrela-triângulo tem a mais: os contatores de triângulo e estrela, o relé de tempo, o
//! intertravamento e as duas folhas.
//!
//! O contator triângulo é alimentado antes do contator de rede, então rede, triângulo e relé
//! térmico ficam dentro do triângulo, com Ib/√3. As pontas seguem a placa: U1-W2, V1-U2, W1-V2.

use crate::{
    calc::{Check, relay_current, star_current},
    netlist::{Component, Connection, Element, Netlist, State},
    panel::{self, Motor},
    sheet::{Align, P, Rect, Sheet, Tone},
    single_line::{computed, fact},
    starter::{Live, Starter, Tags},
    symbols::{self, TALL},
    units::{Amperes, Seconds, number},
};
use std::collections::BTreeSet;

const POLES: [[&str; 2]; 3] = [["1", "2"], ["3", "4"], ["5", "6"]];
const STARTS: [&str; 3] = ["U1", "V1", "W1"];
/// Ponta final ligada a L1, L2 e L3 em triângulo.
const ENDS: [&str; 3] = ["W2", "U2", "V2"];

#[derive(Clone, Debug)]
pub struct StarDelta {
    pub delta: String,
    pub star: String,
    pub timer: String,
    /// Atuado na simulação quando o tempo ajustado já passou.
    pub elapsed: String,
    pub time: Seconds,
}

impl StarDelta {
    /// Completa a lista que `Starter::new` começou. `contactor` é o número do contator triângulo.
    pub(crate) fn build(list: &mut Netlist, t: &Tags, contactor: usize, n: usize, line: Amperes, data: &panel::StarDelta, motor: &Motor) -> Self {
        let timer = format!("KT{n}");
        let this = Self {
            delta: format!("KM{contactor}"),
            star: format!("KM{}", contactor + 1),
            elapsed: format!("{timer}:tempo"),
            timer,
            time: data.time.value,
        };
        let amperes = |value: Amperes| format!("{} A", number(value.0, 2));
        let mut add = |tag: &str, name: &str, facts| {
            list.components.push(Component { tag: tag.into(), name: name.into(), facts });
        };
        let inside = computed("Corrente em triângulo", amperes(relay_current(motor, line)), "Ib / √3");
        let in_star = computed("Corrente em estrela", amperes(star_current(line)), "Ib / 3");
        add(&this.delta, "Contator triângulo", vec![fact("Corrente em AC-3", &data.delta_contactor), fact("Tensão da bobina", &motor.coil), inside]);
        add(&this.star, "Contator estrela", vec![fact("Corrente em AC-3", &data.star_contactor), fact("Tensão da bobina", &motor.coil), in_star]);
        add(&this.timer, "Relé de tempo", vec![fact("Ajuste", &data.time)]);
        if let Some(motor) = list.components.iter_mut().find(|component| component.tag == t.motor) {
            motor.facts.insert(0, fact("Tensão em triângulo", &data.delta_voltage));
        }

        let mut contact = |tag: &str, by: &str, [from, to]: [&str; 2], normally_open| {
            list.elements.push(Element::Contact { from: format!("{tag}:{from}"), to: format!("{tag}:{to}"), normally_open, by: by.into() });
        };
        for poles in POLES {
            contact(&this.delta, &this.delta, poles, true);
            contact(&this.star, &this.star, poles, true);
        }
        contact(&this.timer, &this.elapsed, ["15", "16"], false);
        contact(&this.timer, &this.elapsed, ["25", "28"], true);
        contact(&this.delta, &this.delta, ["21", "22"], false);
        contact(&this.star, &this.star, ["21", "22"], false);
        contact(&this.star, &this.star, ["13", "14"], true);
        contact(&t.contactor, &t.contactor, ["33", "34"], true);
        for tag in [&this.delta, &this.star] {
            list.elements.push(Element::Load { from: format!("{tag}:A1"), to: format!("{tag}:A2"), tag: tag.clone() });
        }
        list.elements.push(Element::Timer {
            from: format!("{}:A1", this.timer),
            to: format!("{}:A2", this.timer),
            tag: this.timer.clone(),
            elapsed: this.elapsed.clone(),
        });
        let m = &t.motor;
        list.elements.push(Element::OpenMotor {
            tag: m.clone(),
            starts: STARTS.map(|pin| format!("{m}:{pin}")),
            ends: ["U2", "V2", "W2"].map(|pin| format!("{m}:{pin}")),
        });

        let (q, km, ft, qc) = (&t.breaker, &t.contactor, &t.relay, &t.control);
        let (s0, s1, h1, h2) = (&t.stop, &t.start, &t.running, &t.tripped);
        let (kd, ky, kt) = (&this.delta, &this.star, &this.timer);
        let mut net = |name: &str, pins: String| list.net(name, &pins.split(' ').collect::<Vec<_>>());
        for (i, [top, bottom]) in POLES.into_iter().enumerate() {
            let (phase, start, end) = (i + 1, STARTS[i], ENDS[i]);
            let control = if i == 0 { format!(" {qc}:1") } else { String::new() };
            net(&format!("L{phase}"), format!("X:L{phase} {q}:{top}"));
            net(&format!("1L{phase}"), format!("{q}:{bottom} {km}:{top} {kd}:{top}{control}"));
            net(&format!("2L{phase}"), format!("{km}:{bottom} {ft}:{top}"));
            net(start, format!("{ft}:{bottom} {m}:{start}"));
            net(end, format!("{m}:{end} {kd}:{bottom} {ky}:{bottom}"));
        }
        net("Y", format!("{ky}:1 {ky}:3 {ky}:5"));
        net("PE", format!("X:PE {m}:PE"));
        net("N", format!("X:N {km}:A2 {kd}:A2 {ky}:A2 {kt}:A2 {h1}:X2 {h2}:X2"));
        net("1", format!("{qc}:2 {ft}:95 {ft}:97 {km}:33"));
        net("2", format!("{ft}:96 {s0}:11"));
        net("3", format!("{s0}:12 {s1}:13 {km}:13"));
        net("4", format!("{s1}:14 {km}:14 {kt}:A1 {kt}:15 {kt}:25 {ky}:13 {km}:23"));
        net("5", format!("{kt}:16 {kd}:21"));
        net("6", format!("{kd}:22 {ky}:A1"));
        net("7", format!("{kt}:28 {ky}:21"));
        net("8", format!("{ky}:22 {kd}:A1"));
        net("9", format!("{ky}:14 {km}:24 {km}:A1"));
        net("10", format!("{km}:34 {h1}:X1"));
        net("11", format!("{ft}:98 {h2}:X1"));
        this
    }

    /// Parte de `star`, o motor já girando em estrela com os botões soltos.
    pub(crate) fn verify(&self, starter: &Starter, star: &State, check: &mut dyn FnMut(&str, bool)) {
        let (t, list, ready) = (&starter.tags, &starter.netlist, starter.ready());
        let with = |tags: &[&String]| -> BTreeSet<String> { ready.iter().chain(tags.iter().copied()).cloned().collect() };
        let is = |state: &State, connection| state.motors.get(&t.motor).is_some_and(|run| run.connection == connection);
        let on = |state: &State, tags: [bool; 3]| [&t.contactor, &self.delta, &self.star].map(|tag| state.is_on(tag)) == tags;
        let stopped = |state: &State| on(state, [false; 3]) && !state.motors.contains_key(&t.motor);

        let late = with(&[&self.elapsed]);
        let delta = list.settle(&late, star);
        let settled = is(star, Connection::Star) && on(star, [true, false, true]) && on(&delta, [true, true, false]);
        check(&format!("Passado o tempo de {}, vai de estrela para triângulo", self.timer), settled && is(&delta, Connection::Delta));
        let same = star.motors.get(&t.motor).map(|run| run.phases) == delta.motors.get(&t.motor).map(|run| run.phases);
        check("Mesma sequência de fases em estrela e em triângulo", settled && same);
        let stopping = list.settle(&with(&[&self.elapsed, &t.stop]), &delta);
        let tripped = list.settle(&with(&[&self.elapsed, &t.relay]), &delta);
        let stays = |state: &State| stopped(state) && stopped(&list.settle(&ready, state));
        check(&format!("{} e o relé térmico também desligam em triângulo", t.stop), settled && stays(&stopping) && stays(&tripped));
        let again = list.settle(&with(&[&t.start]), &list.settle(&ready, &stopping));
        check("Depois de parar, a nova partida volta à estrela", is(&again, Connection::Star));

        let inputs = [&t.breaker, &t.control, &t.stop, &t.start, &t.relay, &self.elapsed];
        let contactors = [None, Some(&t.contactor), Some(&self.delta), Some(&self.star)];
        let (mut short, mut stuck_short, mut both, mut unstable, mut unexpected) = (false, false, false, false, false);
        let mut cases = 0;
        for stuck in contactors {
            // Só fica preso quem estava fechado. Do repouso, é quem amanheceu colado.
            let rest = list.settle(&stuck.into_iter().cloned().collect(), &State::default());
            for before in [&rest, star, &delta] {
                if stuck.is_some_and(|tag| !before.is_on(tag)) {
                    continue;
                }
                for mask in 0u32..1 << inputs.len() {
                    let chosen = inputs.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, tag)| *tag);
                    let state = list.settle(&chosen.chain(stuck).cloned().collect(), before);
                    if stuck.is_some() {
                        stuck_short |= state.short_circuit();
                        continue;
                    }
                    cases += 1;
                    short |= state.short_circuit();
                    unstable |= state.unstable;
                    both |= state.is_on(&self.star) && state.is_on(&self.delta);
                    unexpected |= state.motors.contains_key(&t.motor) && !state.is_on(&t.contactor);
                }
            }
        }
        check(&format!("Estrela e triângulo nunca fecham juntos nas {cases} combinações"), !both);
        check("Nenhum curto direto, nem com um contator preso fechado", !short && !stuck_short);
        check(&format!("Nenhuma oscilação nas {cases} combinações"), !unstable);
        check("O motor nunca recebe tensão com o contator de rede aberto", !unexpected);
    }

    pub(crate) fn draw_power(&self, starter: &Starter, live: &Live, control_page: usize) -> Sheet {
        let (t, list) = (&starter.tags, &starter.netlist);
        let mut sheet = Sheet::new(format!("Partida estrela-triângulo {} · força", t.motor));
        let s = &mut sheet;
        let main = [50f32, 60., 70.];
        let delta = [94f32, 104., 114.];
        let star = [138f32, 148., 158.];
        let (pe, neutral) = (82., 126.);
        let (q, km, ft) = (30., 62., 84.);
        let (center, r) = (P(60., 126.), 15f32);
        s.component("X", Rect { min: P(44., 12.), max: P(132., 24.) }, |s| {
            for (name, x) in ["L1", "L2", "L3", "PE", "N"].into_iter().zip([main[0], main[1], main[2], pe, neutral]) {
                s.circle(0.3, P(x, 21.), 0.9);
                s.pin(format!("X:{name}"), P(x, 21.9));
                s.text(P(x, 18.), 2.9, Align::Center, Tone::Ink, name);
            }
        });
        for i in 0..3 {
            let (x, phase) = (main[i], i + 1);
            let side = x - center.0;
            let reach = (r * r - side * side).sqrt();
            let (top, bottom) = (center.1 - reach, center.1 + reach);
            // Escalonados para os fios se cruzarem o mínimo.
            let (tap, back) = (56. - 4. * i as f32, 150. + 5. * i as f32);
            s.wire(list, &format!("L{phase}"), 0.45, &[P(x, 21.9), P(x, q)]);
            let feed = format!("1L{phase}");
            s.wire(list, &feed, 0.45, &[P(x, q + TALL), P(x, km)]);
            s.wire(list, &feed, 0.45, &[P(x, tap), P(delta[i], tap), P(delta[i], km)]);
            s.dot(list, &feed, P(x, tap));
            s.wire(list, &format!("2L{phase}"), 0.45, &[P(x, km + TALL), P(x, ft)]);
            s.wire(list, STARTS[i], 0.45, &[P(x, ft + TALL), P(x, top)]);
            s.pin(format!("{}:{}", t.motor, STARTS[i]), P(x, top));
            s.wire(list, ENDS[i], 0.45, &[P(x, bottom), P(x, back), P(star[i], back), P(star[i], km + TALL)]);
            s.wire(list, ENDS[i], 0.45, &[P(delta[i], back), P(delta[i], km + TALL)]);
            s.dot(list, ENDS[i], P(delta[i], back));
            s.pin(format!("{}:{}", t.motor, ENDS[i]), P(x, bottom));
            let (shift, align) = if i == 0 { (-1., Align::Right) } else { (1., Align::Left) };
            s.text(P(x + shift, top - 1.4), 2.2, align, Tone::Soft, STARTS[i]);
            s.text(P(x + shift, bottom + 3.), 2.2, align, Tone::Soft, ENDS[i]);
            s.wire(list, "Y", 0.45, &[P(star[i], km), P(star[i], 57.)]);
        }
        s.wire(list, "Y", 0.45, &[P(star[0], 57.), P(star[2], 57.)]);
        s.dot(list, "Y", P(star[1], 57.));

        let poles = |s: &mut Sheet, tag: &String, name: &str, xs: [f32; 3], y: f32, breaker: bool| {
            let right = xs[0] > 80.;
            let area = Rect { min: P(xs[0] - if right { 4. } else { 28. }, y), max: P(xs[2] + if right { 15. } else { 6. }, y + TALL) };
            s.component(tag, area, |s| {
                for (x, names) in xs.into_iter().zip(POLES) {
                    symbols::contact(s, x, y, true, live.on(tag));
                    match breaker {
                        true => symbols::breaker_mark(s, x, y),
                        false => symbols::contactor_mark(s, x, y),
                    }
                    symbols::pins(s, tag, x, y, names);
                }
                let shift = if live.on(tag) { 0. } else { -1.4 };
                s.dashed(0.25, &[P(xs[0] + shift, y + 6.8), P(xs[2] + shift, y + 6.8)]);
                let (x, align) = if right { (xs[2] + 4., Align::Left) } else { (xs[0] - 8., Align::Right) };
                s.text(P(x, y + 6.5), 3.2, align, Tone::Ink, tag);
                s.text(P(x, y + 10.3), 2.2, align, Tone::Soft, name);
            });
        };
        poles(s, &t.breaker, "disjuntor", main, q, true);
        poles(s, &t.contactor, "rede", main, km, false);
        poles(s, &self.delta, "triângulo", delta, km, false);
        poles(s, &self.star, "estrela", star, km, false);
        s.component(&t.relay, Rect { min: P(22., ft), max: P(76., ft + TALL) }, |s| {
            s.rect(0.45, P(main[0] - 4., ft + 3.), P(main[2] + 5., ft + 11.));
            for (x, names) in main.into_iter().zip(POLES) {
                symbols::heater(s, x, ft);
                symbols::pins(s, &t.relay, x, ft, names);
            }
            s.text(P(42., ft + 6.5), 3.2, Align::Right, Tone::Ink, &t.relay);
            s.text(P(42., ft + 10.3), 2.2, Align::Right, Tone::Soft, "relé térmico");
        });
        s.component(&t.motor, Rect { min: P(center.0 - r, center.1 - r), max: P(center.0 + r, center.1 + r) }, |s| {
            symbols::motor(s, center, r);
            s.pin(format!("{}:PE", t.motor), P(center.0 + r, center.1));
        });
        s.text(P(42., center.1 + 1.), 3.2, Align::Right, Tone::Ink, &t.motor);
        s.wire(list, "PE", 0.45, &[P(pe, 21.9), P(pe, center.1), P(center.0 + r, center.1)]);
        let tap = q + TALL + 2.;
        s.dot(list, "1L1", P(main[0], tap));
        s.wire(list, "1L1", 0.3, &[P(main[0], tap), P(34., tap)]);
        s.off_page("1L1", P(34., tap), P(-1., 0.), &format!("comando, folha {control_page}"));
        s.wire(list, "N", 0.3, &[P(neutral, 21.9), P(neutral, 34.)]);
        s.off_page("N", P(neutral, 34.), P(0., 1.), &format!("comando, folha {control_page}"));
        starter.table(s, 180., 20., &[&t.breaker, &t.contactor, &self.delta, &self.star, &t.relay, &t.motor]);
        s.text(P(180., 88.), 2.9, Align::Left, Tone::Ink, "Ligações do motor");
        for (i, (name, closed, link)) in [
            ("Estrela", [&t.contactor, &self.star], "U2, V2 e W2 unidos"),
            ("Triângulo", [&t.contactor, &self.delta], "U1-W2 em L1, V1-U2 em L2, W1-V2 em L3"),
        ].into_iter().enumerate() {
            let y = 93.5 + 5. * i as f32;
            s.text(P(180., y), 2.5, Align::Left, Tone::Ink, name);
            s.text(P(196., y), 2.5, Align::Left, Tone::Ink, format!("{} + {}", closed[0], closed[1]));
            s.text(P(217., y), 2.5, Align::Left, Tone::Soft, link);
        }
        sheet
    }

    pub(crate) fn draw_control(&self, starter: &Starter, live: &Live, power_page: usize, checks: &[Check]) -> Sheet {
        let (t, list) = (&starter.tags, &starter.netlist);
        let (km, kd, ky, kt) = (&t.contactor, &self.delta, &self.star, &self.timer);
        let mut sheet = Sheet::new(format!("Partida estrela-triângulo {} · comando", t.motor));
        let s = &mut sheet;
        let (time, main, delta, line, hold, run, trip) = (30., 56., 84., 111., 128., 146., 168.);
        let seal = 76.;
        let (top, r1, r2, r3, bus, r4, r5, r6, n) = (39., 42., 60., 78., 97., 101., 119., 139., 160.);
        let down = |s: &mut Sheet, net: &str, x: f32, a: f32, b: f32| s.wire(list, net, 0.3, &[P(x, a), P(x, b)]);

        let feed = 30.;
        s.off_page("1L1", P(feed, 19.), P(0., -1.), &format!("1L1, folha {power_page}"));
        down(s, "1L1", feed, 19., 22.);
        live.control_breaker(s, feed, 22.);
        s.wire(list, "1", 0.3, &[P(feed, 22. + TALL), P(feed, top), P(trip, top), P(trip, r1)]);
        for x in [main, run] {
            s.dot(list, "1", P(x, top));
            down(s, "1", x, top, r1);
        }
        live.thermal(s, main, r1, ["95", "96"], false);
        live.thermal(s, trip, r1, ["97", "98"], true);
        live.auxiliary(s, km, run, r1, ["33", "34"], true);
        down(s, "2", main, r1 + TALL, r2);
        live.button(s, &t.stop, main, r2, ["11", "12"], false, "desliga");
        down(s, "3", main, r2 + TALL, r3);
        s.dot(list, "3", P(main, r3 - 2.));
        s.wire(list, "3", 0.3, &[P(main, r3 - 2.), P(seal, r3 - 2.), P(seal, r3)]);
        live.button(s, &t.start, main, r3, ["13", "14"], true, "liga");
        live.auxiliary(s, km, seal, r3, ["13", "14"], true);

        // Do fio 4 saem o relé de tempo e os três contatores.
        s.wire(list, "4", 0.3, &[P(time, r6), P(time, bus), P(hold, bus), P(hold, r4)]);
        for (x, a, b) in [(main, r3 + TALL, r4), (seal, r3 + TALL, bus), (delta, bus, r4), (line, bus, r4)] {
            down(s, "4", x, a, b);
            s.dot(list, "4", P(x, bus));
        }
        let timed = |s: &mut Sheet, x: f32, names: [&str; 2], open: bool| {
            s.component(kt, symbols::area(x, r4, 15., 6.), |s| {
                symbols::contact(s, x, r4, open, live.on(&self.elapsed) == open);
                symbols::delay_mark(s, x, r4, open);
                symbols::pins(s, kt, x, r4, names);
                s.text(P(x - 6.6, r4 + 7.8), 2.9, Align::Right, Tone::Ink, kt);
            });
        };
        timed(s, main, ["15", "16"], false);
        timed(s, delta, ["25", "28"], true);
        down(s, "5", main, r4 + TALL, r5);
        live.auxiliary(s, kd, main, r5, ["21", "22"], false);
        down(s, "6", main, r5 + TALL, r6);
        down(s, "7", delta, r4 + TALL, r5);
        live.auxiliary(s, ky, delta, r5, ["21", "22"], false);
        down(s, "8", delta, r5 + TALL, r6);
        live.auxiliary(s, ky, line, r4, ["13", "14"], true);
        live.auxiliary(s, km, hold, r4, ["23", "24"], true);
        down(s, "9", line, r4 + TALL, r6);
        s.dot(list, "9", P(line, r5));
        s.wire(list, "9", 0.3, &[P(line, r5), P(hold, r5), P(hold, r4 + TALL)]);

        s.component(kt, symbols::area(time, r6, 9., 18.), |s| {
            live.coil_body(s, kt, time, r6, &format!("{} s", number(self.time.0, 1)));
            symbols::timer_coil(s, time, r6);
        });
        live.coil(s, ky, main, r6, "estrela");
        live.coil(s, kd, delta, r6, "triângulo");
        live.coil(s, km, line, r6, "rede");
        down(s, "10", run, r1 + TALL, r6);
        down(s, "11", trip, r1 + TALL, r6);
        live.lamp(s, &t.running, run, r6, "ligado");
        live.lamp(s, &t.tripped, trip, r6, "atuado");
        s.wire(list, "N", 0.3, &[P(18., n), P(trip, n), P(trip, r6 + TALL)]);
        s.off_page("N", P(18., n), P(-1., 0.), "");
        s.text(P(15., n + 4.), 2.2, Align::Left, Tone::Soft, format!("N, folha {power_page}"));
        for x in [time, main, delta, line, run] {
            down(s, "N", x, r6 + TALL, n);
            s.dot(list, "N", P(x, n));
        }
        let numbers = [
            ("1", 36., top - 1.), ("2", main + 1.5, 59.), ("3", 65., r3 - 3.), ("4", 36., bus - 1.), ("5", main + 1.5, 118.),
            ("6", main + 1.5, 137.), ("7", delta + 1.5, 118.), ("8", delta + 1.5, 137.), ("9", line + 1.5, 137.), ("10", run + 1.5, 90.), ("11", trip + 1.5, 90.),
        ];
        for (name, x, y) in numbers {
            s.text(P(x, y), 2.4, Align::Left, Tone::Ink, name);
        }
        let y = starter.table(s, 188., 16., &[&t.control, kt, &t.stop, &t.start, &t.running, &t.tripped]);
        s.text(P(188., y), 2.1, Align::Left, Tone::Soft, format!("Contatores e relé térmico: folha {power_page}."));
        Starter::checks_list(s, 188., y + 8., checks, "Só continuidade: não simula a pausa na troca nem correntes de curto.");
        sheet
    }
}
