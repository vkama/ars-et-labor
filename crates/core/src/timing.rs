//! Quando cada palavra de um texto é dita na gravação.
//!
//! Os horários saem do áudio, não da transcrição: o modelo ao vivo ouve a gravação de novo, só
//! para marcar o tempo, e o texto da tela é alinhado ao que ele ouviu. Assim, funciona com
//! projetos antigos, com o texto revisado e com o que a pessoa editou, sem mudar nenhum texto.

use crate::{
    conversation::{Word, common, normalized},
    names,
    player::AacFile,
    speech::{Engine, RATE},
    write_atomic,
};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    ops::{Range, RangeInclusive},
    path::Path,
};

const SECOND: usize = RATE as usize;
/// Trecho ouvido de cada vez. O corte cai no ponto mais quieto do fim dele.
const LONGEST: usize = 25 * SECOND;
const SHORTEST: usize = 15 * SECOND;

/// Guardado ao lado do áudio, em `audio.tempos.json`. Pode ser apagado: o app refaz.
#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    /// Tamanho do áudio, para não usar horários de outro arquivo.
    bytes: u64,
    words: Vec<(String, f32)>,
}

const VERSION: u32 = 1;

/// Palavras de uma gravação, com horário contado do início dela. Na primeira vez, `engine` ouve
/// o arquivo, chamando `progress` com as palavras até ali e a fração já ouvida; se ela devolver
/// `false`, para e nada é guardado. `None` se parou, ou se não há modelo nem horários guardados.
pub fn listen(
    audio: &Path,
    engine: Option<&Engine>,
    mut progress: impl FnMut(&[Word], f32) -> bool,
) -> Result<Option<Vec<Word>>> {
    let file = audio.with_extension("tempos.json");
    let bytes = fs::metadata(audio).map(|m| m.len()).unwrap_or_default();
    let saved = fs::read(&file)
        .ok()
        .and_then(|json| serde_json::from_slice::<Saved>(&json).ok())
        .filter(|saved| saved.version == VERSION && saved.bytes == bytes);
    if let Some(saved) = saved {
        let word = |(text, at)| Word { text, at };
        return Ok(Some(saved.words.into_iter().map(word).collect()));
    }
    let Some(engine) = engine else {
        return Ok(None);
    };

    let mut audio = AacFile::open(audio)?;
    let total = (audio.seconds() * f64::from(RATE)) as f32;
    let mut words: Vec<Word> = Vec::new();
    let mut pending: Vec<f32> = Vec::new();
    let mut start = 0;
    let mut stopped = false;
    audio.read_speech(|samples| {
        pending.extend(samples);
        if pending.len() >= LONGEST {
            let rest = pending.split_off(quietest(&pending));
            words.extend(engine.hear(&pending, start as f32 / RATE as f32));
            start += pending.len();
            pending = rest;
            stopped = !progress(&words, (start as f32 / total).min(1.0));
        }
        !stopped
    })?;
    if stopped {
        return Ok(None);
    }
    words.extend(engine.hear(&pending, start as f32 / RATE as f32));
    let saved = Saved {
        version: VERSION,
        bytes,
        words: words.iter().map(|w| (w.text.clone(), w.at)).collect(),
    };
    // Sem poder guardar, os horários ainda servem agora.
    let _ = serde_json::to_vec(&saved)
        .map_err(Into::into)
        .and_then(|json| write_atomic(&file, &json));
    Ok(Some(words))
}

/// Meio do décimo de segundo mais quieto, depois de [`SHORTEST`].
fn quietest(samples: &[f32]) -> usize {
    const WINDOW: usize = SECOND / 10;
    let power = |window: &[f32]| window.iter().map(|s| s * s).sum::<f32>();
    samples[SHORTEST..]
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| power(&a[..]).total_cmp(&power(&b[..])))
        .map_or(samples.len(), |(i, _)| SHORTEST + i * WINDOW + WINDOW / 2)
}

/// Uma palavra do texto da tela.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot {
    /// Em bytes.
    pub range: Range<usize>,
    /// Em segundos.
    pub at: f32,
}

/// Posição do que está sendo dito no instante `at`.
pub fn spot_at(spots: &[Spot], at: f32) -> Option<usize> {
    spots.partition_point(|spot| spot.at <= at).checked_sub(1)
}

