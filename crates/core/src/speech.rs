//! Transcrição local em dois passos.
//!
//! 1. **Ao vivo:** o Parakeet, rápido, transcreve de novo o bloco em andamento várias vezes por
//!    segundo. Usar o bloco inteiro, e não só a última frase, dá contexto e reduz erros.
//! 2. **Revisão:** o Cohere Transcribe, mais preciso e mais lento, refaz cada bloco fechado em
//!    segundo plano.
//!
//! O Parakeet não aceita um idioma e às vezes muda sozinho para o inglês. Quando isso acontece, o
//! Cohere, que obedece ao idioma do projeto, assume também a prévia.

use crate::{
    Event, Language, PARAGRAPH_PAUSE, Setup, Sink,
    conversation::{Turn, Word, normalized},
    models::ModelPaths,
    people::{self, Gender, Segment, ToneMeter},
    speakers::{self, Operators},
    voices::{self, Heard},
};
use anyhow::{Context, Result};
use sherpa_onnx::*;
use std::{
    path::Path,
    sync::{Mutex, OnceLock, PoisonError},
};

pub const RATE: i32 = 16_000;
const SECOND: usize = RATE as usize;
const WINDOW: usize = 512;
/// Áudio mantido em volta da fala, para não cortar sílabas.
const PADDING: usize = SECOND * 3 / 10;
/// A partir daqui, o bloco fecha na próxima pausa.
const BLOCK_TARGET: usize = SECOND * 20;
/// O mesmo, se o modelo ao vivo saiu do idioma: um bloco novo costuma trazê-lo de volta, e o de
/// revisão, mais lento, só acompanha a fala em trechos curtos.
const DRIFTED_TARGET: usize = SECOND * 6;

pub struct Engine {
    live: OfflineRecognizer,
    /// Um trecho por vez: dois ao mesmo tempo só disputariam o processador.
    reviewer: OnceLock<Mutex<OfflineRecognizer>>,
    vad_model: String,
    voices: SpeakerEmbeddingExtractor,
    diarizer: OfflineSpeakerDiarization,
}

fn threads(max: usize) -> i32 {
    std::thread::available_parallelism().map_or(4, |n| (n.get() / 3).clamp(1, max)) as i32
}

/// Transcreve com o modelo de revisão, no idioma pedido.
fn transcribe(reviewer: &OfflineRecognizer, samples: &[f32], language: Language) -> String {
    let stream = reviewer.create_stream();
    stream.set_option("language", language.code());
    stream.accept_waveform(RATE, samples);
    reviewer.decode(&stream);
    stream
        .get_result()
        .map(|r| r.text.trim().to_owned())
        .unwrap_or_default()
}

fn decode(recognizer: &OfflineRecognizer, samples: &[f32]) -> Option<OfflineRecognizerResult> {
    let stream = recognizer.create_stream();
    stream.accept_waveform(RATE, samples);
    recognizer.decode(&stream);
    stream.get_result()
}

/// Junta os pedaços de palavra do modelo ao vivo, com o horário contado a partir de `start`.
fn timed_words(result: &OfflineRecognizerResult, start: f32) -> Vec<Word> {
    let times = result.timestamps.as_deref().unwrap_or_default();
    let mut words: Vec<Word> = Vec::new();
    for (token, at) in result.tokens.iter().zip(times) {
        let piece = token.trim_start_matches([' ', '▁']);
        match words.last_mut() {
            Some(word) if piece.len() == token.len() => word.text.push_str(piece),
            _ => words.push(Word {
                text: piece.to_owned(),
                at: start + at,
            }),
        }
    }
    words
}

