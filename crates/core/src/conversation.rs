//! Quem disse o quê: junta o texto revisado aos turnos de cada voz.
//!
//! O modelo de revisão é mais fiel, mas não informa quando cada palavra foi dita. O modelo ao
//! vivo informa. As duas transcrições são alinhadas, e o horário passa de uma para a outra.

use crate::{names, people::Gender};

/// Uma troca de voz dentro de uma frase só vale a partir deste número de palavras. Menos que
/// isso costuma ser imprecisão de alguns décimos de segundo.
const MIN_RUN: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Em segundos.
    pub at: f32,
}

/// Trecho contínuo de uma mesma voz, em segundos.
#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub start: f32,
    pub end: f32,
    pub speaker: usize,
}

/// Bloco transcrito: o texto final e as palavras ouvidas ao vivo, com horário.
#[derive(Debug, Clone)]
pub struct Spoken {
    pub text: String,
    pub heard: Vec<Word>,
    pub pause: f32,
}

/// Palavras em minúsculas e sem pontuação, para comparar transcrições.
pub fn normalized(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Texto com uma fala por parágrafo, ou `None` se só uma pessoa falou. `genders` é o que o tom da
/// voz de cada pessoa indica, e só ajuda a descobrir o nome dela. Devolve também a marcação que
/// cada voz de `turns` recebeu.
pub fn write(
    blocks: &[Spoken],
    turns: &[Turn],
    genders: &[Option<Gender>],
) -> Option<(String, Vec<(usize, String)>)> {
    let mut said: Vec<(usize, String, f32)> = Vec::new();
    for block in blocks {
        let words: Vec<&str> = block.text.split_whitespace().collect();
        let times = align(&words, &block.heard);
        let voices: Vec<usize> = times
            .iter()
            .map(|&at| voice_at(turns, at))
            .collect::<Option<_>>()?;
        let mut pause = block.pause;
        let mut start = 0;
        for end in 1..=words.len() {
            let ends = words[end - 1]
                .trim_end_matches(['"', '”', ')'])
                .ends_with(['.', '?', '!', '…']);
            if !ends && end < words.len() {
                continue;
            }
            for (voice, from, to) in runs(&voices[start..end]) {
                let text = words[start + from..start + to].join(" ");
                match said.last_mut() {
                    Some((last, all, _)) if *last == voice => crate::append(all, &text, pause),
                    _ => said.push((voice, text, pause)),
                }
                pause = 0.0;
            }
            start = end;
        }
    }
    // Numera pela ordem em que cada pessoa aparece no texto.
    let mut people: Vec<usize> = Vec::new();
    for &(voice, ..) in &said {
        if !people.contains(&voice) {
            people.push(voice);
        }
    }
    if people.len() < 2 {
        return None;
    }
    let number = |voice: usize| people.iter().position(|&p| p == voice).unwrap_or_default();
    let lines: Vec<(usize, &str)> = said.iter().map(|(v, t, _)| (number(*v), &**t)).collect();
    let genders: Vec<_> = people
        .iter()
        .map(|&p| genders.get(p).copied().flatten())
        .collect();
    let labels: Vec<String> = names::identify(&lines, &genders)
        .into_iter()
        .enumerate()
        .map(|(i, name)| name.unwrap_or_else(|| format!("Pessoa {}", i + 1)))
        .collect();
    let lines: Vec<String> = lines
        .iter()
        .map(|(person, text)| format!("{}: {text}", labels[*person]))
        .collect();
    Some((lines.join("\n\n"), people.into_iter().zip(labels).collect()))
}

/// Voz ativa no instante, ou a mais próxima. Numa sobreposição, vale o turno mais curto: é
/// quase sempre uma resposta rápida por cima da fala do outro.
fn voice_at(turns: &[Turn], at: f32) -> Option<usize> {
    let distance = |t: &Turn| (t.start - at).max(at - t.end).max(0.0);
    turns
        .iter()
        .min_by(|a, b| {
            distance(a)
                .total_cmp(&distance(b))
                .then((a.end - a.start).total_cmp(&(b.end - b.start)))
        })
        .map(|t| t.speaker)
}

/// Divide uma frase por voz, `(voz, início, fim)`. Trocas curtas ficam com a voz predominante.
fn runs(voices: &[usize]) -> Vec<(usize, usize, usize)> {
    let mut runs: Vec<(usize, usize, usize)> = Vec::new();
    for (i, &voice) in voices.iter().enumerate() {
        match runs.last_mut() {
            Some(run) if run.0 == voice => run.2 = i + 1,
            _ => runs.push((voice, i, i + 1)),
        }
    }
    if runs.len() > 1 && runs.iter().any(|(_, from, to)| to - from < MIN_RUN) {
        let count = |voice: usize| voices.iter().filter(|&&v| v == voice).count();
        let main = voices.iter().copied().max_by_key(|&v| count(v));
        return main.map(|v| (v, 0, voices.len())).into_iter().collect();
    }
    runs
}

/// Horário de cada palavra de `words`, pela maior subsequência comum com o que foi ouvido.
fn align(words: &[&str], heard: &[Word]) -> Vec<f32> {
    let (Some(first), Some(last)) = (heard.first(), heard.last()) else {
        return vec![0.0; words.len()];
    };
    let a: Vec<String> = words.iter().map(|w| normalized(w)).collect();
    let b: Vec<String> = heard.iter().map(|w| normalized(&w.text)).collect();
    let mut times = Vec::with_capacity(a.len());
    // Âncora anterior: posição (contada a partir de 1) e horário.
    let mut anchor = (0, first.at);
    let mut fill = |times: &mut Vec<f32>, position: usize, at: f32| {
        let steps = (position - anchor.0) as f32;
        for k in anchor.0 + 1..position {
            times.push(anchor.1 + (at - anchor.1) * (k - anchor.0) as f32 / steps);
        }
        anchor = (position, at);
    };
    for (i, j) in common(&a, &b) {
        fill(&mut times, i + 1, heard[j].at);
        times.push(heard[j].at);
    }
    fill(&mut times, a.len() + 1, last.at);
    times
}

/// Maior subsequência comum: pares de posições iguais, em ordem.
pub fn common<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let mut length = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            length[i][j] = if a[i] == b[j] {
                length[i + 1][j + 1] + 1
            } else {
                length[i + 1][j].max(length[i][j + 1])
            };
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            pairs.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if length[i + 1][j] >= length[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(text: &str) -> Vec<Word> {
        let word = |(i, w): (usize, &str)| Word {
            text: w.into(),
            at: i as f32,
        };
        text.split_whitespace().enumerate().map(word).collect()
    }

    fn turn(start: f32, end: f32, speaker: usize) -> Turn {
        Turn {
            start,
            end,
            speaker,
        }
    }

    fn block(text: &str, live: &str) -> Spoken {
        Spoken {
            text: text.into(),
            heard: heard(live),
            pause: 9.0,
        }
    }

    #[test]
    fn times_survive_the_review() {
        let words = ["Beleza.", "Três", "dias", "em", "Salvador."];
        assert_eq!(
            align(&words, &heard("Um dias em Salvador.")),
            [1.0 / 3.0, 2.0 / 3.0, 1.0, 2.0, 3.0]
        );
        assert_eq!(align(&["novo", "texto"], &heard("a b c d")), [1.0, 2.0]);
        assert_eq!(align(&["oi"], &[]), [0.0]);
    }

    #[test]
    fn each_sentence_goes_to_its_speaker() {
        // O turno muda uma palavra tarde demais; a frase inteira continua com quem a disse.
        let turns = [turn(0.0, 0.5, 7), turn(0.6, 4.4, 3), turn(4.5, 9.0, 7)];
        let text = "Vai passar por onde? Sim. A gente vai.";
        let blocks = [block(text, text)];
        assert_eq!(
            write(&blocks, &turns, &[]).unwrap().0,
            "Pessoa 1: Vai passar por onde? Sim.\n\nPessoa 2: A gente vai."
        );
    }

    #[test]
    fn one_person_needs_no_labels() {
        let blocks = [block("Oi. Tudo bem?", "Oi. Tudo bem?")];
        assert_eq!(write(&blocks, &[turn(0.0, 9.0, 0)], &[]), None);
        assert_eq!(write(&blocks, &[], &[]), None);
    }

    #[test]
    fn long_change_inside_a_sentence_splits_it() {
        let text = "eu acho que sim mas ele não quer ir";
        let turns = [turn(0.0, 3.5, 0), turn(3.6, 9.0, 1)];
        assert_eq!(
            write(&[block(text, text)], &turns, &[]).unwrap().0,
            "Pessoa 1: eu acho que sim\n\nPessoa 2: mas ele não quer ir"
        );
    }

    #[test]
    fn a_name_replaces_the_number() {
        let text = "João, vai passar por onde? Eu ainda não sei direito.";
        let turns = [turn(0.0, 4.4, 1), turn(4.5, 9.0, 0)];
        let genders = [Some(Gender::Male), Some(Gender::Female)];
        assert_eq!(
            write(&[block(text, text)], &turns, &genders).unwrap().0,
            "Pessoa 1: João, vai passar por onde?\n\nJoão: Eu ainda não sei direito."
        );
    }
}