/// Horário de cada palavra de `text`. Vazio se nem metade delas foi ouvida, como numa versão
/// lapidada que mudou quase tudo: um horário errado confunde mais que nenhum.
pub fn locate(text: &str, heard: &[Word]) -> Vec<Spot> {
    align(text, heard, false)
}

/// O mesmo, com a gravação ouvida só até certo ponto: o resto do texto ainda fica sem horário.
pub fn locate_start(text: &str, heard: &[Word]) -> Vec<Spot> {
    align(text, heard, true)
}

fn align(text: &str, heard: &[Word], partial: bool) -> Vec<Spot> {
    let mut spoken = words_of(text);
    let mut a: Vec<String> = spoken
        .iter()
        .map(|r| normalized(&text[r.clone()]))
        .collect();
    let (b, times): (Vec<String>, Vec<f32>) = heard
        .iter()
        .map(|word| (normalized(&word.text), word.at))
        .filter(|(word, _)| !word.is_empty())
        .unzip();
    let pairs = matching(&a, &b);
    if partial {
        let known = pairs.last().map_or(0, |(i, _)| i + 1);
        a.truncate(known);
        spoken.truncate(known);
    }
    if pairs.is_empty() || pairs.len() * 2 < a.len() {
        return Vec::new();
    }
    // Entre duas palavras reconhecidas, as outras dividem o tempo por igual.
    let (first, last) = (pairs[0], pairs[pairs.len() - 1]);
    let mut at = vec![times[first.1]; a.len()];
    at[last.0..].fill(times[last.1]);
    for pair in pairs.windows(2) {
        let ((from, i), (to, j)) = (pair[0], pair[1]);
        for (k, at) in at[from..to].iter_mut().enumerate() {
            let share = k as f32 / (to - from) as f32;
            *at = times[i] + (times[j] - times[i]) * share;
        }
    }
    let spot = |(range, at)| Spot { range, at };
    spoken.into_iter().zip(at).map(spot).collect()
}

/// Trecho do que foi ouvido que corresponde a uma seleção do texto.
#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    /// Posições em `heard`.
    pub words: RangeInclusive<usize>,
    /// Falso se, numa das pontas, o texto difere do que foi ouvido e a posição é aproximada.
    pub sure: bool,
}

/// O que foi dito no trecho selecionado. Uma palavra tocada em parte entra inteira. `None` se
/// não há palavras nele, ou se o texto não segue o áudio.
pub fn chosen(text: &str, heard: &[Word], selection: Range<usize>) -> Option<Chosen> {
    let spoken = words_of(text);
    let a: Vec<String> = spoken
        .iter()
        .map(|r| normalized(&text[r.clone()]))
        .collect();
    let b: Vec<String> = heard.iter().map(|w| normalized(&w.text)).collect();
    let pairs = matching(&a, &b);
    if pairs.is_empty() || pairs.len() * 2 < a.len() {
        return None;
    }
    let touched = |r: &Range<usize>| r.start < selection.end && selection.start < r.end;
    let first = spoken.iter().position(touched)?;
    let last = spoken.iter().rposition(touched)?;
    let (start, sure_start) = position(&a, &b, &pairs, first, false);
    let (end, sure_end) = position(&a, &b, &pairs, last, true);
    (start <= end && end < b.len()).then_some(Chosen {
        words: start..=end,
        sure: sure_start && sure_end,
    })
}

/// Palavra ouvida que corresponde à palavra `i` do texto, e se é certeza. Uma que não foi
/// reconhecida fica entre as vizinhas que foram, na proporção das letras.
fn position(
    a: &[String],
    b: &[String],
    pairs: &[(usize, usize)],
    i: usize,
    end: bool,
) -> (usize, bool) {
    let next = pairs.partition_point(|pair| pair.0 < i);
    if let Some(&(found, j)) = pairs.get(next)
        && found == i
    {
        return (j, true);
    }
    let (from_a, from_b) = match next.checked_sub(1) {
        Some(before) => (pairs[before].0 + 1, pairs[before].1 + 1),
        None => (0, 0),
    };
    let (to_a, to_b) = pairs.get(next).copied().unwrap_or((a.len(), b.len()));
    let (written, said) = (&a[from_a..to_a], &b[from_b..to_b]);
    if written.len() == said.len() {
        return (from_b + i - from_a, true);
    }
    if said.is_empty() {
        // Não foi ouvida: o trecho começa na próxima, ou termina na anterior.
        return (if end { from_b.saturating_sub(1) } else { to_b }, false);
    }
    let letters = |words: &[String]| words.iter().map(|w| w.chars().count()).sum::<usize>() as f32;
    let until = letters(&written[..i - from_a + usize::from(end)]) / letters(written).max(1.0);
    let wanted = until * letters(said);
    let mut passed = 0.0;
    let mut found = said.len() - 1;
    for (j, word) in said.iter().enumerate() {
        passed += word.chars().count() as f32;
        if passed > wanted + 0.01 || (end && passed >= wanted - 0.01) {
            found = j;
            break;
        }
    }
    (from_b + found, false)
}