impl Engine {
    pub fn load(paths: &ModelPaths) -> Result<Self> {
        let file = |name: &str| Some(paths.asr.join(name).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: file("encoder.int8.onnx"),
            decoder: file("decoder.int8.onnx"),
            joiner: file("joiner.int8.onnx"),
        };
        config.model_config.tokens = file("tokens.txt");
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = threads(6);
        Ok(Self {
            live: OfflineRecognizer::create(&config)
                .context("não foi possível carregar o modelo de fala")?,
            reviewer: OnceLock::new(),
            vad_model: paths.vad.to_string_lossy().into_owned(),
            voices: speakers::load_extractor(&paths.speaker)?,
            diarizer: speakers::load_diarizer(&paths.turns, &paths.speaker, threads(6))?,
        })
    }

    /// Liga a revisão. Pode ser chamado a qualquer momento, até durante uma gravação.
    pub fn load_reviewer(&self, dir: &Path) -> Result<()> {
        let file = |name: &str| Some(dir.join(name).to_string_lossy().into_owned());
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.cohere_transcribe = OfflineCohereTranscribeModelConfig {
            encoder: file("encoder.int8.onnx"),
            decoder: file("decoder.int8.onnx"),
            // Trocado em cada trecho pelo idioma do projeto.
            language: Some(Language::default().code().into()),
            use_punct: true,
            use_itn: true,
        };
        config.model_config.tokens = file("tokens.txt");
        config.model_config.num_threads = threads(10);
        let reviewer = OfflineRecognizer::create(&config)
            .context("não foi possível carregar o modelo de revisão")?;
        let _ = self.reviewer.set(Mutex::new(reviewer));
        Ok(())
    }

    pub fn can_review(&self) -> bool {
        self.reviewer.get().is_some()
    }

    /// Palavras de um trecho que começa em `start` segundos, com horário. Só o modelo ao vivo
    /// informa horários, então o texto pode diferir do revisado.
    pub fn hear(&self, samples: &[f32], start: f32) -> Vec<Word> {
        decode(&self.live, samples)
            .map(|r| timed_words(&r, start))
            .unwrap_or_default()
    }

    /// Prévia de um trecho. Se o modelo ao vivo sair do idioma, marca `drifted` e passa a vez ao
    /// de revisão, que continua até `drifted` ser desmarcado. `None` se ele estiver ocupado.
    fn preview(&self, samples: &[f32], language: Language, drifted: &mut bool) -> Option<String> {
        let live = || {
            decode(&self.live, samples)
                .map(|r| r.text.trim().to_owned())
                .unwrap_or_default()
        };
        let Some(reviewer) = self.reviewer.get() else {
            return Some(live());
        };
        if !*drifted {
            let text = live();
            if !language.is_foreign(&text) {
                return Some(text);
            }
            *drifted = true;
        }
        let text = transcribe(&*reviewer.try_lock().ok()?, samples, language);
        (!text.is_empty() && !is_stuck(&text)).then_some(text)
    }

    /// Compara o bloco com uma segunda transcrição, mais precisa.
    pub fn review(&self, block: &Block, language: Language) -> Review {
        let Some(reviewer) = self.reviewer.get() else {
            return Review::Keep;
        };
        let reviewer = reviewer.lock().unwrap_or_else(PoisonError::into_inner);
        let reviewed = transcribe(&reviewer, &block.samples, language);
        if !is_stuck(&reviewed) {
            return judge(reviewed, &block.text, language);
        }
        // Preso numa repetição, ele engole o que vem depois. Trechos menores costumam destravar.
        let Some(middle) = widest_gap(&block.heard) else {
            return Review::Keep;
        };
        let cut =
            ((block.heard[middle].at - block.from) * RATE as f32 - 0.1 * RATE as f32) as usize;
        let (before, after) = block.samples.split_at(cut.min(block.samples.len()));
        let (first, second) = block.heard.split_at(middle);
        let mut text = String::new();
        for (samples, heard) in [(before, first), (after, second)] {
            let live = heard.iter().map(|w| &*w.text).collect::<Vec<_>>().join(" ");
            let reviewed = transcribe(&reviewer, samples, language);
            let part = match judge(reviewed, &live, language) {
                Review::Replace(part) if !is_stuck(&part) => part,
                _ => live,
            };
            crate::append(&mut text, &part, 0.0);
        }
        Review::Replace(text)
    }

