//! Tirar um trecho da gravação sem partir palavras.
//!
//! O horário que o modelo dá a uma palavra erra até uns 0,4 s, e na fala corrida quase nunca há
//! silêncio entre duas palavras. Então cada divisa é procurada ouvindo: em vários pontos em volta
//! do horário, o modelo ouve o que ficaria de cada lado. O corte cai no ponto mais quieto entre
//! onde a palavra de antes ainda termina limpa e onde a de depois já começa limpa.

use crate::{
    audio::AacWriter,
    conversation::{Word, normalized},
    m4a,
    player::AacFile,
    speech::{Engine, RATE},
};
use anyhow::{Context, Result, bail};
use sherpa_onnx::LinearResampler;
use std::{
    collections::BTreeMap,
    fs,
    ops::{Range, RangeInclusive},
    path::{Path, PathBuf},
    thread,
};
use tempfile::TempPath;

const SECOND: f32 = RATE as f32;
/// Até onde procurar a divisa, antes e depois do horário da palavra.
const BEFORE: f32 = 0.45;
const AFTER: f32 = 0.36;
/// Distância entre os pontos experimentados. Na primeira passada, um a cada `COARSE`.
const STEP: f32 = 0.03;
const COARSE: usize = 3;
/// Quanto o modelo ouve de cada lado.
const CONTEXT: f32 = 2.5;
/// Folga em silêncio, quando há: um respiro antes da primeira palavra e depois da última.
const LEAD: f32 = 0.12;
const TAIL: f32 = 0.2;
/// Uma palavra não dura mais que isto; depois, é pausa.
const LONGEST_WORD: f32 = 2.0;

/// Um ponto das gravações: qual arquivo e quantos segundos depois do início dele.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    file: usize,
    at: f64,
}

/// Onde um trecho começa e termina.
#[derive(Debug, Clone, PartialEq)]
pub struct Cut {
    from: Place,
    to: Place,
}

/// Acha o trecho de `chosen`, posições em `heard`, que traz as palavras de cada gravação com
/// horário contado do início dela.
pub fn find(
    engine: &Engine,
    audios: &[PathBuf],
    heard: &[Vec<Word>],
    chosen: RangeInclusive<usize>,
) -> Result<Cut> {
    let place = |mut index: usize| {
        for (file, words) in heard.iter().enumerate() {
            if index < words.len() {
                return Some((file, index));
            }
            index -= words.len();
        }
        None
    };
    let (Some(first), Some(last)) = (place(*chosen.start()), place(*chosen.end())) else {
        bail!("trecho fora da gravação");
    };
    let edge = |(file, index): (usize, usize), end: bool| -> Result<Place> {
        let mut audio = AacFile::open(&audios[file])?;
        let at = if end {
            end_of(engine, &mut audio, &heard[file], index)?
        } else {
            start_of(engine, &mut audio, &heard[file], index)?
        };
        Ok(Place { file, at })
    };
    // As duas pontas ao mesmo tempo.
    let (from, to) = thread::scope(|scope| {
        let from = scope.spawn(|| edge(first, false));
        let to = edge(last, true);
        (from.join().unwrap_or_else(|_| bail!("o corte falhou")), to)
    });
    let (from, to) = (from?, to?);
    if (to.file, to.at) <= (from.file, from.at) {
        bail!("não encontrei este trecho no áudio");
    }
    let words: Vec<&Word> = heard.iter().flatten().collect();
    let word = |i: usize| words.get(i).map_or(String::new(), |w| normalized(&w.text));
    let (first, last) = (*chosen.start(), *chosen.end());
    let around = Around {
        before: [word(last), last.checked_sub(1).map_or(String::new(), word)],
        after: [word(first), word(first + 1)],
    };
    tighten(audios, &Cut { from, to }, &around, |samples| {
        hear(engine, samples)
    })
}

/// Um pedaço da gravação a 16 kHz, que começa em `start` segundos.
struct Piece {
    samples: Vec<f32>,
    start: f32,
    levels: Levels,
}

