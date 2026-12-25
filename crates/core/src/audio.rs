//! Microfone → AAC em disco → transcrição, cada etapa na sua thread.
//!
//! O arquivo de áudio nunca espera pela transcrição: se o reconhecimento atrasar, só a
//! fila dele cresce.

use crate::{
    Event, Sink,
    speech::{Engine, Live, RATE},
};
use anyhow::{Context, Result, anyhow, bail};
use cpal::{
    ErrorKind, FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use fdk_aac::enc::{AudioObjectType, BitRate, ChannelMode, Encoder, EncoderParams, Transport};
use sherpa_onnx::LinearResampler;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

const AAC_RATES: [u32; 9] = [
    16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200, 96_000,
];

/// Gravação em andamento. Parar (ou descartar) encerra a captura; o que falta chega pelos
/// eventos, terminando em [`Event::Done`].
pub struct Recording {
    _stop: Sender<()>,
}

impl Recording {
    /// Abre o microfone padrão e grava em `path`.
    pub fn start(path: PathBuf, engine: Arc<Engine>, sink: Sink) -> Result<Self> {
        let (stop, stopped) = channel::<()>();
        let (ready_tx, ready) = channel();
        let (audio_tx, audio) = channel();
        let errors = sink.clone();
        // O `Stream` não pode mudar de thread em todas as plataformas, então vive nesta.
        thread::spawn(move || match open_microphone(audio_tx, errors) {
            Ok((stream, rate)) => {
                let _ = ready_tx.send(Ok(rate));
                let _ = stopped.recv(); // retorna quando `Recording` é descartado
                drop(stream);
            }
            Err(error) => {
                let _ = ready_tx.send(Err(error));
            }
        });
        let rate = ready.recv().context("a captura de áudio não iniciou")??;
        spawn_pipeline(&path, rate, audio, engine, sink)?;
        Ok(Self { _stop: stop })
    }

    pub fn stop(self) {}
}

fn open_microphone(audio: Sender<Vec<f32>>, errors: Sink) -> Result<(cpal::Stream, u32)> {
    let device = cpal::default_host()
        .default_input_device()
        .context("nenhum microfone encontrado")?;
    let config = device
        .default_input_config()
        .context("não foi possível abrir o microfone (confira a permissão de acesso)")?;
    let rate = config.sample_rate();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, audio, errors),
        SampleFormat::I16 => build::<i16>(&device, config, audio, errors),
        SampleFormat::I32 => build::<i32>(&device, config, audio, errors),
        SampleFormat::U8 => build::<u8>(&device, config, audio, errors),
        other => bail!("formato de áudio não suportado: {other}"),
    }?;
    stream.play()?;
    Ok((stream, rate))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    audio: Sender<Vec<f32>>,
    errors: Sink,
) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels().max(1) as usize;
    Ok(device.build_input_stream(
        config.into(),
        move |data: &[T], _: &_| {
            let mono = data
                .chunks_exact(channels)
                .map(|f| f.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
                .collect();
            let _ = audio.send(mono);
        },
        move |error: cpal::Error| match error.kind() {
            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
            _ => errors(Event::Error(format!("microfone: {error}"))),
        },
        None,
    )?)
}

/// Grava e transcreve blocos mono até `audio` fechar. Também serve para testes sem microfone.
pub fn spawn_pipeline(
    path: &Path,
    rate: u32,
    audio: Receiver<Vec<f32>>,
    engine: Arc<Engine>,
    sink: Sink,
) -> Result<()> {
    let mut writer = AacWriter::create(path, rate)?;
    let to_speech = LinearResampler::create(rate as i32, RATE).context("resampler")?;
    let (speech_tx, speech) = channel::<Vec<f32>>();

    let events = sink.clone();
    let writing = thread::spawn(move || {
        let mut samples = 0usize;
        let mut failed = false;
        for block in audio {
            samples += block.len();
            events(Event::Level(level(&block)));
            if !failed && let Err(error) = writer.write(&block) {
                failed = true;
                events(Event::Error(format!(
                    "não foi possível salvar o áudio: {error}"
                )));
            }
            let _ = speech_tx.send(to_speech.resample(&block, false));
        }
        let _ = speech_tx.send(to_speech.resample(&[], true));
        if !failed && let Err(error) = writer.finish() {
            events(Event::Error(format!(
                "não foi possível salvar o áudio: {error}"
            )));
        }
        samples as f32 / rate as f32
    });

    thread::spawn(move || {
        match Live::new(&engine, sink.clone()) {
            Ok(mut live) => {
                while let Ok(block) = speech.recv() {
                    live.push(&block);
                    while let Ok(block) = speech.try_recv() {
                        live.push(&block);
                    }
                    live.refresh_partial();
                }
                live.finish();
            }
            Err(error) => sink(Event::Error(error.to_string())),
        }
        let seconds = writing.join().unwrap_or_default();
        sink(Event::Done { seconds });
    });
    Ok(())
}