/// Palavras do texto, sem as marcações de quem fala.
fn words_of(text: &str) -> Vec<Range<usize>> {
    // Uma voz pode ter qualquer nome; o que abre mais de uma linha também é marcação.
    let mut openings: HashMap<&str, usize> = HashMap::new();
    for (opening, _) in text.lines().filter_map(|line| line.split_once(':')) {
        *openings.entry(opening).or_default() += 1;
    }
    let is_label = |opening: &str| {
        openings.get(opening).is_some_and(|&lines| lines > 1)
            || names::is_label(opening.trim_matches('*'))
    };
    let mut words = Vec::new();
    let mut line_start = 0;
    for line in text.split_inclusive('\n') {
        let said = line
            .split_once(':')
            .filter(|(opening, _)| is_label(opening))
            .map_or(0, |(label, _)| label.len() + 1);
        let mut at = said;
        for piece in line[said..].split_inclusive(char::is_whitespace) {
            let word = piece.trim_end();
            // Sem a pontuação em volta, que não é dita.
            let inner = word.trim_matches(|c: char| !c.is_alphanumeric());
            if !inner.is_empty() {
                let from = line_start + at + word.find(inner).unwrap_or_default();
                words.push(from..from + inner.len());
            }
            at += piece.len();
        }
        line_start += line.len();
    }
    words
}

/// Palavras iguais nos dois textos, em ordem. Sequências de três palavras que só aparecem uma
/// vez em cada um servem de âncora, porque comparar uma reunião inteira de uma vez seria lento.
fn matching(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    /// Acima disto, o trecho entre duas âncoras fica sem comparação.
    const LARGEST: usize = 4_000_000;
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    let ends = std::iter::once((a.len(), b.len()));
    for (next_i, next_j) in anchors(a, b).into_iter().chain(ends) {
        let (gap_a, gap_b) = (&a[i..next_i], &b[j..next_j]);
        if gap_a.len() * gap_b.len() <= LARGEST {
            let found = common(gap_a, gap_b).into_iter();
            pairs.extend(found.map(|(x, y)| (i + x, j + y)));
        }
        if next_i < a.len() && next_j < b.len() {
            pairs.push((next_i, next_j));
        }
        (i, j) = (next_i + 1, next_j + 1);
    }
    pairs
}