impl Piece {
    fn read(audio: &mut AacFile, from: f32, to: f32) -> Result<Self> {
        let rate = audio.rate() as f32;
        let from = (from.max(0.0) * rate) as usize;
        let to = ((to.max(0.0) * rate) as usize).min(audio.len());
        let mut samples = Vec::new();
        audio.read(from..to, |block| {
            samples.extend(block);
            Ok(())
        })?;
        if audio.rate() != RATE as u32 {
            let resampler =
                LinearResampler::create(audio.rate() as i32, RATE).context("resampler")?;
            samples = resampler.resample(&samples, true);
        }
        Ok(Self {
            levels: Levels::new(&samples),
            samples,
            start: from as f32 / rate,
        })
    }

    fn length(&self) -> f32 {
        self.samples.len() as f32 / SECOND
    }
}

/// Início da palavra `index`, com um respiro se houver silêncio antes.
fn start_of(engine: &Engine, audio: &mut AacFile, words: &[Word], index: usize) -> Result<f64> {
    let piece = Piece::read(audio, words[index].at - 4.0, words[index].at + 4.0)?;
    let at = words[index].at - piece.start;
    let start = divide(engine, &piece, words, index, at, false);
    let sound = piece.levels.next_sound(start).min(at + AFTER).max(start);
    Ok(f64::from(piece.start + start.max(sound - LEAD)))
}

/// Fim da palavra `index`, com um respiro se houver silêncio depois.
fn end_of(engine: &Engine, audio: &mut AacFile, words: &[Word], index: usize) -> Result<f64> {
    let said = words[index].at;
    let next = words.get(index + 1).map(|word| word.at);
    let near = next.filter(|next| next - said <= LONGEST_WORD);
    let piece = Piece::read(audio, said - 4.0, near.unwrap_or(said + LONGEST_WORD) + 4.0)?;
    let said = said - piece.start;
    // Longe da próxima palavra, basta o silêncio.
    let end = match (near, piece.levels.pause_after(said + 0.1)) {
        (None, Some(pause)) if pause <= said + LONGEST_WORD => pause + TAIL,
        (None, _) if next.is_none() => piece.length(),
        _ => {
            let next = next.map_or(said, |next| next - piece.start);
            divide(engine, &piece, words, index + 1, next, true)
        }
    };
    let sound = piece.levels.last_sound(end).max(said);
    Ok(f64::from(
        piece.start + end.min(sound + TAIL).min(piece.length()),
    ))
}

/// Divisa entre a palavra `index` e a anterior, em segundos de `samples`: onde a anterior acaba,
/// se `end`, ou onde ela começa. Na fala corrida é quase o mesmo ponto; se algo entre as duas
/// não soar como nenhuma, cada lado fica com ele, porque sobrar um som é melhor que partir a
/// palavra.
fn divide(engine: &Engine, piece: &Piece, words: &[Word], index: usize, at: f32, end: bool) -> f32 {
    let word = |i: Option<usize>| {
        let word = i.and_then(|i| words.get(i));
        word.map_or(String::new(), |word| normalized(&word.text))
    };
    let around = Around {
        before: [word(index.checked_sub(1)), word(index.checked_sub(2))],
        after: [word(Some(index)), word(Some(index + 1))],
    };
    let hear = |samples: &[f32]| hear(engine, samples);
    let tries = listen_around(&piece.samples, at, &around, hear);
    let (ends, starts) = choose(&tries, &piece.levels, at);
    if end { ends } else { starts }
}

fn hear(engine: &Engine, samples: &[f32]) -> Vec<String> {
    let heard = engine.hear(samples, 0.0).into_iter();
    let words = heard.map(|word| normalized(&word.text));
    words.filter(|word| !word.is_empty()).collect()
}

