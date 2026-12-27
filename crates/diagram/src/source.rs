//! Lê planilhas e junta tudo numa lista única, lembrando de que célula veio cada valor.
//! Fontes que discordam viram um problema para a pessoa resolver; o app nunca escolhe sozinho.

use crate::units::{self, Quantity};
use anyhow::{Context as _, Result};
use calamine::{Data, Reader as _};
use std::{collections::BTreeMap, fmt, fs, path::Path};

#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    pub file: String,
    pub sheet: Option<String>,
    pub cell: String,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match &self.sheet {
            Some(sheet) => write!(f, "{}, {sheet}!{}", self.file, self.cell),
            None => write!(f, "{}, {}", self.file, self.cell),
        }
    }
}

/// Um valor e de onde ele veio.
#[derive(Clone, Debug, PartialEq)]
pub struct Traced<T> {
    pub value: T,
    pub origin: Origin,
}

#[derive(Clone, Debug, PartialEq)]
enum Raw {
    Number(f64),
    Text(String),
}

#[derive(Clone, Debug)]
struct Cell {
    raw: Raw,
    /// Unidade do cabeçalho, como em "Potência (W)".
    unit: Option<String>,
    origin: Origin,
}

impl Cell {
    fn text(&self) -> String {
        match &self.raw {
            Raw::Number(n) => units::number(*n, 6),
            Raw::Text(t) => t.trim().to_owned(),
        }
    }

    fn quantity<Q: Quantity>(&self) -> Result<Q, String> {
        let (value, unit) = match &self.raw {
            Raw::Number(n) => (*n, None),
            Raw::Text(t) => units::parse(t)?,
        };
        units::convert(value, unit.or(self.unit.as_deref()))
    }
}

/// Os campos de um quadro, circuito ou motor. Mais de uma célula por campo quando há várias fontes.
#[derive(Clone, Debug, Default)]
pub struct Record {
    fields: BTreeMap<&'static str, Vec<Cell>>,
}

impl Record {
    fn pick<T: Clone + PartialEq>(
        &self,
        who: &str,
        field: &'static str,
        problems: &mut Vec<String>,
        read: impl Fn(&Cell) -> Result<T, String>,
    ) -> Option<Traced<T>> {
        let mut found: Vec<(Traced<T>, String)> = Vec::new();
        for cell in self.fields.get(field).into_iter().flatten() {
            match read(cell) {
                Ok(value) => {
                    let origin = cell.origin.clone();
                    found.push((Traced { value, origin }, cell.text()));
                }
                Err(error) => {
                    problems.push(format!("{who}, {field}: {error} ({})", cell.origin));
                }
            }
        }
        if found.iter().any(|(other, _)| other.value != found[0].0.value) {
            let versions: Vec<_> = found
                .iter()
                .map(|(value, text)| format!("{text} ({})", value.origin))
                .collect();
            problems.push(format!(
                "{who}, {field}: as fontes discordam, escolha uma: {}",
                versions.join(" ou ")
            ));
            return None;
        }
        found.into_iter().next().map(|(value, _)| value)
    }

    pub fn optional<Q: Quantity + PartialEq>(
        &self,
        who: &str,
        field: &'static str,
        problems: &mut Vec<String>,
    ) -> Option<Traced<Q>> {
        self.pick(who, field, problems, Cell::quantity)
    }

    pub fn quantity<Q: Quantity + PartialEq>(
        &self,
        who: &str,
        field: &'static str,
        problems: &mut Vec<String>,
    ) -> Option<Traced<Q>> {
        self.require(who, field, problems);
        self.optional(who, field, problems)
    }

    pub fn text(
        &self,
        who: &str,
        field: &'static str,
        problems: &mut Vec<String>,
    ) -> Option<Traced<String>> {
        self.require(who, field, problems);
        self.pick(who, field, problems, |cell| Ok(cell.text()))
    }

    fn require(&self, who: &str, field: &'static str, problems: &mut Vec<String>) {
        if !self.fields.contains_key(field) {
            problems.push(format!("{who}: falta {field}"));
        }
    }

    pub fn has(&self, field: &str) -> bool {
        self.fields.contains_key(field)
    }
}

/// Tudo o que as fontes disseram, ainda sem interpretar.
#[derive(Debug, Default)]
pub struct Records {
    pub panel: Record,
    pub circuits: Vec<(String, Record)>,
    pub motors: Vec<(String, Record)>,
    /// Colunas que o app não conhece; ditas à pessoa em vez de sumirem.
    pub ignored: Vec<String>,
}

