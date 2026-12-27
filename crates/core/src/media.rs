//! Leitura de arquivos de áudio (e do áudio de vídeos) que não foram gravados pelo app.

use crate::youtube::Video;
use anyhow::{Context, Result, anyhow, bail};
use sherpa_onnx::LinearResampler;
use std::{
    fs::File,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::OnceLock,
};
use symphonia::core::{
    codecs::{
        audio::{AudioDecoder, AudioDecoderOptions},
        registry::CodecRegistry,
    },
    errors::Error,
    formats::{FormatReader, TrackType, probe::Hint},
    io::MediaSourceStream,
};

/// De onde vem o áudio de uma importação.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    File(PathBuf),
    YouTube(Video),
}

/// Taxa em que os arquivos são entregues.
pub const RATE: u32 = 48_000;
/// Formatos anunciados. O conteúdo é que decide, não a extensão.
pub const FORMATS: &str =
    "MP3, M4A, AAC, WAV, OGG, Opus (WhatsApp), FLAC, WebM, AIFF, CAF ou vídeo MP4, MOV e MKV";
/// Amostras por trecho entregue.
const CHUNK: usize = RATE as usize / 2;

/// Entrega o áudio em trechos mono a [`RATE`], até o fim ou até `each` devolver `false`.
pub fn read(path: &Path, mut each: impl FnMut(Vec<f32>) -> bool) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Um arquivo malformado pode derrubar o decodificador; isso não pode passar por fim do áudio.
    catch_unwind(AssertUnwindSafe(|| decode(path, &mut each)))
        .unwrap_or_else(|_| Err(anyhow!("o arquivo está danificado")))
        .with_context(|| format!("não foi possível importar {name}"))
}

fn codecs() -> &'static CodecRegistry {
    static CODECS: OnceLock<CodecRegistry> = OnceLock::new();
    CODECS.get_or_init(|| {
        let mut codecs = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut codecs);
        codecs.register_audio_decoder::<symphonia_opus::OpusDecoder>();
        codecs
    })
}

fn open_track(format: &dyn FormatReader) -> Result<(u32, Box<dyn AudioDecoder>)> {
    let track = format
        .default_track(TrackType::Audio)
        .context("o arquivo não tem áudio")?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio());
    let decoder = codecs()
        .make_audio_decoder(
            params.context("o áudio não foi reconhecido")?,
            &AudioDecoderOptions::default(),
        )
        .map_err(|_| anyhow!("codec de áudio não suportado. Use {FORMATS}"))?;
    Ok((track.id, decoder))
}

fn decode(path: &Path, each: &mut dyn FnMut(Vec<f32>) -> bool) -> Result<()> {
    if path.is_dir() {
        bail!("é uma pasta, não um arquivo");
    }
    let file = File::open(path).context("o arquivo não abriu")?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let source = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, source, Default::default(), Default::default())
        .map_err(|_| anyhow!("formato não suportado. Use {FORMATS}"))?;
    let (mut track, mut decoder) = open_track(&*format)?;

    let mut resampler: Option<(u32, LinearResampler)> = None;
    let mut interleaved: Vec<f32> = Vec::new();
    let mut pending: Vec<f32> = Vec::with_capacity(2 * CHUNK);
    let mut heard = false;
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(Error::ResetRequired) => {
                (track, decoder) = open_track(&*format)?;
                continue;
            }
            // Cortado ou danificado no meio: o que veio antes ainda serve.
            Err(_) => break,
        };
        if packet.track_id != track {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            Err(Error::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let rate = audio.spec().rate();
        let channels = audio.spec().channels().count().max(1);
        interleaved.resize(audio.samples_interleaved(), 0.0);
        audio.copy_to_slice_interleaved(&mut interleaved);
        let mono: Vec<f32> = interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect();
        heard |= !mono.is_empty();
        if rate == RATE {
            pending.extend(mono);
        } else {
            if resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
                let new = LinearResampler::create(rate as i32, RATE as i32);
                resampler = Some((rate, new.context("resampler")?));
            }
            if let Some((_, resampler)) = &resampler {
                pending.extend(resampler.resample(&mono, false));
            }
        }
        if pending.len() >= CHUNK && !each(std::mem::take(&mut pending)) {
            return Ok(());
        }
    }
    if !heard {
        bail!("o arquivo não tem áudio legível");
    }
    if let Some((_, resampler)) = &resampler {
        pending.extend(resampler.resample(&[], true));
    }
    each(pending);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WAV estéreo de 16 bits com um tom em um canal só.
    fn wav(rate: u32, seconds: u32) -> Vec<u8> {
        let data: Vec<u8> = (0..rate * seconds)
            .flat_map(|i| {
                let s = (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5;
                [((s * 32767.0) as i16).to_le_bytes(), [0, 0]].concat()
            })
            .collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend([1, 0, 2, 0]);
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 4).to_le_bytes());
        wav.extend([4, 0, 16, 0]);
        wav.extend(b"data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        wav
    }

    fn all(path: &Path) -> Result<Vec<f32>> {
        let mut all = Vec::new();
        read(path, |s| {
            all.extend(s);
            true
        })
        .map(|_| all)
    }

    #[test]
    fn mixes_and_resamples() {
        let dir = tempfile::tempdir().unwrap();
        for rate in [8_000, 44_100, 48_000] {
            // A extensão errada não atrapalha.
            let path = dir.path().join("fala.mp3");
            std::fs::write(&path, wav(rate, 2)).unwrap();
            let all = all(&path).unwrap();
            assert!((95_000..97_000).contains(&all.len()), "{}", all.len());
            let power = all.iter().map(|s| s * s).sum::<f32>() / all.len() as f32;
            assert!((power - 0.031).abs() < 0.004, "{power}");
        }
    }

    #[test]
    fn refuses_what_is_not_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nota.mp3");
        std::fs::write(&path, "isto não é áudio").unwrap();
        let error = format!("{:#}", all(&path).unwrap_err());
        assert!(error.contains("nota.mp3"), "{error}");
        assert!(all(dir.path()).is_err());
        assert!(all(&dir.path().join("nada.wav")).is_err());
    }
}
