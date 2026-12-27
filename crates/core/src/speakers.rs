//! Quem está falando com o app, e quem só está por perto.
//!
//! O áudio nunca é filtrado: isolar vozes antes de transcrever estraga palavras. Aqui só se
//! decide a quem pertence cada trecho, e na dúvida ele é do operador.

use anyhow::{Context, Result};
use sherpa_onnx::*;
use std::{collections::VecDeque, path::Path};

/// Só é fundo o trecho que está ao menos este tanto abaixo do volume dos operadores...
const FAR_DB: f32 = 10.0;
/// ...e cuja voz não se parece com a de nenhum deles.
const SAME_VOICE: f32 = 0.35;
const REMEMBERED: usize = 40;
/// Distância que separa vozes ao dividir a gravação. Baixa de propósito: é melhor dividir demais,
/// porque [`people::group`](crate::people::group) junta depois, comparando trecho a trecho.
const NEW_VOICE: f32 = 0.4;

#[derive(Debug, Clone)]
pub struct Voice {
    pub level: f32,
    /// Vetor unitário.
    pub embedding: Vec<f32>,
}

pub fn load_extractor(model: &Path) -> Result<SpeakerEmbeddingExtractor> {
    SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
        model: Some(model.to_string_lossy().into_owned()),
        num_threads: 2,
        ..Default::default()
    })
    .context("não foi possível carregar o modelo de vozes")
}

/// Divide uma gravação pronta em trechos de uma voz só.
pub fn load_diarizer(
    turns: &Path,
    voices: &Path,
    threads: i32,
) -> Result<OfflineSpeakerDiarization> {
    let file = |path: &Path| Some(path.to_string_lossy().into_owned());
    let mut config = OfflineSpeakerDiarizationConfig::default();
    config.segmentation.pyannote.model = file(turns);
    config.segmentation.num_threads = threads;
    config.embedding.model = file(voices);
    config.embedding.num_threads = threads;
    config.clustering.threshold = NEW_VOICE;
    config.min_duration_on = 0.2;
    config.min_duration_off = 0.3;
    OfflineSpeakerDiarization::create(&config)
        .context("não foi possível carregar o modelo de falantes")
}

pub fn listen(extractor: &SpeakerEmbeddingExtractor, rate: i32, samples: &[f32]) -> Option<Voice> {
    let stream = extractor.create_stream()?;
    stream.accept_waveform(rate, samples);
    stream.input_finished();
    if !extractor.is_ready(&stream) {
        return None;
    }
    let mut embedding = extractor.compute(&stream)?;
    let norm = embedding.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm <= f32::EPSILON {
        return None;
    }
    embedding.iter_mut().for_each(|x| *x /= norm);
    Some(Voice {
        level: speech_level(rate, samples),
        embedding,
    })
}

/// Volume da fala em dB: percentil 90 de quadros de 30 ms, para as pausas não pesarem.
fn speech_level(rate: i32, samples: &[f32]) -> f32 {
    let frame = (rate as usize * 30 / 1000).max(1);
    let mut powers: Vec<f32> = samples
        .chunks(frame)
        .map(|f| f.iter().map(|s| s * s).sum::<f32>() / f.len() as f32)
        .collect();
    powers.sort_by(f32::total_cmp);
    let power = powers.get(powers.len() * 9 / 10).copied().unwrap_or(0.0);
    10.0 * (power + 1e-12).log10()
}

/// Vozes aceitas nesta gravação. Uma ou várias pessoas, sem cadastro prévio.
#[derive(Default)]
pub struct Operators {
    voices: VecDeque<Voice>,
}

impl Operators {
    /// Diz se o trecho é de um operador e, se for, passa a reconhecer essa voz.
    pub fn accept(&mut self, voice: Voice) -> bool {
        if self.is_background(&voice) {
            return false;
        }
        if self.voices.len() == REMEMBERED {
            self.voices.pop_front();
        }
        self.voices.push_back(voice);
        true
    }

    fn is_background(&self, voice: &Voice) -> bool {
        let Some(usual) = self.usual_level() else {
            return false;
        };
        let likeness = |known: &Voice| -> f32 {
            known
                .embedding
                .iter()
                .zip(&voice.embedding)
                .map(|(a, b)| a * b)
                .sum()
        };
        voice.level < usual - FAR_DB && self.voices.iter().all(|k| likeness(k) < SAME_VOICE)
    }

    /// Mediana, para um grito ou um cochicho não mudar a referência.
    fn usual_level(&self) -> Option<f32> {
        let mut levels: Vec<f32> = self.voices.iter().map(|v| v.level).collect();
        levels.sort_by(f32::total_cmp);
        levels.get(levels.len() / 2).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(level: f32, x: f32, y: f32) -> Voice {
        Voice {
            level,
            embedding: vec![x, y],
        }
    }

    #[test]
    fn only_quiet_strangers_are_background() {
        let mut operators = Operators::default();
        assert!(operators.accept(voice(-20.0, 1.0, 0.0)), "primeira voz");
        assert!(
            operators.accept(voice(-24.0, 0.0, 1.0)),
            "segunda pessoa perto"
        );
        assert!(
            operators.accept(voice(-45.0, 1.0, 0.0)),
            "operador cochichando"
        );
        assert!(
            !operators.accept(voice(-40.0, -1.0, 0.0)),
            "conversa distante"
        );
        assert!(
            operators.accept(voice(-22.0, -1.0, 0.0)),
            "a mesma pessoa se aproxima"
        );
        assert!(
            operators.accept(voice(-40.0, -1.0, 0.0)),
            "e agora é conhecida"
        );
    }
}
