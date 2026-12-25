//! Transcrição local: o VAD separa as frases e o Parakeet transcreve cada uma.
//!
//! O modelo não é de streaming. O efeito "ao vivo" vem de transcrever de novo, várias
//! vezes por segundo, a frase que ainda está sendo falada.

use crate::{Event, Sink, models::ModelPaths};
use anyhow::{Context, Result};
use sherpa_onnx::*;

pub const RATE: i32 = 16_000;
const WINDOW: usize = 512;
/// Áudio novo necessário para refazer a hipótese parcial.
const PARTIAL_EVERY: usize = RATE as usize / 2;
/// Quanto guardar antes do início da fala, para não cortar a primeira sílaba.
const PRE_ROLL: usize = RATE as usize * 2 / 5;

pub struct Engine {
    recognizer: OfflineRecognizer,
    vad_model: String,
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
        config.model_config.num_threads =
            std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8)) as i32;
        Ok(Self {
            recognizer: OfflineRecognizer::create(&config)
                .context("não foi possível carregar o modelo de fala")?,
            vad_model: paths.vad.to_string_lossy().into_owned(),
        })
    }

    pub fn transcribe(&self, samples: &[f32]) -> String {
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(RATE, samples);
        self.recognizer.decode(&stream);
        stream
            .get_result()
            .map(|r| r.text.trim().to_owned())
            .unwrap_or_default()
    }
}

pub struct Live<'a> {
    engine: &'a Engine,
    vad: VoiceActivityDetector,
    sink: Sink,
    /// Amostras ainda não entregues ao VAD (menos que uma janela).
    carry: Vec<f32>,
    /// Áudio desde o fim da última frase; `pending[0]` é a amostra `pending_start`.
    pending: Vec<f32>,
    pending_start: usize,
    last_partial_len: usize,
    last_end: usize,
}

impl<'a> Live<'a> {
    pub fn new(engine: &'a Engine, sink: Sink) -> Result<Self> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: Some(engine.vad_model.clone()),
                threshold: 0.5,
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
            vad: VoiceActivityDetector::create(&config, 60.0)
                .context("não foi possível carregar o detector de voz")?,
            sink,
            carry: Vec::new(),
            pending: Vec::new(),
            pending_start: 0,
            last_partial_len: 0,
            last_end: 0,
        })
    }

    /// Recebe áudio mono a 16 kHz.
    pub fn push(&mut self, samples: &[f32]) {
        self.carry.extend_from_slice(samples);
        let ready = self.carry.len() / WINDOW * WINDOW;
        for window in self.carry[..ready].as_chunks::<WINDOW>().0 {
            self.vad.accept_waveform(window);
        }
        self.pending.extend(self.carry.drain(..ready));
        self.take_segments();
        if !self.vad.detected() {
            let excess = self.pending.len().saturating_sub(PRE_ROLL);
            self.discard(excess);
        }
    }

    /// Atualiza a hipótese parcial. Chame só quando não houver áudio na fila.
    pub fn refresh_partial(&mut self) {
        if self.vad.detected() && self.pending.len() >= self.last_partial_len + PARTIAL_EVERY {
            self.last_partial_len = self.pending.len();
            let text = self.engine.transcribe(&self.pending);
            (self.sink)(Event::Partial(text));
        }
    }

    pub fn finish(mut self) {
        let rest = std::mem::take(&mut self.carry);
        if !rest.is_empty() {
            let mut window = rest;
            window.resize(WINDOW, 0.0);
            self.vad.accept_waveform(&window);
        }
        self.vad.flush();
        self.take_segments();
    }

    fn take_segments(&mut self) {
        while let Some(segment) = self.vad.front() {
            let start = segment.start().max(0) as usize;
            let end = start + segment.n() as usize;
            let text = self.engine.transcribe(segment.samples());
            if text.is_empty() {
                (self.sink)(Event::Partial(String::new()));
            } else {
                let pause = start.saturating_sub(self.last_end) as f32 / RATE as f32;
                self.last_end = end;
                (self.sink)(Event::Final { text, pause });
            }
            self.vad.pop();
            self.discard(end.saturating_sub(self.pending_start));
        }
    }

    fn discard(&mut self, count: usize) {
        let count = count.min(self.pending.len());
        if count > 0 {
            self.pending.drain(..count);
            self.pending_start += count;
            self.last_partial_len = 0;
        }
    }
}