/// Ouve as pontas do trecho pronto e, enquanto sobrar uma palavra vizinha, aperta um pouco. Se
/// apertar não resolver, fica como estava.
fn tighten(
    audios: &[PathBuf],
    cut: &Cut,
    around: &Around,
    hear: impl Fn(&[f32]) -> Vec<String>,
) -> Result<Cut> {
    const PART: f32 = 4.0;
    const TIMES: usize = 4;
    let mut result = cut.clone();
    for end in [false, true] {
        let mut tighter = result.clone();
        for _ in 0..TIMES {
            let same = tighter.from.file == tighter.to.file;
            let place = if end { tighter.to } else { tighter.from };
            let at = place.at as f32;
            let (from, to) = if end {
                let from = at - PART;
                (
                    if same {
                        from.max(tighter.from.at as f32)
                    } else {
                        from
                    },
                    at,
                )
            } else {
                let to = at + PART;
                (
                    at,
                    if same {
                        to.min(tighter.to.at as f32)
                    } else {
                        to
                    },
                )
            };
            let piece = Piece::read(&mut AacFile::open(&audios[place.file])?, from, to)?;
            let quiet = [0.0; RATE as usize / 5];
            let words = hear(&[&quiet, &piece.samples[..], &quiet].concat());
            let (clean, extra) = if end {
                let second = words.iter().rev().nth(1);
                (around.ends(&words), second == Some(&around.before[0]))
            } else {
                (
                    around.begins(&words),
                    words.get(1) == Some(&around.after[0]),
                )
            };
            if clean {
                result = tighter;
                break;
            }
            if !extra || to - from < 0.3 {
                break;
            }
            if end {
                tighter.to.at -= f64::from(STEP);
            } else {
                tighter.from.at += f64::from(STEP);
            }
        }
    }
    Ok(result)
}

/// O que fica de um lado de um corte em `at`, com um pouco de silêncio na ponta.
fn side(samples: &[f32], at: f32, context: f32, left: bool) -> Vec<f32> {
    const QUIET: usize = RATE as usize / 5;
    let cut = ((at.max(0.0) * SECOND) as usize).min(samples.len());
    let context = (context * SECOND) as usize;
    if left {
        [&samples[cut.saturating_sub(context)..cut], &[0.0; QUIET]].concat()
    } else {
        [
            &[0.0; QUIET],
            &samples[cut..samples.len().min(cut + context)],
        ]
        .concat()
    }
}

/// Palavras em volta de uma divisa, da mais próxima para a mais distante. Vazias onde a gravação
/// começa ou acaba.
struct Around {
    before: [String; 2],
    after: [String; 2],
}

impl Around {
    /// O lado esquerdo termina com a palavra certa? "Porque" vale por "por que".
    fn ends(&self, heard: &[String]) -> bool {
        let [near, far] = &self.before;
        let both = format!("{far}{near}");
        heard.last().is_some_and(|word| {
            !near.is_empty() && word.ends_with(near.as_str()) && both.ends_with(word.as_str())
        })
    }

    fn begins(&self, heard: &[String]) -> bool {
        let [near, far] = &self.after;
        let both = format!("{near}{far}");
        heard.first().is_some_and(|word| {
            !near.is_empty() && word.starts_with(near.as_str()) && both.starts_with(word.as_str())
        })
    }
}

/// Um corte experimentado em `at`: se cada lado soa inteiro e sem sobras do outro.
#[derive(Debug, Clone, Copy, Default)]
struct Try {
    at: f32,
    ends: bool,
    begins: bool,
}