/// Volume em escala perceptual: −60 dB vira 0, 0 dB vira 1.
fn level(block: &[f32]) -> f32 {
    let power = block.iter().map(|s| s * s).sum::<f32>() / block.len().max(1) as f32;
    ((10.0 * power.max(1e-9).log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// AAC-LC em ADTS: cada quadro é independente, então uma queda não corrompe o que já foi salvo.
struct AacWriter {
    encoder: Encoder,
    resampler: Option<LinearResampler>,
    file: BufWriter<File>,
    buffer: Vec<u8>,
}

impl AacWriter {
    fn create(path: &Path, rate: u32) -> Result<Self> {
        let supported = AAC_RATES.contains(&rate);
        let aac_rate = if supported { rate } else { 48_000 };
        let resampler = (!supported)
            .then(|| LinearResampler::create(rate as i32, aac_rate as i32).context("resampler"))
            .transpose()?;
        let encoder = Encoder::new(EncoderParams {
            bit_rate: BitRate::Cbr(if aac_rate < 32_000 { 48_000 } else { 96_000 }),
            sample_rate: aac_rate,
            transport: Transport::Adts,
            channels: ChannelMode::Mono,
            audio_object_type: AudioObjectType::Mpeg4LowComplexity,
        })
        .map_err(|e| anyhow!("codificador AAC: {e:?}"))?;
        Ok(Self {
            encoder,
            resampler,
            file: BufWriter::new(File::create(path)?),
            buffer: vec![0; 8192],
        })
    }

    fn write(&mut self, samples: &[f32]) -> Result<()> {
        let pcm: Vec<i16> = match &self.resampler {
            Some(r) => r.resample(samples, false),
            None => samples.to_vec(),
        }
        .into_iter()
        .map(i16::from_sample)
        .collect();
        let mut rest = &pcm[..];
        while !rest.is_empty() {
            let info = self
                .encoder
                .encode(rest, &mut self.buffer)
                .map_err(|e| anyhow!("codificador AAC: {e:?}"))?;
            if info.input_consumed == 0 && info.output_size == 0 {
                bail!("o codificador AAC parou de aceitar áudio");
            }
            self.file.write_all(&self.buffer[..info.output_size])?;
            rest = &rest[info.input_consumed..];
        }
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        // O codificador segura alguns quadros; silêncio empurra o fim da fala para o arquivo.
        self.write(&[0.0; 4096])?;
        self.file.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_adts_at_common_and_odd_rates() {
        let dir = tempfile::tempdir().unwrap();
        for rate in [44_100, 48_000, 192_000] {
            let path = dir.path().join(format!("{rate}.aac"));
            let mut writer = AacWriter::create(&path, rate).unwrap();
            let tone: Vec<f32> = (0..rate)
                .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.3)
                .collect();
            tone.chunks(480).for_each(|c| writer.write(c).unwrap());
            writer.finish().unwrap();
            let bytes = std::fs::read(path).unwrap();
            assert_eq!((bytes[0], bytes[1] & 0xF0), (0xFF, 0xF0));
            assert!((8_000..20_000).contains(&bytes.len()), "{}", bytes.len());
        }
    }

    #[test]
    fn level_is_bounded() {
        assert_eq!(level(&[]), 0.0);
        assert_eq!(level(&[0.0; 64]), 0.0);
        assert_eq!(level(&[1.0; 64]), 1.0);
    }
}