const PANEL: &[(&str, &[&str])] = &[
    ("projeto", &["projeto", "obra"]),
    ("cliente", &["cliente"]),
    ("quadro", &["quadro", "nome do quadro"]),
    ("tensão entre fases", &["tensao entre fases", "tensao de linha"]),
    ("frequência", &["frequencia"]),
    ("disjuntor geral", &["disjuntor geral"]),
    ("seção da entrada", &["secao da entrada", "cabo de entrada"]),
    ("queda máxima", &["queda maxima", "queda de tensao maxima"]),
    ("observação", &["observacao", "obs"]),
];

const CIRCUIT: &[(&str, &[&str])] = &[
    ("circuito", &["circuito", "circ", "tag"]),
    ("descrição", &["descricao", "carga"]),
    ("tipo", &["tipo"]),
    ("fases", &["fases", "fase"]),
    ("potência", &["potencia", "potencia ativa"]),
    ("fator de potência", &["fator de potencia", "fp", "cos fi"]),
    ("disjuntor", &["disjuntor", "corrente do disjuntor", "in"]),
    ("curva", &["curva"]),
    ("seção", &["secao", "secao do cabo", "bitola"]),
    ("comprimento", &["comprimento", "distancia"]),
    ("capacidade do cabo", &["capacidade do cabo", "iz"]),
];

const MOTOR: &[(&str, &[&str])] = &[
    ("motor", &["motor"]),
    ("circuito", &["circuito"]),
    ("rendimento", &["rendimento"]),
    ("partida", &["partida", "tipo de partida"]),
    ("contator", &["contator", "contator ac-3", "contator ac3", "contator de rede", "contator de rede ac-3"]),
    ("contator triângulo", &["contator triangulo", "contator triangulo ac-3", "contator triangulo ac3"]),
    ("contator estrela", &["contator estrela", "contator estrela ac-3", "contator estrela ac3"]),
    ("tensão em triângulo", &["tensao em triangulo", "tensao do motor em triangulo"]),
    ("tempo em estrela", &["tempo em estrela", "tempo de partida"]),
    ("relé mínimo", &["rele minimo"]),
    ("relé máximo", &["rele maximo"]),
    ("disjuntor do comando", &["disjuntor do comando"]),
    ("tensão da bobina", &["tensao da bobina"]),
];

fn plain(text: &str) -> String {
    let fold = |c: char| match c {
        'á' | 'à' | 'â' | 'ã' => 'a',
        'é' | 'ê' => 'e',
        'í' => 'i',
        'ó' | 'ô' | 'õ' => 'o',
        'ú' => 'u',
        'ç' => 'c',
        c => c,
    };
    text.trim().to_lowercase().chars().map(fold).collect()
}

/// "Potência (W)" vira ("potencia", Some("W")).
fn header(text: &str) -> (String, Option<String>) {
    match text.trim().strip_suffix(')').and_then(|t| t.rsplit_once('(')) {
        Some((name, unit)) => (plain(name), Some(unit.trim().to_owned())),
        None => (plain(text), None),
    }
}

fn known(names: &'static [(&'static str, &'static [&'static str])], text: &str) -> Option<&'static str> {
    let find = |(_, aliases): &&(&str, &[&str])| aliases.contains(&text);
    names.iter().find(find).map(|(name, _)| *name)
}

/// "B7": coluna em letras, linha a partir de 1.
fn cell_name(row: usize, mut column: usize) -> String {
    let mut letters = String::new();
    loop {
        letters.insert(0, (b'A' + (column % 26) as u8) as char);
        if column < 26 {
            return format!("{letters}{}", row + 1);
        }
        column = column / 26 - 1;
    }
}

type Grid = Vec<Vec<Option<Raw>>>;

pub fn read(paths: &[impl AsRef<Path>]) -> Result<Records> {
    let mut records = Records::default();
    for path in paths {
        let path = path.as_ref();
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if matches!(extension.as_str(), "csv" | "tsv" | "txt") {
            let grid = read_csv(path).with_context(|| format!("não consegui ler {file}"))?;
            records.add(&grid, &file, None);
            continue;
        }
        let mut book = calamine::open_workbook_auto(path)
            .with_context(|| format!("não consegui abrir {file}"))?;
        for sheet in book.sheet_names().to_vec() {
            let range = book.worksheet_range(&sheet)?;
            // O intervalo começa na primeira célula usada, que nem sempre é a A1.
            let Some((top, left)) = range.start() else {
                continue;
            };
            let mut grid: Grid = vec![Vec::new(); top as usize];
            for row in range.rows() {
                let mut cells = vec![None; left as usize];
                cells.extend(row.iter().map(|data| match data {
                    Data::Empty => None,
                    Data::Int(n) => Some(Raw::Number(*n as f64)),
                    Data::Float(n) => Some(Raw::Number(*n)),
                    other => Some(Raw::Text(other.to_string())),
                }));
                grid.push(cells);
            }
            records.add(&grid, &file, Some(&sheet));
        }
    }
    Ok(records)
}

