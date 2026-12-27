//! O conjunto de folhas: diagramas, memória de cálculo e carimbo.

use crate::{
    calc::{self, Check, Results, Verdict},
    netlist::{Netlist, State},
    panel::Panel,
    sheet::{self, Align, HEIGHT, MARGIN, P, Sheet, TITLE_TOP, Tone, WIDTH, wrap},
    single_line, source,
    starter::Starter,
    units::{Quantity, number},
};
use anyhow::{Result, bail};
use std::path::Path;

/// Tudo o que sai das planilhas, já calculado e conferido.
#[derive(Clone, Debug)]
pub struct Report {
    pub panel: Panel,
    pub results: Results,
    pub single_line: Netlist,
    pub starters: Vec<Starter>,
    /// Conferências do circuito e do desenho de cada partida.
    pub starter_checks: Vec<Vec<Check>>,
    pub sheets: Vec<Sheet>,
}

/// Que circuito uma folha mostra, para a tela saber o que simular.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    SingleLine,
    Starter(usize),
    Text,
}

pub fn mark(sheet: &mut Sheet, at: P, verdict: Verdict) {
    let P(x, y) = at;
    let (tone, lines): (_, &[[P; 2]]) = match verdict {
        Verdict::Pass => (Tone::Good, &[[P(0., -1.), P(0.9, 0.)], [P(0.9, 0.), P(2.6, -2.2)]]),
        Verdict::Fail => (Tone::Bad, &[[P(0., -2.), P(2., 0.)], [P(0., 0.), P(2., -2.)]]),
        Verdict::Unknown => (Tone::Soft, &[[P(0., -1.), P(2.2, -1.)]]),
    };
    for [a, b] in lines {
        sheet.line(0.45, &[P(x + a.0, y + a.1), P(x + b.0, y + b.1)]);
        if let Some(item) = sheet.items.last_mut() {
            item.tone = tone;
        }
    }
}

impl Report {
    pub fn read(paths: &[impl AsRef<Path>], date: &str) -> Result<Self> {
        match Panel::new(source::read(paths)?) {
            Ok(panel) => Ok(Self::new(panel, date)),
            Err(problems) => bail!(problems.join("\n")),
        }
    }

    pub fn new(panel: Panel, date: &str) -> Self {
        let results = calc::run(&panel);
        let single_line = single_line::netlist(&panel, &results);
        let motors = (0..panel.circuits.len()).filter(|&i| panel.circuits[i].motor.is_some());
        let starters: Vec<_> = motors
            .enumerate()
            .filter_map(|(n, circuit)| Starter::new(&panel, &results, circuit, n))
            .collect();
        let mut report = Self { panel, results, single_line, starters, starter_checks: Vec::new(), sheets: Vec::new() };
        let first = report.diagram_pages();
        for (i, starter) in report.starters.iter().enumerate() {
            let mut checks = starter.verify();
            let page = first + 2 * i + 1;
            let sheets = [starter.draw_power(None, page + 1), starter.draw_control(None, page, &checks)];
            let differences = sheet::compare(&starter.netlist, &[&sheets[0], &sheets[1]]);
            checks.push(Check::new(&starter.tags.motor, "As folhas mostram exatamente a lista de ligações".into(), differences.is_empty()));
            report.starter_checks.push(checks);
        }
        let pages = single_line::draw(&report.panel, &report.results, &report.single_line, None);
        let differences = sheet::compare(&report.single_line, &pages.iter().collect::<Vec<_>>());
        let text = "O unifilar mostra exatamente a lista de ligações".to_owned();
        report.results.checks.push(Check::new("Quadro", text, differences.is_empty()));
        report.sheets = report.draw(&|_| None, date);
        report
    }

    fn diagram_pages(&self) -> usize {
        single_line::draw(&self.panel, &self.results, &self.single_line, None).len()
    }

    pub fn subject(&self, page: usize) -> Subject {
        let first = self.diagram_pages();
        match page {
            page if page < first => Subject::SingleLine,
            page if page < first + 2 * self.starters.len() => Subject::Starter((page - first) / 2),
            _ => Subject::Text,
        }
    }

