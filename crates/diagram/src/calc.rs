//! As contas. Nenhum número passa por uma LLM: cada resultado sai de uma função com teste e leva
//! junto a fórmula, a substituição, as hipóteses e a célula de onde veio cada dado.

use crate::{
    panel::{Circuit, Motor, Panel, Phases, Start},
    source::Traced,
    units::*,
};

/// Resistividade do cobre recozido padrão (IACS) a 20 °C: 1/58 Ω·mm²/m.
const COPPER_20: f64 = 1. / 58.;
/// Coeficiente de temperatura da resistência do cobre a 20 °C, por °C.
const COPPER_ALPHA: f64 = 0.00393;
/// Temperatura suposta do condutor em carga, em °C.
const CONDUCTOR_TEMPERATURE: f64 = 70.;

/// Uma conta que dá para conferir à mão.
#[derive(Clone, Debug)]
pub struct Calculation {
    pub subject: String,
    pub title: &'static str,
    pub formula: &'static str,
    pub substitution: String,
    pub result: String,
    /// Dado, valor e origem.
    pub inputs: Vec<(&'static str, String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
    /// Falta um dado; dito, nunca suposto.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Check {
    pub subject: String,
    pub text: String,
    pub verdict: Verdict,
}

impl Check {
    pub(crate) fn new(subject: &str, text: String, pass: bool) -> Self {
        let verdict = if pass { Verdict::Pass } else { Verdict::Fail };
        Self { subject: subject.to_owned(), text, verdict }
    }
}

/// I = P / (√3 · V · fp · η), com V entre fases.
pub fn three_phase_current(power: Watts, line: Volts, factor: Ratio, efficiency: Ratio) -> Amperes {
    Amperes(power.0 / (3f64.sqrt() * line.0 * factor.0 * efficiency.0))
}

/// I = P / (V · fp · η), com V aplicada à carga.
pub fn single_phase_current(power: Watts, applied: Volts, factor: Ratio, efficiency: Ratio) -> Amperes {
    Amperes(power.0 / (applied.0 * factor.0 * efficiency.0))
}

/// Resistividade do cobre em Ω·mm²/m numa temperatura em °C.
pub fn copper_resistivity(celsius: f64) -> f64 {
    COPPER_20 * (1. + COPPER_ALPHA * (celsius - 20.))
}

/// ΔV = k · ρ · L · I · fp / S. `k` é √3 no trifásico e 2 quando a corrente vai e volta.
/// Despreza a reatância do cabo.
pub fn voltage_drop(phases: Phases, length: Meters, current: Amperes, factor: Ratio, section: SquareMillimeters) -> Volts {
    let k = if phases == Phases::Three { 3f64.sqrt() } else { 2. };
    Volts(k * copper_resistivity(CONDUCTOR_TEMPERATURE) * length.0 * current.0 * factor.0 / section.0)
}

/// Número complexo, só com o que os fasores precisam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Phasor {
    pub re: f64,
    pub im: f64,
}

impl Phasor {
    const ZERO: Self = Self { re: 0., im: 0. };