fn read_csv(path: &Path) -> Result<Grid> {
    let bytes = fs::read(path)?;
    // O Excel em português salva CSV em Windows-1252, a menos que se peça UTF-8.
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => error.into_bytes().iter().map(|&byte| byte as char).collect(),
    };
    let text = text.trim_start_matches('\u{feff}');
    let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or("");
    let delimiter = (*b";\t,")
        .into_iter()
        .max_by_key(|&d| (first.bytes().filter(|&b| b == d).count(), d == b';'))
        .unwrap_or(b';');
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(text.as_bytes());
    let mut grid: Grid = Vec::new();
    for row in reader.records() {
        let row = row?;
        // O leitor pula linhas em branco; a posição mantém a célula citada igual à do arquivo.
        let line = row.position().map_or(grid.len(), |p| p.line() as usize - 1);
        grid.resize(line.max(grid.len()), Vec::new());
        let cells = row.iter().map(|t| match t.trim() {
            "" => None,
            t => Some(Raw::Text(t.to_owned())),
        });
        grid.push(cells.collect());
    }
    Ok(grid)
}

impl Records {
    /// Reconhece a tabela pelos cabeçalhos, não pelo nome da aba.
    fn add(&mut self, grid: &Grid, file: &str, sheet: Option<&str>) {
        let origin = |row, column| Origin {
            file: file.to_owned(),
            sheet: sheet.map(str::to_owned),
            cell: cell_name(row, column),
        };
        for (top, row) in grid.iter().enumerate() {
            let headers: Vec<_> = row
                .iter()
                .map(|cell| match cell {
                    Some(Raw::Text(text)) => Some((header(text), text.trim())),
                    _ => None,
                })
                .collect();
            let count = |names| {
                let named = headers.iter().flatten();
                named.filter(|((name, _), _)| known(names, name).is_some()).count()
            };
            let has = |name| headers.iter().flatten().any(|((n, _), _)| n == name);
            let (names, key, target) = if has("motor") && count(MOTOR) >= 3 {
                (MOTOR, "motor", &mut self.motors)
            } else if count(CIRCUIT) >= 2 && headers.iter().flatten().any(|((n, _), _)| known(CIRCUIT, n) == Some("circuito")) {
                (CIRCUIT, "circuito", &mut self.circuits)
            } else {
                // Sem tabela nesta linha: pode ser um par "Cliente | Fulano".
                if let (Some(Some(((name, unit), _))), Some(Some(raw))) = (headers.first(), row.get(1))
                    && let Some(field) = known(PANEL, name)
                {
                    let cell = Cell { raw: raw.clone(), unit: unit.clone(), origin: origin(top, 1) };
                    self.panel.fields.entry(field).or_default().push(cell);
                }
                continue;
            };
            let columns: Vec<_> = headers
                .iter()
                .map(|h| {
                    let ((name, unit), written) = h.as_ref()?;
                    let field = known(names, name);
                    if field.is_none() {
                        self.ignored.push(format!("coluna \"{written}\" ({file})"));
                    }
                    Some((field?, unit.clone()))
                })
                .collect();
            for (index, row) in grid.iter().enumerate().skip(top + 1) {
                if row.iter().all(Option::is_none) {
                    break;
                }
                let mut fields: BTreeMap<_, Vec<Cell>> = BTreeMap::new();
                for (column, raw) in row.iter().enumerate() {
                    if let (Some(raw), Some(Some((field, unit)))) = (raw, columns.get(column)) {
                        let cell = Cell { raw: raw.clone(), unit: unit.clone(), origin: origin(index, column) };
                        fields.entry(*field).or_default().push(cell);
                    }
                }
                let Some(tag) = fields.get(key).map(|cells| cells[0].text()) else {
                    self.ignored.push(format!("linha {} sem {key} ({file})", index + 1));
                    continue;
                };
                let slot = match target.iter().position(|(other, _)| *other == tag) {
                    Some(slot) => slot,
                    None => {
                        target.push((tag, Record::default()));
                        target.len() - 1
                    }
                };
                for (field, cells) in fields {
                    target[slot].1.fields.entry(field).or_default().extend(cells);
                }
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_and_cells() {
        assert_eq!(header("Potência (kW)"), ("potencia".into(), Some("kW".into())));
        assert_eq!(cell_name(0, 0), "A1");
        assert_eq!(cell_name(11, 27), "AB12");
    }
}