    pub fn netlist(&self, subject: Subject) -> Option<&Netlist> {
        match subject {
            Subject::SingleLine => Some(&self.single_line),
            Subject::Starter(i) => self.starters.get(i).map(|starter| &starter.netlist),
            Subject::Text => None,
        }
    }

    /// Todas as folhas, com os contatos no estado que `state` der para cada circuito.
    pub fn draw<'a>(&self, state: &dyn Fn(Subject) -> Option<&'a State>, date: &str) -> Vec<Sheet> {
        let mut sheets = single_line::draw(&self.panel, &self.results, &self.single_line, state(Subject::SingleLine));
        for (i, starter) in self.starters.iter().enumerate() {
            let page = sheets.len() + 1;
            let state = state(Subject::Starter(i));
            sheets.push(starter.draw_power(state, page + 1));
            sheets.push(starter.draw_control(state, page, &self.starter_checks[i]));
        }
        sheets.extend(self.calculation_sheets());
        let count = sheets.len();
        for (i, sheet) in sheets.iter_mut().enumerate() {
            self.title_block(sheet, i + 1, count, date);
        }
        sheets
    }

    /// O que falhou ou não pôde ser conferido.
    pub fn pending(&self) -> Vec<&Check> {
        let all = self.results.checks.iter().chain(self.starter_checks.iter().flatten());
        all.filter(|check| check.verdict != Verdict::Pass).collect()
    }

    fn title_block(&self, sheet: &mut Sheet, page: usize, count: usize, date: &str) {
        let (left, right, bottom) = (MARGIN, WIDTH - MARGIN, HEIGHT - MARGIN);
        let title = sheet.title.clone();
        let s = sheet;
        s.rect(0.5, P(left, MARGIN), P(right, bottom));
        s.line(0.5, &[P(left, TITLE_TOP), P(right, TITLE_TOP)]);
        let middle = (TITLE_TOP + bottom) / 2.;
        let columns = [left, 92., 178., 238., right];
        for x in &columns[1..4] {
            s.line(0.25, &[P(*x, TITLE_TOP), P(*x, bottom)]);
        }
        s.line(0.25, &[P(left, middle), P(right, middle)]);
        s.line(0.25, &[P(264., middle), P(264., bottom)]);
        let panel = &self.panel;
        let note = panel.note.as_ref().map_or("", |note| note.value.as_str());
        let mut cell = |x: f32, y: f32, width: f32, name: &str, value: &str| {
            s.text(P(x + 2., y + 3.6), 1.9, Align::Left, Tone::Soft, name);
            let mut size = 3.2;
            while size > 1.8 && sheet::text_width(value, size) > width - 4. {
                size -= 0.1;
            }
            s.text(P(x + 2., y + 8.6), size, Align::Left, Tone::Ink, value);
        };
        cell(left, TITLE_TOP, 85., "PROJETO", &panel.project.value);
        cell(left, middle, 85., "CLIENTE", &panel.client.value);
        cell(columns[1], TITLE_TOP, 86., "TÍTULO", &title);
        cell(columns[1], middle, 86., "OBSERVAÇÃO", note);
        cell(columns[2], TITLE_TOP, 60., "QUADRO", &panel.name.value);
        cell(columns[2], middle, 60., "RESPONSÁVEL TÉCNICO", "");
        cell(columns[3], TITLE_TOP, 52., "FOLHA", &format!("{page} de {count}"));
        cell(columns[3], middle, 26., "DATA", date);
        cell(264., middle, 26., "REVISÃO", "0");
    }

    fn calculation_sheets(&self) -> Vec<Sheet> {
        let mut flow = Flow::new("Memória de cálculo");
        flow.heading("Circuitos");
        let columns = [14., 27., 88., 103., 122., 135., 153., 172., 192., 210., 226., 246., 268.];
        let names = ["Circ.", "Descrição", "Fases", "P", "fp", "η", "V", "Ib", "In", "S", "L", "ΔV", "ΔV %"];
        flow.row(&columns, &names.map(str::to_owned), Tone::Soft);
        for (circuit, result) in self.panel.circuits.iter().zip(&self.results.circuits) {
            let name = wrap(&circuit.name.value, 2.5, 58.);
            let row = [
                circuit.tag.clone(),
                name.first().cloned().unwrap_or_default(),
                circuit.phases.value.label().into(),
                circuit.power.value.show(),
                circuit.power_factor.value.show(),
                circuit.motor.as_ref().map_or("–".into(), |motor| motor.efficiency.value.show()),
                format!("{} V", number(self.panel.voltage_of(circuit.phases.value).0, 1)),
                format!("{} A", number(result.current.0, 2)),
                format!("{} {}", circuit.breaker.value.show(), circuit.curve.value),
                circuit.section.value.show(),
                circuit.length.value.show(),
                format!("{} V", number(result.drop.0, 2)),
                result.drop_ratio.percent(),
            ];
            flow.row(&columns, &row, Tone::Ink);
        }
        flow.gap(4.);
        flow.heading("Contas, com a célula de onde veio cada dado");
        for c in &self.results.calculations {
            flow.need(6.);
            let s = flow.sheet();
            let y = s.1;
            s.0.text(P(14., y), 2.5, Align::Left, Tone::Ink, format!("{} · {}", c.subject, c.title));
            s.0.text(P(62., y), 2.5, Align::Left, Tone::Soft, c.formula);
            s.0.text(P(124., y), 2.5, Align::Left, Tone::Ink, &c.substitution);
            s.0.text(P(285., y), 2.5, Align::Right, Tone::Ink, format!("= {}", c.result));
            let inputs: Vec<_> = c.inputs.iter().map(|(name, value, origin)| format!("{name} = {value} ({origin})")).collect();
            s.0.text(P(62., y + 3.8), 2., Align::Left, Tone::Soft, inputs.join(" · "));
            flow.gap(8.5);
        }
        flow.gap(4.);
        flow.heading("Conferências");
        for check in &self.results.checks {
            flow.need(5.);
            let (s, y) = flow.sheet();
            mark(s, P(14., y), check.verdict);
            s.text(P(20., y), 2.5, Align::Left, Tone::Ink, &check.subject);
            s.text(P(36., y), 2.5, Align::Left, Tone::Ink, &check.text);
            flow.gap(4.8);
        }
        flow.gap(4.);
        flow.heading("Hipóteses e limites");
        for assumption in calc::ASSUMPTIONS {
            flow.need(5.);
            let (s, y) = flow.sheet();
            s.text(P(14., y), 2.5, Align::Left, Tone::Ink, *assumption);
            flow.gap(4.8);
        }
        let count = flow.sheets.len();
        if count > 1 {
            for (i, sheet) in flow.sheets.iter_mut().enumerate() {
                sheet.title = format!("Memória de cálculo ({} de {count})", i + 1);
            }
        }
        flow.sheets
    }
}

