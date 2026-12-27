//! O quadro interpretado: circuitos e motor com grandezas de verdade, cada uma com a sua origem.

use crate::{
    source::{Record, Records, Traced},
    units::*,
};

/// Fases que alimentam um circuito.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phases {
    /// Fase e neutro.
    One(usize),
    /// Duas fases, sem neutro.
    Two(usize, usize),
    Three,
}

impl Phases {
    fn parse(text: &str) -> Option<Self> {
        let clean: String = text.to_uppercase().replace(['+', '-', ' ', '/'], "");
        Some(match clean.as_str() {
            "A" | "AN" => Self::One(0),
            "B" | "BN" => Self::One(1),
            "C" | "CN" => Self::One(2),
            "AB" => Self::Two(0, 1),
            "BC" => Self::Two(1, 2),
            "CA" | "AC" => Self::Two(2, 0),
            "ABC" => Self::Three,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::One(phase) => ["A", "B", "C"][phase],
            Self::Two(0, _) => "AB",
            Self::Two(1, _) => "BC",
            Self::Two(..) => "CA",
            Self::Three => "ABC",
        }
    }

    pub fn poles(self) -> usize {
        match self {
            Self::One(_) => 1,
            Self::Two(..) => 2,
            Self::Three => 3,
        }
    }

    /// Condutores do cabo, com neutro (se houver) e proteção.
    pub fn conductors(self) -> &'static str {
        match self {
            Self::One(_) => "F+N+PE",
            Self::Two(..) => "2F+PE",
            Self::Three => "3F+PE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Lighting,
    Outlets,
    Motor,
    Other,
}

#[derive(Clone, Debug)]
pub struct Circuit {
    pub tag: String,
    /// Só escolhe o símbolo.
    pub kind: Kind,
    pub name: Traced<String>,
    pub phases: Traced<Phases>,
    /// Potência ativa. Num motor, é a mecânica, no eixo.
    pub power: Traced<Watts>,
    pub power_factor: Traced<Ratio>,
    pub breaker: Traced<Amperes>,
    pub curve: Traced<String>,
    pub section: Traced<SquareMillimeters>,
    pub length: Traced<Meters>,
    /// Iz, da cópia da norma de quem projeta. Sem ele, essa conferência não é feita.
    pub capacity: Option<Traced<Amperes>>,
    pub motor: Option<Motor>,
}

#[derive(Clone, Debug)]
pub enum Start {
    Direct,
    StarDelta(Box<StarDelta>),
}

/// O que a estrela-triângulo pede além da partida direta.
#[derive(Clone, Debug)]
pub struct StarDelta {
    /// Da placa: a tensão que cada enrolamento suporta. É a menor das duas, como 380 em 380/660 V.
    pub delta_voltage: Traced<Volts>,
    pub delta_contactor: Traced<Amperes>,
    pub star_contactor: Traced<Amperes>,
    /// Ajuste do relé de tempo.
    pub time: Traced<Seconds>,
}

/// Motor de indução trifásico.
#[derive(Clone, Debug)]
pub struct Motor {
    pub tag: String,
    pub start: Start,
    pub efficiency: Traced<Ratio>,
    /// Corrente do contator na categoria AC-3. Na estrela-triângulo, o de rede.
    pub contactor: Traced<Amperes>,
    pub relay_min: Traced<Amperes>,
    pub relay_max: Traced<Amperes>,
    pub control_breaker: Traced<Amperes>,
    pub coil: Traced<Volts>,
}

#[derive(Clone, Debug)]
pub struct Panel {
    pub project: Traced<String>,
    pub client: Traced<String>,
    pub name: Traced<String>,
    /// Tensão entre fases; a de fase é esta dividida por √3.
    pub voltage: Traced<Volts>,
    pub frequency: Traced<Hertz>,
    pub breaker: Traced<Amperes>,
    pub section: Traced<SquareMillimeters>,
    pub max_drop: Traced<Ratio>,
    /// Impressa em destaque no carimbo, como "dados fictícios".
    pub note: Option<Traced<String>>,
    pub circuits: Vec<Circuit>,
    pub ignored: Vec<String>,
}

impl Panel {
    /// Devolve o quadro ou todos os problemas de uma vez, para corrigir a planilha numa passada só.
    pub fn new(records: Records) -> Result<Self, Vec<String>> {
        let mut problems = Vec::new();
        let p = &mut problems;
        let (who, r) = ("Quadro", &records.panel);
        let project = r.text(who, "projeto", p);
        let client = r.text(who, "cliente", p);
        let name = r.text(who, "quadro", p);
        let voltage = r.quantity(who, "tensão entre fases", p);
        let frequency = r.quantity(who, "frequência", p);
        let breaker = r.quantity(who, "disjuntor geral", p);
        let section = r.quantity(who, "seção da entrada", p);
        let max_drop = r.quantity(who, "queda máxima", p);
        let note = r.has("observação").then(|| r.text(who, "observação", p)).flatten();

        if records.circuits.is_empty() {
            p.push("não achei uma tabela de circuitos: ela precisa das colunas Circuito, Potência, Fases...".into());
        }
        let mut motors = Vec::new();
        for (tag, record) in &records.motors {
            let circuit = record.text(tag, "circuito", p);
            let motor = Motor::new(tag, record, p);
            if let Some(circuit) = circuit {
                if !records.circuits.iter().any(|(other, _)| *other == circuit.value) {
                    p.push(format!("{tag}: o circuito {} não existe ({})", circuit.value, circuit.origin));
                }
                motors.push((circuit.value, motor));
            }
        }
        let mut circuits = Vec::new();
        for (tag, record) in &records.circuits {
            let mut its = motors.iter().filter(|(circuit, _)| circuit == tag);
            let motor = its.next().map(|(_, motor)| motor.clone());
            if its.next().is_some() {
                p.push(format!("{tag}: mais de um motor no mesmo circuito ainda não é suportado"));
            }
            let kind = record.has("tipo").then(|| record.text(tag, "tipo", p)).flatten();
            let is_motor = kind.as_ref().is_some_and(|k| k.value.eq_ignore_ascii_case("motor"));
            if is_motor && motor.is_none() {
                p.push(format!("{tag}: é um motor, mas não está na tabela de motores"));
            }
            let kind = match kind.map(|k| k.value.to_lowercase()).as_deref() {
                _ if motor.is_some() => Kind::Motor,
                Some("iluminação" | "iluminacao") => Kind::Lighting,
                Some("tomadas" | "tomada") => Kind::Outlets,
                _ => Kind::Other,
            };
            circuits.extend(Circuit::new(tag, kind, record, motor.flatten(), p));
        }
        let panel = (|| {
            Some(Self {
                project: project?,
                client: client?,
                name: name?,
                voltage: voltage?,
                frequency: frequency?,
                breaker: breaker?,
                section: section?,
                max_drop: max_drop?,
                note,
                circuits,
                ignored: records.ignored,
            })
        })();
        match panel {
            Some(panel) if problems.is_empty() => Ok(panel),
            _ => Err(problems),
        }
    }

    pub fn phase_voltage(&self) -> Volts {
        Volts(self.voltage.value.0 / 3f64.sqrt())
    }

    /// Tensão aplicada à carga do circuito.
    pub fn voltage_of(&self, phases: Phases) -> Volts {
        match phases {
            Phases::One(_) => self.phase_voltage(),
            _ => self.voltage.value,
        }
    }
}

impl Circuit {
    fn new(tag: &str, kind: Kind, r: &Record, motor: Option<Motor>, p: &mut Vec<String>) -> Option<Self> {
        let name = r.text(tag, "descrição", p);
        let phases = r.text(tag, "fases", p).and_then(|text| {
            let value = Phases::parse(&text.value);
            if value.is_none() {
                p.push(format!(
                    "{tag}, fases: \"{}\" não é A, B, C, AB, BC, CA nem ABC ({})",
                    text.value, text.origin
                ));
            }
            Some(Traced { value: value?, origin: text.origin })
        });
        let power = r.quantity(tag, "potência", p);
        let power_factor = r.quantity(tag, "fator de potência", p);
        let breaker = r.quantity(tag, "disjuntor", p);
        let curve = r.text(tag, "curva", p);
        let section = r.quantity(tag, "seção", p);
        let length = r.quantity(tag, "comprimento", p);
        let capacity = r.optional(tag, "capacidade do cabo", p);
        if let (Some(motor), Some(phases)) = (&motor, &phases)
            && phases.value != Phases::Three
        {
            p.push(format!("{}: a partida só está pronta para motor trifásico", motor.tag));
        }
        Some(Self {
            tag: tag.to_owned(),
            kind,
            name: name?,
            phases: phases?,
            power: power?,
            power_factor: power_factor?,
            breaker: breaker?,
            curve: curve?,
            section: section?,
            length: length?,
            capacity,
            motor,
        })
    }
}

impl Motor {
    fn new(tag: &str, r: &Record, p: &mut Vec<String>) -> Option<Self> {
        let kind = r.has("partida").then(|| r.text(tag, "partida", p)).flatten();
        let clean = |text: &str| text.to_lowercase().replace('â', "a").replace(['-', '/', ' '], "");
        let start = match kind.as_ref().map(|kind| clean(&kind.value)).as_deref() {
            None | Some("direta") => Some(Start::Direct),
            Some("estrelatriangulo" | "yd" | "yδ" | "y∆") => {
                let delta_voltage = r.quantity(tag, "tensão em triângulo", p);
                let delta_contactor = r.quantity(tag, "contator triângulo", p);
                let star_contactor = r.quantity(tag, "contator estrela", p);
                let time = r.quantity(tag, "tempo em estrela", p);
                (|| {
                    Some(Start::StarDelta(Box::new(StarDelta {
                        delta_voltage: delta_voltage?,
                        delta_contactor: delta_contactor?,
                        star_contactor: star_contactor?,
                        time: time?,
                    })))
                })()
            }
            Some(_) => {
                let (text, origin) = kind.as_ref().map(|k| (k.value.as_str(), k.origin.to_string())).unwrap_or_default();
                p.push(format!("{tag}, partida: \"{text}\" não é direta nem estrela-triângulo ({origin})"));
                None
            }
        };
        let efficiency = r.quantity(tag, "rendimento", p);
        let contactor = r.quantity(tag, "contator", p);
        let relay_min = r.quantity(tag, "relé mínimo", p);
        let relay_max = r.quantity(tag, "relé máximo", p);
        let control_breaker = r.quantity(tag, "disjuntor do comando", p);
        let coil = r.quantity(tag, "tensão da bobina", p);
        Some(Self {
            tag: tag.to_owned(),
            start: start?,
            efficiency: efficiency?,
            contactor: contactor?,
            relay_min: relay_min?,
            relay_max: relay_max?,
            control_breaker: control_breaker?,
            coil: coil?,
        })
    }
}