    /// Separa a gravação inteira em turnos de fala. Cada turno aponta para uma pessoa, e a lista
    /// traz o que o tom da voz de cada uma indica. As vozes vêm na mesma ordem.
    pub fn turns(&self, samples: &[f32]) -> (Vec<Turn>, Vec<Option<Gender>>, Vec<Heard>) {
        let Some(result) = self.diarizer.process(samples) else {
            return Default::default();
        };
        let meter = ToneMeter::default();
        let mut turns = Vec::new();
        let mut segments = Vec::new();
        let mut tones = Vec::new();
        for part in result.sort_by_start_time() {
            let at = |seconds: f32| ((seconds * RATE as f32) as usize).min(samples.len());
            let (from, to) = (at(part.start), at(part.end));
            let heard = &samples[from.min(to)..to];
            // Dez segundos já descrevem bem uma voz.
            let tone = meter.frames(&heard[..heard.len().min(10 * SECOND)]);
            segments.push(Segment {
                seconds: part.end - part.start,
                voice: speakers::listen(&self.voices, RATE, heard).map(|v| v.embedding),
                tone: people::typical_tone(tone.clone()),
            });
            tones.push(tone);
            turns.push(Turn {
                start: part.start,
                end: part.end,
                speaker: 0,
            });
        }
        let people = people::group(&segments);
        let count = people.iter().max().map_or(0, |last| last + 1);
        let mut frames = vec![Vec::new(); count];
        for ((turn, tone), &person) in turns.iter_mut().zip(tones).zip(&people) {
            turn.speaker = person;
            frames[person].extend(tone);
        }
        let gender = |f| people::typical_tone(f).and_then(Gender::from_tone);
        let voices = voices::gather(&segments, &people, |i| {
            let at = |seconds: f32| ((seconds * RATE as f32) as usize).min(samples.len());
            let from = at(turns[i].start);
            let to = at(turns[i].end).clamp(from, from + voices::SAMPLE_SECONDS * SECOND);
            samples[from..to].to_vec()
        });
        (turns, frames.into_iter().map(gender).collect(), voices)
    }
}

#[derive(Debug, PartialEq)]
pub enum Review {
    /// Fica o texto ao vivo.
    Keep,
    Replace(String),
    /// Trecho mínimo em que os modelos ouviram coisas diferentes: provavelmente ruído.
    Doubt,
}

/// Verdadeiro se um trecho de até quatro palavras se repete muitas vezes seguidas.
fn is_stuck(text: &str) -> bool {
    const REPEATS: usize = 8;
    let words: Vec<String> = text.split_whitespace().map(normalized).collect();
    (1..=4).any(|period| {
        let mut run = 0;
        words.iter().zip(words.iter().skip(period)).any(|(a, b)| {
            run = if a == b { run + 1 } else { 0 };
            run >= period * (REPEATS - 1)
        })
    })
}

/// Palavra que vem depois da maior pausa na metade central do trecho.
fn widest_gap(heard: &[Word]) -> Option<usize> {
    let quarter = heard.len() / 4;
    (quarter.max(1)..heard.len() - quarter).max_by(|&a, &b| {
        let gap = |i: usize| heard[i].at - heard[i - 1].at;
        gap(a).total_cmp(&gap(b))
    })
}

/// O revisor é mais preciso, mas pode inventar frases a partir de ruído. Dois modelos
/// diferentes raramente inventam a mesma coisa, então ele só vale quando os dois concordam.
/// A exceção é o modelo ao vivo ter mudado de idioma: aí discordar é o esperado.
fn judge(reviewed: String, live: &str, language: Language) -> Review {
    let words = |text: &str| -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let (new, old) = (words(&reviewed), words(live));
    let mut unmatched = old.clone();
    let shared = new
        .iter()
        .filter(|word| {
            let found = unmatched.iter().position(|w| w == *word);
            found.map(|i| unmatched.swap_remove(i)).is_some()
        })
        .count();
    let agreement = shared as f32 / new.len().max(old.len()).max(1) as f32;
    let similar_length = new.len() * 3 >= old.len() && new.len() <= old.len() * 3;
    let drifted = language.is_foreign(live) && !language.is_foreign(&reviewed);
    if agreement >= 0.4 || (drifted && similar_length && !new.is_empty()) {
        Review::Replace(reviewed)
    } else if old.len() <= 2 {
        Review::Doubt
    } else {
        Review::Keep
    }
}