/// Texto que desce pela folha e continua na próxima.
struct Flow {
    title: &'static str,
    sheets: Vec<Sheet>,
    y: f32,
}

impl Flow {
    fn new(title: &'static str) -> Self {
        Self { title, sheets: vec![Sheet::new(title)], y: 18. }
    }
    fn need(&mut self, height: f32) {
        if self.y + height > TITLE_TOP - 3. {
            self.sheets.push(Sheet::new(self.title));
            self.y = 18.;
        }
    }
    fn gap(&mut self, height: f32) {
        self.y += height;
    }
    fn sheet(&mut self) -> (&mut Sheet, f32) {
        let last = self.sheets.len() - 1;
        (&mut self.sheets[last], self.y)
    }
    fn heading(&mut self, text: &str) {
        self.need(20.);
        let (s, y) = self.sheet();
        s.text(P(14., y), 3.6, Align::Left, Tone::Ink, text);
        self.gap(7.);
    }
    fn row(&mut self, columns: &[f32], cells: &[String], tone: Tone) {
        self.need(5.5);
        let (s, y) = self.sheet();
        for (x, cell) in columns.iter().zip(cells) {
            s.text(P(*x, y), 2.5, Align::Left, tone, cell);
        }
        s.soft_line(0.1, &[P(14., y + 1.6), P(285., y + 1.6)]);
        self.gap(5.4);
    }
}
