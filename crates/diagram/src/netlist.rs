//! Componentes e ligações, sem nenhuma posição. O desenho é uma visão disto, e a simulação lê
//! exatamente a mesma lista.

use std::collections::{BTreeMap, BTreeSet};

/// Um dado mostrado ao tocar no componente.
#[derive(Clone, Debug)]
pub struct Fact {
    pub name: String,
    pub value: String,
    /// Célula da planilha, ou como foi calculado.
    pub origin: String,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub tag: String,
    pub name: String,
    pub facts: Vec<Fact>,
}

/// O que existe entre dois bornes, para a simulação.
#[derive(Clone, Debug)]
pub enum Element {
    /// Fecha ou abre conforme `by` (um botão, um relé, um disjuntor) está atuado.
    Contact { from: String, to: String, normally_open: bool, by: String },
    /// Bobina ou lâmpada: atua `tag` quando recebe tensão. Não une os dois lados.
    Load { from: String, to: String, tag: String },
    /// Bobina de um relé de tempo. Atua `tag` como `Load`; os contatos seguem `elapsed`, que só
    /// vale enquanto a bobina está energizada. Quem conta o tempo é quem simula.
    Timer { from: String, to: String, tag: String, elapsed: String },
    /// Motor com três bornes: a ligação interna já veio feita.
    Motor { tag: String, terminals: [String; 3] },
    /// Motor com as duas pontas de cada enrolamento acessíveis: U1/U2, V1/V2, W1/W2.
    OpenMotor { tag: String, starts: [String; 3], ends: [String; 3] },
}

/// Como os enrolamentos estão recebendo tensão.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Direct,
    /// Pontas finais unidas entre si, sem fase nenhuma.
    Star,
    /// Cada enrolamento entre duas fases.
    Delta,
    /// Recebe tensão, mas não gira como devia: falta fase, fase repetida ou ligação incompleta.
    Faulty,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub connection: Connection,
    /// Fases em U, V e W (ou U1, V1 e W1); vazio onde não chega nenhuma.
    pub phases: [&'static str; 3],
}

impl Run {
    fn direct(phases: [Option<&'static str>; 3]) -> Option<Self> {
        let [Some(u), Some(v), Some(w)] = phases else { return None };
        let connection = if distinct([u, v, w]) { Connection::Direct } else { Connection::Faulty };
        Some(Self { connection, phases: [u, v, w] })
    }

    /// `ends` traz, de cada ponta final, a fase que chega e o ponto elétrico em que ela está.
    fn open(starts: [Option<&'static str>; 3], ends: [(Option<&'static str>, usize); 3]) -> Option<Self> {
        let phases = starts.map(Option::unwrap_or_default);
        let joined = ends[0].1 == ends[1].1 && ends[1].1 == ends[2].1;
        let whole = !phases.contains(&"") && distinct(phases);
        let across = |i: usize| ends[i].0.is_some_and(|end| starts[i].is_some_and(|start| start != end));
        let connection = if whole && joined && ends[0].0.is_none() {
            Connection::Star
        } else if whole && (0..3).all(across) && distinct(ends.map(|(end, _)| end.unwrap_or_default())) {
            Connection::Delta
        } else {
            // Corrente passa por um enrolamento entre fases, ou por dois em série.
            let series = |i: usize, j: usize| {
                ends[i].1 == ends[j].1 && starts[i].is_some() && starts[j].is_some() && starts[i] != starts[j]
            };
            if !(0..3).any(across) && !series(0, 1) && !series(1, 2) && !series(0, 2) {
                return None;
            }
            Connection::Faulty
        };
        Some(Self { connection, phases })
    }
}

fn distinct(phases: [&str; 3]) -> bool {
    phases[0] != phases[1] && phases[1] != phases[2] && phases[0] != phases[2]
}

#[derive(Clone, Debug)]
pub struct Net {
    pub name: String,
    /// Bornes no formato "KM1:13".
    pub pins: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Netlist {
    pub components: Vec<Component>,
    pub elements: Vec<Element>,
    pub nets: Vec<Net>,
    /// Borne de alimentação e o potencial que ele impõe ("L1", "N"...).
    pub sources: Vec<(String, &'static str)>,
}

/// O circuito parado num estado: quem está atuado e que potenciais chegam a cada ligação.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub actuated: BTreeSet<String>,
    /// Por ligação, na ordem de `Netlist::nets`.
    pub potentials: Vec<BTreeSet<&'static str>>,
    /// Só os motores que recebem tensão.
    pub motors: BTreeMap<String, Run>,
    /// Houve curto em algum passo até chegar aqui, mesmo que o estado final não tenha.
    pub passing_short: bool,
    /// O circuito fica ligando e desligando sem parar.
    pub unstable: bool,
}

impl State {
    pub fn is_on(&self, tag: &str) -> bool {
        self.actuated.contains(tag)
    }