/// Bloco fechado, pronto para revisão.
pub struct Block {
    pub index: usize,
    pub samples: Vec<f32>,
    pub text: String,
    /// Palavras de `text`, com horário.
    pub heard: Vec<Word>,
    pub pause: f32,
    /// Início da fala, em segundos.
    pub at: f32,
    /// Início de `samples`, em segundos; um pouco antes da fala.
    pub from: f32,
    /// `text` já veio do modelo de revisão.
    pub reviewed: bool,
}

/// Posições são contadas em amostras desde o início da gravação.
pub struct Live<'a> {
    engine: &'a Engine,
    setup: Setup,
    vad: VoiceActivityDetector,
    sink: Sink,
    /// Amostras ainda não entregues ao VAD (menos que uma janela).
    carry: Vec<f32>,
    /// Áudio do bloco aberto, ou só a margem recente quando não há fala.
    audio: Vec<f32>,
    audio_start: usize,
    /// Início e fim da fala já confirmada no bloco aberto.
    open: Option<(usize, usize)>,
    last_end: usize,
    last_partial: usize,
    /// O modelo ao vivo saiu do idioma no bloco aberto.
    drifted: bool,
    blocks: usize,
    operators: Operators,
    /// Trechos dos operadores, com um pouco do áudio, para reconhecer as vozes depois.
    heard: Vec<(Segment, Vec<f32>)>,
}

/// Num ditado longo, os primeiros trechos já descrevem as vozes.
const HEARD_SEGMENTS: usize = 200;
const HEARD_SAMPLES: usize = 40;