fn anchors(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    fn unique(words: &[String]) -> HashMap<&[String], Option<usize>> {
        let mut seen = HashMap::new();
        for (i, three) in words.windows(3).enumerate() {
            seen.entry(three)
                .and_modify(|at| *at = None)
                .or_insert(Some(i));
        }
        seen
    }
    let theirs = unique(b);
    let mut pairs: Vec<(usize, usize)> = unique(a)
        .into_iter()
        .filter_map(|(three, i)| Some((i?, (*theirs.get(three)?)?)))
        .collect();
    pairs.sort_unstable();

    // Maior sequência que também está em ordem em `b`.
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; pairs.len()];
    for (n, &(_, j)) in pairs.iter().enumerate() {
        let place = tails.partition_point(|&t| pairs[t].1 < j);
        before[n] = place.checked_sub(1).map(|p| tails[p]);
        match tails.get_mut(place) {
            Some(tail) => *tail = n,
            None => tails.push(n),
        }
    }
    let mut chain = Vec::new();
    let mut next = tails.last().copied();
    while let Some(n) = next {
        chain.push(pairs[n]);
        next = before[n];
    }
    chain.reverse();
    chain
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uma palavra por segundo.
    fn heard(text: &str) -> Vec<Word> {
        let word = |(i, w): (usize, &str)| Word {
            text: w.into(),
            at: i as f32,
        };
        text.split_whitespace().enumerate().map(word).collect()
    }

    fn located(text: &str, live: &str) -> Vec<(String, f32)> {
        let spots = locate(text, &heard(live));
        let word = |s: Spot| (text[s.range].to_owned(), s.at);
        spots.into_iter().map(word).collect()
    }

    #[test]
    fn follows_a_reviewed_text_with_labels() {
        let text = "Pessoa 1: \"Olá\", João — tudo certo?\n\n**Pessoa 2:** Três dias em Salvador.";
        let live = "olá joão tudo certo um dias em salvador";
        let words = located(text, live);
        let expected = [
            ("Olá", 0.0),
            ("João", 1.0),
            ("tudo", 2.0),
            ("certo", 3.0),
            ("Três", 4.0),
            ("dias", 5.0),
            ("em", 6.0),
            ("Salvador", 7.0),
        ];
        assert_eq!(words, expected.map(|(w, at)| (w.to_owned(), at)));
    }

    #[test]
    fn any_name_can_be_a_label() {
        let text = "Voz grave - 2: Oi.\n\nVoz grave - 2: Tudo bem? Nota: sim.";
        let words = located(text, "oi tudo bem nota sim");
        let words: Vec<_> = words.iter().map(|(w, _)| w.as_str()).collect();
        assert_eq!(words, ["Oi", "Tudo", "bem", "Nota", "sim"]);
    }

    #[test]
    fn survives_large_edits() {
        let long: Vec<String> = (0..6000).map(|i| format!("w{} x{}", i % 700, i)).collect();
        let live = long.join(" ");
        // Um terço apagado e um parágrafo novo no meio.
        let edited = format!(
            "{} nada disto foi dito aqui {}",
            long[..1000].join(" "),
            long[3000..].join(" ")
        );
        let words = located(&edited, &live);
        assert_eq!(words[0].1, 0.0);
        let last = words.last().unwrap();
        assert_eq!((last.0.as_str(), last.1), ("x5999", 11_999.0));
        let after = words.iter().find(|(w, _)| w == "x3000").unwrap();
        assert_eq!(after.1, 6_001.0);
        assert!(words.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn a_partly_heard_recording_locates_the_start() {
        let text = "um dois três quatro cinco seis sete";
        assert!(locate(text, &heard("um dois")).is_empty());
        assert_eq!(locate_start(text, &heard("um dois")).len(), 2);
    }

    #[test]
    fn a_selection_becomes_what_was_heard() {
        let text = "Ana: Bom dia, gente.\n\nBia: Falo do por que e de três coisas boas.";
        let live = heard("bom dia gente falo do porque e de um coisas boas");
        let choose = |part: &str| {
            let at = text.find(part).unwrap();
            chosen(text, &live, at..at + part.len()).map(|c| (c.words, c.sure))
        };
        assert_eq!(choose("dia, gente"), Some((1..=2, true)));
        // Uma palavra pela metade entra inteira; a marcação de quem fala não conta.
        assert_eq!(choose("ente.\n\nBia: Fa"), Some((2..=3, true)));
        assert_eq!(choose("três coisas"), Some((8..=9, true)));
        // "Por que" foi ouvido como uma palavra só.
        assert_eq!(choose("que e"), Some((5..=6, false)));
        assert_eq!(choose("do por"), Some((4..=5, false)));
        assert_eq!(choose("Bia:"), None);
        assert_eq!(chosen("outra coisa", &live, 0..5), None);
    }

    #[test]
    fn refuses_a_text_about_something_else() {
        assert!(located("isto é outra coisa", "bom dia para todos").is_empty());
        assert!(located("", "bom dia").is_empty());
        assert!(located("bom dia", "").is_empty());
    }

    #[test]
    fn finds_the_word_being_said() {
        let spots = locate("um dois três", &heard("um dois três"));
        assert_eq!(spot_at(&spots, 1.5), Some(1));
        assert_eq!(spot_at(&spots, 99.0), Some(2));
        assert_eq!(spot_at(&spots, -1.0), None);
        assert_eq!(spot_at(&[], 1.0), None);
    }

    #[test]
    fn cuts_in_the_quietest_place() {
        let mut samples = vec![0.5; LONGEST];
        let pause = 20 * SECOND;
        samples[pause..pause + SECOND / 5].fill(0.0);
        let cut = quietest(&samples);
        assert!((pause..pause + SECOND / 5).contains(&cut));
    }
}