    fn polar(size: f64, degrees: f64) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self { re: size * cos, im: size * sin }
    }
    fn plus(self, o: Self) -> Self {
        Self { re: self.re + o.re, im: self.im + o.im }
    }
    fn times(self, k: f64) -> Self {
        Self { re: self.re * k, im: self.im * k }
    }
    fn conj(self) -> Self {
        Self { re: self.re, im: -self.im }
    }
    fn mul(self, o: Self) -> Self {
        Self { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
    fn over(self, o: Self) -> Self {
        self.mul(o.conj()).times(1. / (o.re * o.re + o.im * o.im))
    }
    pub fn size(self) -> f64 {
        self.re.hypot(self.im)
    }
}

/// Correntes do quadro com tudo ligado ao mesmo tempo.
#[derive(Clone, Debug)]
pub struct Totals {
    pub phases: [Amperes; 3],
    pub neutral: Amperes,
    pub active: Watts,
    pub apparent: VoltAmperes,
}

#[derive(Clone, Debug)]
pub struct CircuitResult {
    pub current: Amperes,
    pub drop: Volts,
    pub drop_ratio: Ratio,
}

#[derive(Clone, Debug)]
pub struct Results {
    /// Na ordem de `Panel::circuits`.
    pub circuits: Vec<CircuitResult>,
    pub totals: Totals,
    pub calculations: Vec<Calculation>,
    pub checks: Vec<Check>,
}

pub const ASSUMPTIONS: &[&str] = &[
    "Regime permanente, tensões equilibradas e valor nominal; harmônicas não entram na conta.",
    "Fator de potência indutivo. Total com todas as cargas ligadas ao mesmo tempo, sem fator de demanda.",
    "Queda de tensão com cobre a 70 °C (ρ = 0,0206 Ω·mm²/m), do quadro à carga, sem a reatância do cabo.",
    "Estrela-triângulo: a corrente na estrela é a de regime dividida por 3, com a mesma impedância do motor nas duas ligações.",
    "Na estrela-triângulo, o cabo e a queda valem até a chave; os seis condutores entre ela e o motor não foram dimensionados.",
    "Corrente de partida, curto-circuito, seletividade, agrupamento e temperatura ambiente não foram verificados.",
];

fn efficiency(circuit: &Circuit) -> Ratio {
    circuit.motor.as_ref().map_or(Ratio(1.), |motor| motor.efficiency.value)
}

/// Corrente que passa pelo relé térmico. Na estrela-triângulo ele fica em série com o enrolamento.
pub fn relay_current(motor: &Motor, line: Amperes) -> Amperes {
    match motor.start {
        Start::Direct => line,
        Start::StarDelta(_) => Amperes(line.0 / 3f64.sqrt()),
    }
}

/// Corrente de linha com o motor em estrela: tensão √3 vezes menor no enrolamento, e corrente de
/// linha igual à do enrolamento em vez de √3 vezes maior.
pub fn star_current(line: Amperes) -> Amperes {
    Amperes(line.0 / 3.)
}

/// Potência elétrica absorvida; no motor, a do eixo dividida pelo rendimento.
pub fn absorbed(circuit: &Circuit) -> Watts {
    Watts(circuit.power.value.0 / efficiency(circuit).0)
}

pub fn totals(panel: &Panel) -> Totals {
    let phase = panel.phase_voltage().0;
    let voltages = [0., -120., 120.].map(|angle| Phasor::polar(phase, angle));
    let mut currents = [Phasor::ZERO; 3];
    let mut power = Phasor::ZERO;
    for circuit in &panel.circuits {
        let active = absorbed(circuit).0;
        let factor = circuit.power_factor.value.0;
        let reactive = active * (1. - factor * factor).sqrt() / factor;
        let load = Phasor { re: active, im: reactive };
        power = power.plus(load);
        // S = V · I*, então I = (S / V)*.
        match circuit.phases.value {
            Phases::One(a) => currents[a] = currents[a].plus(load.over(voltages[a]).conj()),
            Phases::Two(a, b) => {
                let across = voltages[a].plus(voltages[b].times(-1.));
                let current = load.over(across).conj();
                currents[a] = currents[a].plus(current);
                currents[b] = currents[b].plus(current.times(-1.));
            }
            Phases::Three => {
                for (current, voltage) in currents.iter_mut().zip(voltages) {
                    *current = current.plus(load.times(1. / 3.).over(voltage).conj());
                }
            }
        }
    }
    let neutral = currents.into_iter().fold(Phasor::ZERO, Phasor::plus);
    Totals {
        phases: currents.map(|current| Amperes(current.size())),
        neutral: Amperes(neutral.size()),
        active: Watts(power.re),
        apparent: VoltAmperes(power.size()),
    }
}

fn input<T: Quantity>(name: &'static str, traced: &Traced<T>) -> (&'static str, String, String) {
    (name, traced.value.show(), traced.origin.to_string())
}

pub fn run(panel: &Panel) -> Results {
    let mut calculations = Vec::new();
    let mut checks = Vec::new();
    let mut circuits = Vec::new();
    for circuit in &panel.circuits {
        let phases = circuit.phases.value;
        let (power, factor) = (circuit.power.value, circuit.power_factor.value);
        let (efficiency, voltage) = (efficiency(circuit), panel.voltage_of(phases));
        let three = phases == Phases::Three;
        let current = match three {
            true => three_phase_current(power, voltage, factor, efficiency),
            false => single_phase_current(power, voltage, factor, efficiency),
        };
        let mut inputs = vec![
            input("P", &circuit.power),
            input("fp", &circuit.power_factor),
            input("V entre fases", &panel.voltage),
        ];
        let motor = circuit.motor.as_ref();
        inputs.extend(motor.map(|motor| input("η", &motor.efficiency)));
        let eta = motor.map_or(String::new(), |m| format!(" · {}", m.efficiency.value.show()));
        calculations.push(Calculation {
            subject: circuit.tag.clone(),
            title: "Corrente de projeto",
            formula: match (three, motor.is_some()) {
                (true, true) => "Ib = P / (√3 · V · fp · η)",
                (true, false) => "Ib = P / (√3 · V · fp)",
                (false, _) => "Ib = P / (V · fp)",
            },
            substitution: format!(
                "{} / ({}{} · {}{eta})",
                number(power.0, 1),
                if three { "√3 · " } else { "" },
                number(voltage.0, 1),
                factor.show(),
            ),
            result: format!("{} A", number(current.0, 2)),
            inputs,
        });

        let (length, section) = (circuit.length.value, circuit.section.value);
        let drop = voltage_drop(phases, length, current, factor, section);
        let drop_ratio = Ratio(drop / voltage);
        calculations.push(Calculation {
            subject: circuit.tag.clone(),
            title: "Queda de tensão",
            formula: match three {
                true => "ΔV = √3 · ρ · L · Ib · fp / S",
                false => "ΔV = 2 · ρ · L · Ib · fp / S",
            },
            substitution: format!(
                "{} · {} · {} · {} · {} / {}",
                if three { "√3" } else { "2" },
                number(copper_resistivity(CONDUCTOR_TEMPERATURE), 4),
                number(length.0, 1),
                number(current.0, 2),
                factor.show(),
                number(section.0, 1),
            ),
            result: format!("{} V ({})", number(drop.0, 2), drop_ratio.percent()),
            inputs: vec![input("L", &circuit.length), input("S", &circuit.section)],
        });

        let tag = circuit.tag.as_str();
        let breaker = circuit.breaker.value;
        checks.push(Check::new(
            tag,
            format!("Ib ≤ In do disjuntor: {} A ≤ {}", number(current.0, 2), breaker.show()),
            current <= breaker,
        ));
        checks.push(match &circuit.capacity {
            Some(capacity) => Check::new(
                tag,
                format!("In ≤ Iz do cabo: {} ≤ {}", breaker.show(), capacity.value.show()),
                breaker <= capacity.value,
            ),
            None => Check {
                subject: tag.to_owned(),
                text: "In ≤ Iz do cabo: falta a capacidade do cabo na planilha".into(),
                verdict: Verdict::Unknown,
            },
        });
        checks.push(Check::new(
            tag,
            format!("Queda de tensão: {} ≤ {}", drop_ratio.percent(), panel.max_drop.value.percent()),
            drop_ratio <= panel.max_drop.value,
        ));
        if let Some(motor) = motor {
            let inside = relay_current(motor, current);
            let shown = number(inside.0, 2);
            let (low, high) = (motor.relay_min.value, motor.relay_max.value);
            let mut limit = |name: &str, current: Amperes, limit: Amperes| {
                let text = format!("{name}: {} A ≤ {}", number(current.0, 2), limit.show());
                checks.push(Check::new(&motor.tag, text, current <= limit));
            };
            match &motor.start {
                Start::Direct => limit("Corrente ≤ contator em AC-3", current, motor.contactor.value),
                Start::StarDelta(data) => {
                    let star = star_current(current);
                    limit("Corrente ≤ contator de rede em AC-3", inside, motor.contactor.value);
                    limit("Corrente ≤ contator triângulo em AC-3", inside, data.delta_contactor.value);
                    limit("Corrente ≤ contator estrela em AC-3", star, data.star_contactor.value);
                    checks.push(Check::new(
                        &motor.tag,
                        format!("Tensão do motor em triângulo é a da rede: {} e {}", data.delta_voltage.value.show(), voltage.show()),
                        (data.delta_voltage.value / voltage - 1.).abs() < 0.02,
                    ));
                    let from = |value: Amperes| vec![("Ib", format!("{} A", number(value.0, 2)), format!("corrente de projeto de {}", circuit.tag))];
                    for (title, formula, by, result) in [
                        ("Corrente em triângulo", "I = Ib / √3", "√3", inside),
                        ("Corrente em estrela", "I = Ib / 3", "3", star),
                    ] {
                        calculations.push(Calculation {
                            subject: motor.tag.clone(),
                            title,
                            formula,
                            substitution: format!("{} / {by}", number(current.0, 2)),
                            result: format!("{} A", number(result.0, 2)),
                            inputs: from(current),
                        });
                    }
                }
            }
            checks.push(Check::new(
                &motor.tag,
                format!("Corrente na faixa do relé térmico: {} ≤ {shown} A ≤ {}", low.show(), high.show()),
                low <= inside && inside <= high,
            ));
            // O comando sai de uma fase e do neutro.
            let control = panel.phase_voltage();
            checks.push(Check::new(
                &motor.tag,
                format!("Bobina para a tensão do comando: {} e {}", motor.coil.value.show(), Volts(control.0.round()).show()),
                (motor.coil.value.0 / control.0 - 1.).abs() < 0.02,
            ));
        }
        circuits.push(CircuitResult { current, drop, drop_ratio });
    }
    let totals = totals(panel);
    let worst = totals.phases.iter().fold(0f64, |worst, phase| worst.max(phase.0));
    checks.push(Check::new(
        "Quadro",
        format!("Maior fase ≤ In do disjuntor geral: {} A ≤ {}", number(worst, 2), panel.breaker.value.show()),
        worst <= panel.breaker.value.0,
    ));
    Results { circuits, totals, calculations, checks }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64, tolerance: f64) {
        assert!((a - b).abs() < tolerance, "{a} ≠ {b}");
    }

    #[test]
    fn the_example_from_the_debate() {
        // 30 kW, 380 V, fp 0,92: 49,5 A.
        let current = three_phase_current(Watts(30e3), Volts(380.), Ratio(0.92), Ratio(1.));
        near(current.0, 49.54, 0.01);
    }

    #[test]
    fn copper_and_voltage_drop() {
        near(copper_resistivity(20.), 0.017241, 1e-6);
        near(copper_resistivity(70.), 0.020629, 1e-6);
        // 2 · 0,020629 · 25 m · 10 A / 2,5 mm² = 4,126 V
        let args = (Meters(25.), Amperes(10.), Ratio(1.), SquareMillimeters(2.5));
        near(voltage_drop(Phases::One(0), args.0, args.1, args.2, args.3).0, 4.126, 1e-3);
        near(voltage_drop(Phases::Three, args.0, args.1, args.2, args.3).0, 3.573, 1e-3);
    }

    #[test]
    fn phasors() {
        let a = Phasor::polar(10., 30.);
        let b = Phasor::polar(2., -15.);
        let quotient = a.over(b);
        near(quotient.size(), 5., 1e-9);
        near(quotient.im.atan2(quotient.re).to_degrees(), 45., 1e-9);
    }
}