    /// Duas fontes ligadas direto, sem carga no meio, agora ou no caminho até este estado.
    pub fn short_circuit(&self) -> bool {
        self.passing_short || self.potentials.iter().any(|potentials| potentials.len() > 1)
    }
}

/// Conjuntos disjuntos.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    pub fn new(count: usize) -> Self {
        Self((0..count).collect())
    }
    pub fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a] = b;
    }
}

impl Netlist {
    pub fn net(&mut self, name: &str, pins: &[&str]) {
        let pins = pins.iter().map(|&pin| pin.to_owned()).collect();
        self.nets.push(Net { name: name.to_owned(), pins });
    }

    pub fn net_of(&self, pin: &str) -> Option<usize> {
        self.nets.iter().position(|net| net.pins.iter().any(|p| p == pin))
    }

    pub fn component(&self, tag: &str) -> Option<&Component> {
        self.components.iter().find(|component| component.tag == tag)
    }

    /// Bornes de elementos que não aparecem em ligação nenhuma, ou aparecem em mais de uma.
    pub fn loose_pins(&self) -> Vec<String> {
        let mut pins: BTreeSet<&String> = self.sources.iter().map(|(pin, _)| pin).collect();
        for element in &self.elements {
            match element {
                Element::Contact { from, to, .. } | Element::Load { from, to, .. } | Element::Timer { from, to, .. } => pins.extend([from, to]),
                Element::Motor { terminals, .. } => pins.extend(terminals),
                Element::OpenMotor { starts, ends, .. } => pins.extend(starts.iter().chain(ends)),
            }
        }
        let uses = |pin: &str| self.nets.iter().flat_map(|net| &net.pins).filter(|p| *p == pin).count();
        pins.into_iter().filter(|pin| uses(pin) != 1).cloned().collect()
    }

    /// Resolve o circuito a partir do que a pessoa atuou (`held`) e de quem já estava ligado.
    /// Olha só a continuidade: tensão nominal, sem correntes parasitas, e com todos os contatores
    /// levando o mesmo tempo para atuar.
    pub fn settle(&self, held: &BTreeSet<String>, before: &State) -> State {
        let relays: BTreeSet<&String> = self
            .elements
            .iter()
            .filter_map(|element| match element {
                Element::Load { tag, .. } | Element::Timer { tag, .. } => Some(tag),
                _ => None,
            })
            .collect();
        let mut on: BTreeSet<String> =
            before.actuated.iter().filter(|tag| relays.contains(tag)).cloned().collect();
        let mut state = State::default();
        let mut passing_short = false;
        for _ in 0..=2 * relays.len() + 2 {
            let mut actuated: BTreeSet<String> = held.union(&on).cloned().collect();
            for element in &self.elements {
                if let Element::Timer { tag, elapsed, .. } = element
                    && !actuated.contains(tag)
                {
                    actuated.remove(elapsed);
                }
            }
            let mut groups = Groups::new(self.nets.len());
            for element in &self.elements {
                if let Element::Contact { from, to, normally_open, by } = element
                    && actuated.contains(by) == *normally_open
                    && let (Some(a), Some(b)) = (self.net_of(from), self.net_of(to))
                {
                    groups.join(a, b);
                }
            }
            let mut by_group: BTreeMap<usize, BTreeSet<&'static str>> = BTreeMap::new();
            for (pin, potential) in &self.sources {
                if let Some(net) = self.net_of(pin) {
                    by_group.entry(groups.find(net)).or_default().insert(potential);
                }
            }
            let potentials: Vec<_> = (0..self.nets.len())
                .map(|net| by_group.get(&groups.find(net)).cloned().unwrap_or_default())
                .collect();
            let at = |pin: &String| self.net_of(pin).map(|net| &potentials[net]);
            let mut next = BTreeSet::new();
            let mut motors = BTreeMap::new();
            for element in &self.elements {
                match element {
                    Element::Load { from, to, tag } | Element::Timer { from, to, tag, .. } => {
                        if let (Some(a), Some(b)) = (at(from), at(to))
                            && !a.is_empty() && !b.is_empty() && a != b
                        {
                            next.insert(tag.clone());
                        }
                    }
                    Element::Motor { tag, terminals } => {
                        let phases = terminals.each_ref().map(|pin| at(pin)?.first().copied());
                        motors.extend(Run::direct(phases).map(|run| (tag.clone(), run)));
                    }
                    Element::OpenMotor { tag, starts, ends } => {
                        let phase = |pin: &String| at(pin)?.first().copied();
                        // Uma ponta solta fica num ponto só dela, fora dos índices das ligações.
                        let mut alone = self.nets.len();
                        let ends = ends.each_ref().map(|pin| {
                            alone += 1;
                            (phase(pin), self.net_of(pin).map_or(alone, |net| groups.find(net)))
                        });
                        let run = Run::open(starts.each_ref().map(phase), ends);
                        motors.extend(run.map(|run| (tag.clone(), run)));
                    }
                    Element::Contact { .. } => {}
                }
            }
            let stable = next == on;
            state = State { actuated, potentials, motors, passing_short, unstable: !stable };
            passing_short |= state.short_circuit();
            state.passing_short = passing_short;
            if stable {
                break;
            }
            on = next;
        }
        state
    }
}