impl<'a> Live<'a> {
    pub fn new(engine: &'a Engine, setup: Setup, sink: Sink) -> Result<Self> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(engine.vad_model.clone()),
                threshold: setup.mode.speech_threshold(),
                min_silence_duration: 0.5,
                min_speech_duration: 0.2,
                window_size: WINDOW as i32,
                max_speech_duration: 15.0,
            },
            sample_rate: RATE,
            num_threads: 1,
            ..Default::default()
        };
        Ok(Self {
            engine,
            setup,
            vad: VoiceActivityDetector::create(&config, 60.0)
                .context("não foi possível carregar o detector de voz")?,
            sink,
            carry: Vec::new(),
            audio: Vec::new(),
            audio_start: 0,
            open: None,
            last_end: 0,
            last_partial: 0,
            drifted: false,
            blocks: 0,
            operators: Operators::default(),
            heard: Vec::new(),
        })
    }

    fn now(&self) -> usize {
        self.audio_start + self.audio.len()
    }

    /// Recebe áudio mono a 16 kHz e devolve os blocos que fecharam.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Block> {
        let mut closed = Vec::new();
        self.carry.extend_from_slice(samples);
        while self.carry.len() >= WINDOW {
            let window: Vec<f32> = self.carry.drain(..WINDOW).collect();
            self.vad.accept_waveform(&window);
            self.audio.extend(window);
            closed.extend(self.advance());
        }
        closed
    }

    fn advance(&mut self) -> Vec<Block> {
        let mut closed = self.take_segments();
        if !self.vad.detected() {
            closed.extend(self.close_if_paused());
        }
        closed
    }

    fn close_if_paused(&mut self) -> Option<Block> {
        match self.open {
            Some((start, end)) => {
                let target = if self.drifted {
                    DRIFTED_TARGET
                } else {
                    BLOCK_TARGET
                };
                let long = end - start >= target;
                let paused = self.now() - end >= (PARAGRAPH_PAUSE * RATE as f32) as usize;
                if long || paused {
                    self.close(self.now())
                } else {
                    None
                }
            }
            None => {
                // Folga maior que a margem: o VAD só avisa um pouco depois de a fala começar.
                let keep = SECOND;
                self.discard_until(self.now().saturating_sub(keep));
                None
            }
        }
    }

    fn take_segments(&mut self) -> Vec<Block> {
        let mut closed = Vec::new();
        while let Some(segment) = self.vad.front() {
            self.vad.pop();
            let start = segment.start().max(0) as usize;
            let end = start + segment.n() as usize;
            if !self.setup.mode.filters_background() || self.is_operator(segment.samples()) {
                self.open = Some((self.open.map_or(start, |(first, _)| first), end));
                continue;
            }
            // Fecha antes, para a fala de fundo não entrar no áudio do bloco.
            closed.extend(self.close(start));
            let text = self
                .engine
                .preview(segment.samples(), self.setup.language, &mut false)
                .unwrap_or_default();
            if !text.is_empty() {
                (self.sink)(Event::Background {
                    text,
                    at: start as f32 / RATE as f32,
                });
            }
            (self.sink)(Event::Partial(String::new()));
            self.discard_until(end);
        }
        closed
    }

    fn is_operator(&mut self, samples: &[f32]) -> bool {
        // Curto demais para reconhecer a voz: fica com o operador.
        let Some(voice) = speakers::listen(&self.engine.voices, RATE, samples) else {
            return true;
        };
        let embedding = voice.embedding.clone();
        let accepted = self.operators.accept(voice);
        if accepted && self.heard.len() < HEARD_SEGMENTS {
            let keep = match self.heard.len() < HEARD_SAMPLES {
                true => samples.len().min(voices::SAMPLE_SECONDS * SECOND),
                false => 0,
            };
            let segment = Segment {
                seconds: samples.len() as f32 / RATE as f32,
                voice: Some(embedding),
                tone: None,
            };
            self.heard.push((segment, samples[..keep].to_vec()));
        }
        accepted
    }

    /// Quem ditou. Numa conversa, quem sabe é [`Engine::turns`].
    pub fn voices(self) -> Vec<Heard> {
        let (segments, samples): (Vec<_>, Vec<_>) = self.heard.into_iter().unzip();
        let people = people::group(&segments);
        voices::gather(&segments, &people, |i| samples[i].clone())
    }

    /// Atualiza a hipótese ao vivo. Chame só quando não houver áudio na fila.
    pub fn refresh_partial(&mut self) {
        let speaking = self.vad.detected();
        let every = (self.setup.mode.preview_every().as_secs_f32() * RATE as f32) as usize;
        if (speaking || self.open.is_some()) && self.now() >= self.last_partial + every {
            // Em silêncio, uma última passada basta para fechar a frase.
            if !speaking
                && self
                    .open
                    .is_some_and(|(_, end)| self.last_partial > end + PADDING)
            {
                return;
            }
            self.last_partial = self.now();
            let language = self.setup.language;
            let text = self
                .engine
                .preview(&self.audio, language, &mut self.drifted);
            // Sem texto no idioma certo, a prévia anterior continua na tela.
            if let Some(text) = text {
                (self.sink)(Event::Partial(text));
            }
        }
    }

    pub fn finish(&mut self) -> Vec<Block> {
        if !self.carry.is_empty() {
            self.carry.resize(WINDOW, 0.0);
            self.vad.accept_waveform(&self.carry);
            self.audio.append(&mut self.carry);
        }
        self.vad.flush();
        let mut closed = self.take_segments();
        closed.extend(self.close(self.now()));
        closed
    }

    /// Fecha o bloco aberto sem usar áudio a partir de `limit`.
    fn close(&mut self, limit: usize) -> Option<Block> {
        let (start, end) = self.open.take()?;
        self.drifted = false;
        let from = start.saturating_sub(PADDING).max(self.audio_start);
        let to = (end + PADDING).min(limit).min(self.now()).max(from);
        let samples = self.audio[from - self.audio_start..to - self.audio_start].to_vec();
        self.discard_until(end);
        let seconds = |position: usize| position as f32 / RATE as f32;
        let (text, heard) = decode(&self.engine.live, &samples)
            .map(|r| (r.text.trim().to_owned(), timed_words(&r, seconds(from))))
            .unwrap_or_default();
        if text.is_empty() {
            (self.sink)(Event::Partial(String::new()));
            return None;
        }
        let pause = seconds(start.saturating_sub(self.last_end));
        self.last_end = end;
        let index = self.blocks;
        self.blocks += 1;
        let mut block = Block {
            index,
            samples,
            text,
            heard,
            pause,
            at: seconds(start),
            from: seconds(from),
            reviewed: false,
        };
        // Revisa já, para o texto no idioma errado nem aparecer.
        let language = self.setup.language;
        if language.is_foreign(&block.text)
            && let Review::Replace(text) = self.engine.review(&block, language)
        {
            block.text = text;
            block.reviewed = true;
        }
        (self.sink)(Event::Final {
            text: block.text.clone(),
            pause,
        });
        Some(block)
    }

    fn discard_until(&mut self, position: usize) {
        let count = position
            .saturating_sub(self.audio_start)
            .min(self.audio.len());
        self.audio.drain(..count);
        self.audio_start += count;
    }
}