/// Experimenta cortes em volta de `at`. Primeiro espaçados, depois em volta de onde muda.
fn listen_around(
    samples: &[f32],
    at: f32,
    around: &Around,
    hear: impl Fn(&[f32]) -> Vec<String> + Sync,
) -> Vec<Try> {
    let length = samples.len() as f32 / SECOND;
    let count = ((BEFORE + AFTER) / STEP).round() as usize + 1;
    let point = |i: usize| at - BEFORE + i as f32 * STEP;
    let possible = |i: &usize| point(*i) > 0.0 && point(*i) < length;
    let test = |i: usize| {
        let test = Try {
            at: point(i),
            ends: around.ends(&hear(&side(samples, point(i), CONTEXT, true))),
            begins: around.begins(&hear(&side(samples, point(i), CONTEXT, false))),
        };
        (i, test)
    };
    let mut tries = BTreeMap::new();
    let run = |points: Vec<usize>, tries: &mut BTreeMap<usize, Try>| {
        // Dois por vez: o modelo já divide cada um entre vários núcleos.
        let share = points.len().div_ceil(2).max(1);
        thread::scope(|scope| {
            let test = &test;
            let jobs: Vec<_> = points
                .chunks(share)
                .map(|points| scope.spawn(|| points.iter().map(|&i| test(i)).collect::<Vec<_>>()))
                .collect();
            for job in jobs {
                tries.extend(job.join().unwrap_or_default());
            }
        });
    };
    run(
        (0..count).step_by(COARSE).filter(possible).collect(),
        &mut tries,
    );
    let edges = |tries: &BTreeMap<usize, Try>| {
        let end = longest(tries, |t| t.ends).map(|(_, last)| last + 1..last + COARSE);
        let start = longest(tries, |t| t.begins)
            .map(|(first, _)| (first + 1).saturating_sub(COARSE)..first);
        (end, start)
    };
    let missing = |tries: &BTreeMap<usize, Try>, i: &usize| possible(i) && !tries.contains_key(i);
    let needs_end = !around.before[0].is_empty();
    let needs_start = !around.after[0].is_empty();
    let points: Vec<usize> = match edges(&tries) {
        // Uma palavra curta pode ter ficado entre dois pontos.
        (None, _) if needs_end => (0..count).collect(),
        (_, None) if needs_start => (0..count).collect(),
        (end, start) => end.into_iter().chain(start).flatten().collect(),
    };
    let mut points: Vec<usize> = points
        .into_iter()
        .filter(|i| *i < count && missing(&tries, i))
        .collect();
    points.sort_unstable();
    points.dedup();
    run(points, &mut tries);
    tries.into_values().collect()
}

/// Maior sequência de cortes bons: o primeiro e o último.
fn longest(tries: &BTreeMap<usize, Try>, good: impl Fn(&Try) -> bool) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    let mut open: Option<usize> = None;
    for (&i, test) in tries {
        if !good(test) {
            open = None;
            continue;
        }
        let from = *open.get_or_insert(i);
        if best.is_none_or(|(a, b)| i - from > b - a) {
            best = Some((from, i));
        }
    }
    best
}

/// Fim da palavra de antes e início da de depois.
fn choose(tries: &[Try], levels: &Levels, at: f32) -> (f32, f32) {
    let run = |good: fn(&Try) -> bool| {
        let tries = tries.iter().copied().enumerate().collect();
        longest(&tries, good)
    };
    let ends = run(|t| t.ends).map(|(first, last)| (tries[first].at, tries[last].at));
    let begins = run(|t| t.begins).map(|(first, last)| (tries[first].at, tries[last].at));
    let (ends, begins) = match (ends, begins) {
        (Some(ends), Some(begins)) => (ends, begins),
        (Some(ends), None) => (ends, (ends.1 - 0.05, ends.1)),
        (None, Some(begins)) => ((begins.0, begins.0 + 0.05), begins),
        // O modelo costuma marcar a palavra um pouco depois do início dela.
        (None, None) => ((at - 0.1, at), (at - 0.1, at)),
    };
    let (end, start) = (ends.1, begins.0);
    // Cada segundo audível deixado do lado errado pesa como 100 dB: vale se afastar um pouco
    // para achar uma pausa de verdade, mas sem sair de onde a palavra soou inteira. O fim costuma
    // soar limpo até um pouco depois do certo, daí a folga.
    const PULL: f32 = 100.0;
    let starts = levels.quietest(start, end.max(start + 0.04).min(begins.1), |cut| {
        PULL * levels.voiced(start, cut)
    });
    let ends = levels.quietest(start.min(end - 0.04).max(ends.0), end, |cut| {
        PULL * levels.voiced(cut, end - STEP)
    });
    (ends, starts)
}

