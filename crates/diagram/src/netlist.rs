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
    Motor { tag: String, terminals: [String; 3] },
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
    /// Fases que chegam a U, V e W, quando chegam as três.
    pub motors: BTreeMap<String, [&'static str; 3]>,
    /// O circuito fica ligando e desligando sem parar.
    pub unstable: bool,
}

impl State {
    pub fn is_on(&self, tag: &str) -> bool {
        self.actuated.contains(tag)
    }

    /// Duas fontes ligadas direto, sem carga no meio.
    pub fn short_circuit(&self) -> bool {
        self.potentials.iter().any(|potentials| potentials.len() > 1)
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
                Element::Contact { from, to, .. } | Element::Load { from, to, .. } => pins.extend([from, to]),
                Element::Motor { terminals, .. } => pins.extend(terminals),
            }
        }
        let uses = |pin: &str| self.nets.iter().flat_map(|net| &net.pins).filter(|p| *p == pin).count();
        pins.into_iter().filter(|pin| uses(pin) != 1).cloned().collect()
    }

    /// Resolve o circuito a partir do que a pessoa atuou (`held`) e de quem já estava ligado.
    /// Olha só a continuidade: tensão nominal, sem tempos de atuação nem correntes parasitas.
    pub fn settle(&self, held: &BTreeSet<String>, before: &State) -> State {
        let relays: BTreeSet<&String> = self
            .elements
            .iter()
            .filter_map(|element| match element {
                Element::Load { tag, .. } => Some(tag),
                _ => None,
            })
            .collect();
        let mut on: BTreeSet<String> =
            before.actuated.iter().filter(|tag| relays.contains(tag)).cloned().collect();
        let mut state = State::default();
        for _ in 0..=2 * relays.len() + 2 {
            let actuated: BTreeSet<String> = held.union(&on).cloned().collect();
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
                    Element::Load { from, to, tag } => {
                        if let (Some(a), Some(b)) = (at(from), at(to))
                            && !a.is_empty() && !b.is_empty() && a != b
                        {
                            next.insert(tag.clone());
                        }
                    }
                    Element::Motor { tag, terminals } => {
                        let phases: Vec<_> = terminals
                            .iter()
                            .filter_map(|pin| at(pin)?.first().copied())
                            .collect();
                        if let Ok(phases) = phases.try_into() {
                            motors.insert(tag.clone(), phases);
                        }
                    }
                    Element::Contact { .. } => {}
                }
            }
            let stable = next == on;
            state = State { actuated, potentials, motors, unstable: !stable };
            if stable {
                break;
            }
            on = next;
        }
        state
    }
}