#[cfg(test)]
mod tests {
    use super::{Language, Review, Word, is_stuck, judge, widest_gap};

    #[test]
    fn detects_a_stuck_reviewer() {
        assert!(is_stuck(&format!(
            "Já tomou anestesia? {}",
            "não, ".repeat(40)
        )));
        assert!(is_stuck(&"entra aí, ".repeat(9)));
        assert!(!is_stuck(
            "Ela fala: entra, entra, entra. Não, não, não, não!"
        ));
        assert!(!is_stuck(""));
    }

    #[test]
    fn splits_at_the_longest_central_pause() {
        let words = |times: &[f32]| -> Vec<Word> {
            let word = |&at| Word {
                text: "a".into(),
                at,
            };
            times.iter().map(word).collect()
        };
        let long_edges = words(&[0.0, 5.0, 5.5, 6.0, 8.0, 8.5, 9.0, 15.0]);
        assert_eq!(widest_gap(&long_edges), Some(4));
        assert_eq!(widest_gap(&words(&[0.0])), None);
        assert_eq!(widest_gap(&[]), None);
    }

    #[test]
    fn reviewer_needs_agreement() {
        let judge = |new: &str, live: &str| judge(new.to_owned(), live, Language::Portuguese);
        let live = "Um dias em Salvador. E depois a gente vai para o Recife. Tá bom.";
        let better = "Beleza. Três dias em Salvador. E depois a gente vai pra Recife. Tá bom.";
        assert_eq!(judge(better, live), Review::Replace(better.into()));
        assert_eq!(judge("", live), Review::Keep);
        assert_eq!(judge("Um dias", live), Review::Keep);
        assert_eq!(judge(&"vai ".repeat(60), live), Review::Keep);
        assert_eq!(judge("Sim.", "sim"), Review::Replace("Sim.".into()));
        assert_eq!(judge("Oi, tudo bom?", "Oh"), Review::Doubt);
        assert_eq!(judge("", "Oh"), Review::Doubt);

        // O modelo ao vivo passou a falar inglês: vale a revisão, se ela estiver no idioma.
        let live = "The policier military has an emprego for a day today.";
        let right = "O policial militar, ele tem um emprego para a vida toda.";
        assert_eq!(judge(right, live), Review::Replace(right.into()));
        assert_eq!(judge("", live), Review::Keep);
        assert_eq!(judge("Tchau.", live), Review::Keep);
        assert_eq!(
            judge("He will be there with all of them.", live),
            Review::Keep
        );
    }
}