/// Volume ao longo de um trecho, em dB, a cada 5 ms.
struct Levels {
    db: Vec<f32>,
    /// Abaixo disto, ninguém está falando.
    quiet: f32,
}

impl Levels {
    const HOP: usize = RATE as usize / 200;
    const STEP: f32 = Self::HOP as f32 / SECOND;

    fn new(samples: &[f32]) -> Self {
        let db: Vec<f32> = (0..samples.len() / Self::HOP)
            .map(|i| {
                let center = i * Self::HOP;
                let reach = 2 * Self::HOP;
                let near =
                    &samples[center.saturating_sub(reach)..(center + reach).min(samples.len())];
                let power = near.iter().map(|s| s * s).sum::<f32>() / near.len() as f32;
                10.0 * (power + 1e-9).log10()
            })
            .collect();
        let mut sorted = db.clone();
        sorted.sort_by(f32::total_cmp);
        let part = |share: f32| {
            let level = sorted.get((sorted.len() as f32 * share) as usize);
            level.copied().unwrap_or(-90.0)
        };
        let (floor, loud) = (part(0.05), part(0.95));
        let quiet = floor + (loud - floor) * 0.25;
        Self { db, quiet }
    }

    fn index(at: f32) -> usize {
        (at.max(0.0) / Self::STEP).round() as usize
    }

    fn at(&self, at: f32) -> f32 {
        self.db.get(Self::index(at)).copied().unwrap_or(-90.0)
    }

    fn is_quiet(&self, i: usize) -> bool {
        self.db.get(i).is_none_or(|&db| db <= self.quiet)
    }

    /// Segundos audíveis entre dois pontos.
    fn voiced(&self, from: f32, to: f32) -> f32 {
        let loud = (Self::index(from)..Self::index(to)).filter(|&i| !self.is_quiet(i));
        loud.count() as f32 * Self::STEP
    }

    /// Ponto mais quieto entre dois, somando `extra` ao volume de cada um.
    fn quietest(&self, from: f32, to: f32, extra: impl Fn(f32) -> f32) -> f32 {
        // No silêncio, uma diferença de ruído não importa.
        let cost = |at: f32| self.at(at).max(self.quiet - 15.0) + extra(at);
        (Self::index(from)..=Self::index(to))
            .map(|i| i as f32 * Self::STEP)
            .map(|at| (at, cost(at)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(from.max(0.0), |(at, _)| at)
    }

    /// Onde volta a haver som.
    fn next_sound(&self, from: f32) -> f32 {
        let from = Self::index(from);
        let sound = (from..self.db.len()).find(|&i| !self.is_quiet(i));
        sound.unwrap_or(from) as f32 * Self::STEP
    }

    /// Onde o som acabou.
    fn last_sound(&self, to: f32) -> f32 {
        let to = Self::index(to);
        let sound = (0..to).rev().find(|&i| !self.is_quiet(i));
        sound.map_or(to, |i| i + 1) as f32 * Self::STEP
    }

    /// Início da primeira pausa de verdade, mais longa que as que existem dentro das palavras.
    fn pause_after(&self, from: f32) -> Option<f32> {
        const PAUSE: usize = 70;
        let mut quiet = 0;
        for i in Self::index(from)..self.db.len() {
            quiet = if self.is_quiet(i) { quiet + 1 } else { 0 };
            if quiet == PAUSE {
                return Some((i + 1 - PAUSE) as f32 * Self::STEP);
            }
        }
        None
    }
}

/// O áudio de um trecho, em um arquivo temporário que some junto com ele. É o mesmo som que `save`
/// guarda.
pub struct Clip {
    file: TempPath,
    /// Onde está o trecho no arquivo, em amostras.
    heard: Range<usize>,
    seconds: f64,
}

impl Clip {
    /// Para tocar antes de salvar.
    pub fn path(&self) -> &Path {
        &self.file
    }

    pub fn seconds(&self) -> f64 {
        self.seconds
    }

    /// Salva em M4A.
    pub fn save(&self, path: &Path) -> Result<()> {
        let aac = AacFile::open(&self.file)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        fs::write(path, m4a::wrap(&aac, self.heard.clone()))
            .with_context(|| format!("não foi possível salvar {name}"))
    }
}

/// Tira o trecho das gravações.
pub fn extract(audios: &[PathBuf], cut: &Cut) -> Result<Clip> {
    let mut parts = Vec::new();
    let files = audios.iter().enumerate().take(cut.to.file + 1);
    for (file, audio) in files.skip(cut.from.file) {
        let audio = AacFile::open(audio)?;
        let sample = |at: f64| ((at * f64::from(audio.rate())) as usize).min(audio.len());
        let from = if file == cut.from.file {
            sample(cut.from.at)
        } else {
            0
        };
        let to = if file == cut.to.file {
            sample(cut.to.at)
        } else {
            audio.len()
        };
        parts.push((audio, from..to));
    }
    let rate = parts[0].0.rate();
    let file = tempfile::Builder::new().suffix(".aac").tempfile()?;
    let file = file.into_temp_path();
    let mut writer = AacWriter::create(&file, rate)?;
    let delay = writer.delay()?;
    let mut samples = 0;
    for (audio, range) in &mut parts {
        samples += copy(audio, range.clone(), rate, &mut writer)?;
    }
    writer.finish()?;
    Ok(Clip {
        file,
        heard: delay..delay + samples,
        seconds: samples as f64 / f64::from(rate),
    })
}

/// Copia um trecho, entrando e saindo em poucos milissegundos para não estalar. Devolve quantas
/// amostras saíram.
fn copy(
    audio: &mut AacFile,
    range: Range<usize>,
    rate: u32,
    writer: &mut AacWriter,
) -> Result<usize> {
    let own_rate = audio.rate();
    let resampler = (own_rate != rate)
        .then(|| LinearResampler::create(own_rate as i32, rate as i32).context("resampler"))
        .transpose()?;
    let fade = own_rate as usize / 250;
    let length = range.len();
    let mut done = 0;
    let mut written = 0;
    audio.read(range, |block| {
        let mut block = block.to_vec();
        for (i, sample) in block.iter_mut().enumerate() {
            let edge = (done + i).min(length - 1 - done - i);
            if edge < fade {
                *sample *= (edge as f32 + 0.5) / fade as f32;
            }
        }
        done += block.len();
        if let Some(resampler) = &resampler {
            block = resampler.resample(&block, done == length);
        }
        written += block.len();
        writer.write(&block)
    })?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 4] = ["um", "dois", "tres", "quatro"];
    const SAID: usize = RATE as usize * 4 / 5;

    /// "Palavras" de 0,8 s, uma por segundo, cada uma com o seu volume.
    fn speech(words: usize) -> Vec<f32> {
        let sample = |i: usize| match i % RATE as usize {
            inside if inside < SAID => 0.1 * (i / RATE as usize + 1) as f32,
            _ => 0.0,
        };
        (0..words * RATE as usize).map(sample).collect()
    }

    /// Um modelo que só reconhece palavras quase inteiras.
    fn hear(clip: &[f32]) -> Vec<String> {
        clip.chunk_by(|a, b| a == b)
            .filter(|run| run[0] != 0.0)
            .map(|run| match run.len() * 10 > SAID * 9 {
                true => NAMES[(run[0] * 10.0).round() as usize - 1].to_owned(),
                false => "?".to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_cut_falls_in_the_pause() {
        let samples = speech(4);
        let around = Around {
            before: ["dois".into(), "um".into()],
            after: ["tres".into(), "quatro".into()],
        };
        // O modelo erra o horário, para mais ou para menos.
        for at in [1.8, 2.0, 2.2] {
            let tries = listen_around(&samples, at, &around, hear);
            assert!(tries.len() < 28, "{}", tries.len());
            let (end, start) = choose(&tries, &Levels::new(&samples), at);
            assert!((1.78..2.02).contains(&end), "{at}: {end}");
            assert!((1.78..2.02).contains(&start), "{at}: {start}");
        }
    }

    #[test]
    fn levels_know_where_the_sound_is() {
        let levels = Levels::new(&speech(3));
        assert!((levels.next_sound(0.9) - 1.0).abs() < 0.03);
        assert!((levels.last_sound(0.95) - 0.8).abs() < 0.03);
        assert!((levels.voiced(0.0, 1.0) - 0.8).abs() < 0.03);
        assert_eq!(levels.pause_after(0.0), None);
    }

    #[test]
    fn joined_words_count_as_the_same() {
        let around = Around {
            before: ["por".into(), "sobre".into()],
            after: ["que".into(), "todo".into()],
        };
        let words = |w: &[&str]| w.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        assert!(around.ends(&words(&["falar", "sobrepor"])));
        assert!(around.begins(&words(&["que", "todo"])));
        assert!(!around.begins(&words(&["porque"])));
        assert!(!around.ends(&words(&["sobre"])));
        assert!(!around.ends(&[]));
    }

    #[test]
    fn saves_exactly_the_piece() {
        let dir = tempfile::tempdir().unwrap();
        let audios: Vec<PathBuf> = [("a.aac", 48_000), ("b.aac", 16_000)]
            .into_iter()
            .map(|(name, rate)| {
                let path = dir.path().join(name);
                let mut writer = AacWriter::create(&path, rate).unwrap();
                let tone = |i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.3;
                writer
                    .write(&(0..2 * rate).map(tone).collect::<Vec<_>>())
                    .unwrap();
                writer.finish().unwrap();
                path
            })
            .collect();
        let place = |file, at| Place { file, at };
        let cut = Cut {
            from: place(0, 0.5),
            to: place(0, 1.25),
        };
        let clip = extract(&audios, &cut).unwrap();
        assert!((clip.seconds() - 0.75).abs() < 1e-3);
        let path = dir.path().join("corte.m4a");
        clip.save(&path).unwrap();
        let size = fs::metadata(&path).unwrap().len();
        assert!((8_000..14_000).contains(&size), "{size}");
        let mut samples = Vec::new();
        crate::media::read(&path, |block| {
            samples.extend(block);
            true
        })
        .unwrap();
        // Este leitor não segue a marca de onde o som começa e termina, então ela é aplicada aqui.
        assert!(samples.len() - clip.heard.end < 1024);
        let samples = &samples[clip.heard.clone()];
        assert_eq!(samples.len(), 36_000);
        let loud = |s: &f32| s.abs() > 0.05;
        assert!(samples.iter().position(loud).unwrap() < 480);
        assert!(samples.iter().rposition(loud).unwrap() > 35_000);
        // Entra sem estalo, e o meio fica inteiro.
        assert!(samples[0].abs() < 0.02, "{}", samples[0]);
        let peak = samples.iter().fold(0.0f32, |p, s| p.max(s.abs()));
        assert!((0.27..0.34).contains(&peak), "{peak}");

        // De um arquivo ao outro, com taxas diferentes.
        let cut = Cut {
            from: place(0, 1.0),
            to: place(1, 1.0),
        };
        let first = AacFile::open(&audios[0]).unwrap().seconds();
        let clip = extract(&audios, &cut).unwrap();
        let length = clip.seconds();
        assert!((length - first).abs() < 0.01, "{length}");
        // O que toca antes de salvar é o mesmo arquivo, e ele some depois.
        let preview = clip.path().to_owned();
        assert!(AacFile::open(&preview).unwrap().seconds() >= length);
        drop(clip);
        assert!(!preview.exists());
    }
}
