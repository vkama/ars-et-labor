//! Ouvir as gravações de um projeto, em qualquer velocidade e a partir de qualquer ponto.
//!
//! O áudio é decodificado aos poucos, perto do ponto que está tocando: uma reunião de horas
//! inteira na memória ocuparia gigabytes. A velocidade muda sem mudar o tom da voz (WSOLA).

use crate::speech::RATE;
use anyhow::{Context, Result, bail};
use cpal::{
    ErrorKind, FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use fdk_aac::dec::{Decoder, Transport};
use sherpa_onnx::LinearResampler;
use std::{
    collections::VecDeque,
    fs,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::Duration,
};

/// Amostras em cada quadro do AAC-LC.
const FRAME: usize = 1024;
const ADTS_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000,
    7_350,
];

/// Uma gravação do app, com acesso a qualquer ponto. As posições são contadas em amostras.
pub struct AacFile {
    bytes: Vec<u8>,
    frames: Vec<Range<usize>>,
    rate: u32,
    /// Descrição do formato, no lugar dos cabeçalhos: com eles, o decodificador só responde
    /// alguns quadros depois.
    config: [u8; 2],
    decoder: Decoder,
    /// Quadro que o decodificador espera; `None` antes do primeiro.
    next: Option<usize>,
    pcm: Vec<i16>,
}

/// Tamanho do quadro ADTS que começa em `bytes`, e a taxa dele.
fn adts(bytes: &[u8]) -> Option<(usize, u32)> {
    let header = bytes.first_chunk::<7>()?;
    if header[0] != 0xFF || header[1] & 0xF6 != 0xF0 {
        return None;
    }
    let rate = *ADTS_RATES.get(usize::from(header[2] >> 2 & 0xF))?;
    let length = usize::from(header[3] & 3) << 11
        | usize::from(header[4]) << 3
        | usize::from(header[5]) >> 5;
    (length > 7 && length <= bytes.len()).then_some((length, rate))
}

/// O quadro sem o cabeçalho.
fn raw(frame: &[u8]) -> &[u8] {
    let header = if frame[1] & 1 == 0 { 9 } else { 7 };
    frame.get(header..).unwrap_or_default()
}

impl AacFile {
    pub fn open(path: &Path) -> Result<Self> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(path).with_context(|| format!("não foi possível abrir {name}"))?;
        let mut frames = Vec::new();
        let mut rate = None;
        let mut at = 0;
        while at < bytes.len() {
            let frame = adts(&bytes[at..]).filter(|&(length, found)| {
                let after = at + length;
                rate.is_none_or(|rate| rate == found)
                    && (after == bytes.len() || adts(&bytes[after..]).is_some())
            });
            match frame {
                Some((length, found)) => {
                    rate = Some(found);
                    frames.push(at..at + length);
                    at += length;
                }
                // Trecho danificado: procura o próximo quadro.
                None => at += 1,
            }
        }
        let (Some(rate), Some(first)) = (rate, frames.first()) else {
            bail!("{name} não tem áudio legível");
        };
        let header = &bytes[first.clone()];
        let index = header[2] >> 2 & 0xF;
        let channels = (header[2] & 1) << 2 | header[3] >> 6;
        const AAC_LC: u8 = 2;
        let config = [AAC_LC << 3 | index >> 1, (index & 1) << 7 | channels << 3];
        Ok(Self {
            bytes,
            frames,
            rate,
            config,
            decoder: Decoder::new(Transport::Raw),
            next: None,
            pcm: vec![0; 2048 * 8],
        })
    }

    pub fn len(&self) -> usize {
        self.frames.len() * FRAME
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    pub fn seconds(&self) -> f64 {
        self.len() as f64 / f64::from(self.rate)
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Os quadros sem os cabeçalhos, para guardar em outro formato junto com `config`.
    pub(crate) fn frames(&self) -> impl Iterator<Item = &[u8]> {
        self.frames
            .iter()
            .map(|range| raw(&self.bytes[range.clone()]))
    }

    pub(crate) fn config(&self) -> [u8; 2] {
        self.config
    }

    /// Entrega as amostras de `range`, aos poucos, na taxa do arquivo.
    pub fn read(
        &mut self,
        range: Range<usize>,
        mut each: impl FnMut(&[f32]) -> Result<()>,
    ) -> Result<()> {
        let mut at = range.start;
        while at < range.end.min(self.len()) {
            let samples = self.decode(at / FRAME);
            let from = at % FRAME;
            let to = FRAME.min(from + range.end - at);
            each(&samples[from..to])?;
            at += to - from;
        }
        Ok(())
    }

    /// Um quadro ilegível vira silêncio, para o resto continuar no horário certo.
    fn decode(&mut self, frame: usize) -> Vec<f32> {
        if self.next != Some(frame) {
            self.decoder = Decoder::new(Transport::Raw);
            // Se falhar, os quadros também falham, e viram silêncio.
            let _ = self.decoder.config_raw(&self.config);
            // Cada quadro se completa com os anteriores.
            for before in frame.saturating_sub(4)..frame {
                self.feed(before);
            }
        }
        self.next = Some(frame + 1);
        self.feed(frame).unwrap_or_else(|| vec![0.0; FRAME])
    }

    fn feed(&mut self, frame: usize) -> Option<Vec<f32>> {
        let bytes = raw(&self.bytes[self.frames[frame].clone()]);
        self.decoder.fill(bytes).ok()?;
        self.decoder.decode_frame(&mut self.pcm).ok()?;
        let channels = self.decoder.stream_info().numChannels.max(1) as usize;
        let mut mono: Vec<f32> = self.pcm[..self.decoder.decoded_frame_size()]
            .chunks_exact(channels)
            .map(|f| f.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
            .collect();
        mono.resize(FRAME, 0.0);
        Some(mono)
    }

    /// Entrega o arquivo inteiro a 16 kHz, até o fim ou até `each` devolver `false`.
    pub fn read_speech(&mut self, mut each: impl FnMut(Vec<f32>) -> bool) -> Result<()> {
        let resampler = LinearResampler::create(self.rate as i32, RATE).context("resampler")?;
        for frame in 0..self.frames.len() {
            let samples = self.decode(frame);
            if !each(resampler.resample(&samples, false)) {
                return Ok(());
            }
        }
        each(resampler.resample(&[], true));
        Ok(())
    }
}

/// Muda a velocidade sem mudar o tom: junta trechos curtos da gravação, mais próximos ou mais
/// afastados que no original, cada um escolhido para continuar a onda do anterior.
struct Stretch {
    file: AacFile,
    /// Áudio decodificado, a partir da amostra `start`.
    cache: VecDeque<f32>,
    start: usize,
    /// Onde começou o último trecho usado.
    last: Option<usize>,
    /// Onde o próximo deveria começar.
    target: f64,
}

impl Stretch {
    fn new(file: AacFile) -> Self {
        Self {
            file,
            cache: VecDeque::new(),
            start: 0,
            last: None,
            target: 0.0,
        }
    }

    fn seek(&mut self, sample: usize) {
        self.last = None;
        self.target = sample as f64;
    }

    fn hop(&self) -> usize {
        self.file.rate as usize / 50
    }

    /// Fora do arquivo, silêncio.
    fn samples(&mut self, range: Range<usize>) -> Vec<f32> {
        let end = self.start + self.cache.len();
        if range.start < self.start || range.start > end {
            self.start = range.start / FRAME * FRAME;
            self.cache.clear();
        }
        while self.start + self.cache.len() < range.end {
            let frame = (self.start + self.cache.len()) / FRAME;
            if frame >= self.file.frames.len() {
                break;
            }
            let decoded = self.file.decode(frame);
            self.cache.extend(decoded);
        }
        let offset = range.start - self.start;
        let mut samples: Vec<f32> = self
            .cache
            .iter()
            .skip(offset)
            .take(range.len())
            .copied()
            .collect();
        samples.resize(range.len(), 0.0);
        samples
    }

    /// Esquece o que ficou bem para trás, em quadros inteiros.
    fn forget(&mut self, before: usize) {
        let frames = before.saturating_sub(self.start) / FRAME;
        let count = (frames * FRAME).min(self.cache.len());
        self.cache.drain(..count);
        self.start += count;
    }

    /// Próximo trecho, de duração fixa, e de que amostra do original ele vem. `None` no fim.
    fn next(&mut self, speed: f32) -> Option<(Vec<f32>, f64)> {
        let at = self.target;
        if at >= self.file.len() as f64 {
            return None;
        }
        let hop = self.hop();
        let Some(last) = self.last else {
            let from = at as usize;
            self.last = Some(from);
            self.target = from as f64 + hop as f64 * f64::from(speed);
            return Some((self.samples(from..from + hop), at));
        };
        let natural = last + hop;
        let onward = self.samples(natural..natural + hop);
        if speed == 1.0 {
            self.last = Some(natural);
            self.target = (natural + hop) as f64;
            self.forget(natural);
            return Some((onward, natural as f64));
        }
        let reach = self.file.rate as usize / 80;
        let first = (at as usize).saturating_sub(reach);
        let around = self.samples(first..first + 2 * reach + hop);
        let chosen = best_match(&onward, &around);
        let mixed = onward
            .iter()
            .zip(&around[chosen..chosen + hop])
            .enumerate()
            .map(|(i, (old, new))| {
                let fade = (i as f32 + 0.5) / hop as f32;
                let fade = (fade * std::f32::consts::FRAC_PI_2).sin().powi(2);
                old * (1.0 - fade) + new * fade
            })
            .collect();
        self.last = Some(first + chosen);
        self.target = at + hop as f64 * f64::from(speed);
        self.forget(
            (first + chosen)
                .min(self.target as usize)
                .saturating_sub(reach),
        );
        Some((mixed, at))
    }
}

/// Posição em `around` cujo som mais se parece com `wanted`.
fn best_match(wanted: &[f32], around: &[f32]) -> usize {
    let likeness = |offset: usize, step: usize| {
        let (mut product, mut power) = (0.0, 1e-6);
        for i in (0..wanted.len()).step_by(step) {
            let sample = around[offset + i];
            product += wanted[i] * sample;
            power += sample * sample;
        }
        product / f32::sqrt(power)
    };
    let last = around.len() - wanted.len();
    let best = |offsets: &mut dyn Iterator<Item = usize>, step| {
        offsets
            .map(|offset| (offset, likeness(offset, step)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0, |(offset, _)| offset)
    };
    // Primeiro por alto, depois em volta do melhor.
    let rough = best(&mut (0..=last).step_by(4), 4);
    best(&mut (rough.saturating_sub(3)..=(rough + 3).min(last)), 2)
}

/// As gravações de um projeto, uma depois da outra.
struct Source {
    files: Vec<Stretch>,
    /// Início de cada arquivo, em segundos.
    starts: Vec<f64>,
    length: f64,
    current: usize,
}

impl Source {
    fn open(paths: &[PathBuf]) -> Result<Self> {
        let mut files = Vec::new();
        let mut starts = Vec::new();
        let mut length = 0.0;
        for path in paths {
            let file = AacFile::open(path)?;
            starts.push(length);
            length += file.seconds();
            files.push(Stretch::new(file));
        }
        if files.is_empty() {
            bail!("este projeto não tem áudio");
        }
        Ok(Self {
            files,
            starts,
            length,
            current: 0,
        })
    }

    fn seek(&mut self, seconds: f64) {
        self.current = self
            .starts
            .partition_point(|&start| start <= seconds)
            .saturating_sub(1);
        let file = &mut self.files[self.current];
        let inside = (seconds - self.starts[self.current]).max(0.0);
        file.seek((inside * f64::from(file.file.rate)) as usize);
    }

    /// Próximo trecho, a taxa dele e o ponto do original, em segundos, de onde vem.
    fn next(&mut self, speed: f32) -> Option<(Vec<f32>, u32, f64)> {
        loop {
            let file = self.files.get_mut(self.current)?;
            let rate = file.file.rate;
            if let Some((samples, at)) = file.next(speed) {
                let at = self.starts[self.current] + at / f64::from(rate);
                return Some((samples, rate, at));
            }
            self.current += 1;
            self.files.get_mut(self.current)?.seek(0);
        }
    }
}

/// Som pronto para a saída, com o ponto do original de cada amostra.
struct Chunk {
    samples: Vec<f32>,
    used: usize,
    at: f64,
    /// Segundos do original que passam a cada amostra.
    step: f64,
}

#[derive(Default)]
struct Queue {
    chunks: VecDeque<Chunk>,
    /// Ponto do original que está saindo agora, em segundos.
    position: f64,
    error: Option<String>,
}

impl Queue {
    fn pop(&mut self) -> f32 {
        while let Some(chunk) = self.chunks.front_mut() {
            if let Some(&sample) = chunk.samples.get(chunk.used) {
                self.position = chunk.at + chunk.used as f64 * chunk.step;
                chunk.used += 1;
                return sample;
            }
            self.chunks.pop_front();
        }
        0.0
    }

    fn waiting(&self) -> usize {
        self.chunks.iter().map(|c| c.samples.len() - c.used).sum()
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    playing: AtomicBool,
    /// A saída de som morreu, como ao desligar um fone.
    lost: AtomicBool,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Continua dali, sem tocar o que já estava pronto.
    fn move_to(&self, seconds: f64) {
        let mut queue = self.queue();
        queue.chunks.clear();
        queue.position = seconds;
    }
}

enum Command {
    Play,
    Pause,
    Seek(f64),
    Speed(f32),
}

/// Toca as gravações de um projeto. Descartar interrompe.
pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    starts: Vec<f64>,
    length: f64,
}

impl Player {
    /// Começa parado, no início.
    pub fn open(paths: &[PathBuf]) -> Result<Self> {
        let source = Source::open(paths)?;
        let (starts, length) = (source.starts.clone(), source.length);
        let (commands, received) = channel();
        let shared = Arc::<Shared>::default();
        let state = shared.clone();
        // O `Stream` não pode mudar de thread em todas as plataformas, então vive nesta.
        thread::spawn(move || run(source, &received, &state));
        Ok(Self {
            commands,
            shared,
            starts,
            length,
        })
    }

    /// No fim, recomeça do início.
    pub fn play(&self) {
        if self.position() >= self.length - 0.05 {
            self.seek(0.0);
        }
        self.shared.playing.store(true, Ordering::Relaxed);
        let _ = self.commands.send(Command::Play);
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Relaxed);
        let _ = self.commands.send(Command::Pause);
    }

    pub fn seek(&self, seconds: f64) {
        let seconds = seconds.clamp(0.0, self.length);
        self.shared.move_to(seconds);
        let _ = self.commands.send(Command::Seek(seconds));
    }

    pub fn set_speed(&self, speed: f32) {
        let _ = self.commands.send(Command::Speed(speed));
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    /// Ponto da gravação, em segundos, contando os arquivos como um só.
    pub fn position(&self) -> f64 {
        self.shared.queue().position
    }

    pub fn length(&self) -> f64 {
        self.length
    }

    /// Início de cada arquivo, em segundos.
    pub fn starts(&self) -> &[f64] {
        &self.starts
    }

    /// Por que parou, se não foi a pedido.
    pub fn take_error(&self) -> Option<String> {
        self.shared.queue().error.take()
    }
}

/// Som preparado com antecedência: o bastante para não falhar, sem atrasar uma mudança de
/// velocidade.
const AHEAD: f64 = 0.15;

struct Output {
    _stream: cpal::Stream,
    rate: u32,
    resampler: Option<(u32, LinearResampler)>,
}

fn run(mut source: Source, commands: &Receiver<Command>, shared: &Arc<Shared>) {
    let mut output: Option<Output> = None;
    let mut speed = 1.0;
    loop {
        // Tocando, volta sempre para repor a fila; parado, só espera.
        let command = match output {
            Some(_) => commands.recv_timeout(Duration::from_millis(10)),
            None => commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut open = false;
        match command {
            Ok(Command::Play) => open = output.is_none(),
            Ok(Command::Pause) => {
                output = None;
                let position = shared.queue().position;
                shared.move_to(position);
                source.seek(position);
            }
            Ok(Command::Seek(seconds)) => {
                shared.move_to(seconds);
                source.seek(seconds);
            }
            Ok(Command::Speed(new)) => speed = new,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if output.is_some() && shared.lost.load(Ordering::Relaxed) {
            output = None;
            let position = shared.queue().position;
            shared.move_to(position);
            source.seek(position);
            open = true;
        }
        if open {
            shared.lost.store(false, Ordering::Relaxed);
            match open_output(shared) {
                Ok(opened) => output = Some(opened),
                Err(error) => {
                    shared.queue().error = Some(format!("{error:#}"));
                    shared.playing.store(false, Ordering::Relaxed);
                }
            }
        }
        if let Some(open) = &mut output
            && !fill(&mut source, open, speed, shared)
            && shared.queue().waiting() == 0
        {
            // Uma folga para o fim da fala sair do aparelho.
            thread::sleep(Duration::from_millis(100));
            output = None;
            shared.queue().position = source.length;
            shared.playing.store(false, Ordering::Relaxed);
        }
    }
}

/// Repõe a fila. Devolve `false` se a gravação acabou.
fn fill(source: &mut Source, output: &mut Output, speed: f32, shared: &Shared) -> bool {
    let wanted = (AHEAD * f64::from(output.rate)) as usize;
    let mut waiting = shared.queue().waiting();
    while waiting < wanted {
        let Some((samples, rate, at)) = source.next(speed) else {
            return false;
        };
        let seconds = samples.len() as f64 / f64::from(rate) * f64::from(speed);
        let samples = if rate == output.rate {
            samples
        } else {
            if output.resampler.as_ref().is_none_or(|(r, _)| *r != rate) {
                output.resampler =
                    LinearResampler::create(rate as i32, output.rate as i32).map(|r| (rate, r));
            }
            match &output.resampler {
                Some((_, resampler)) => resampler.resample(&samples, false),
                None => return false,
            }
        };
        if samples.is_empty() {
            continue;
        }
        waiting += samples.len();
        shared.queue().chunks.push_back(Chunk {
            step: seconds / samples.len() as f64,
            samples,
            used: 0,
            at,
        });
    }
    true
}

fn open_output(shared: &Arc<Shared>) -> Result<Output> {
    let device = cpal::default_host()
        .default_output_device()
        .context("nenhuma saída de áudio encontrada")?;
    let config = device
        .default_output_config()
        .context("não foi possível abrir a saída de áudio")?;
    let rate = config.sample_rate();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, shared.clone()),
        SampleFormat::I16 => build::<i16>(&device, config, shared.clone()),
        SampleFormat::I32 => build::<i32>(&device, config, shared.clone()),
        other => bail!("formato de áudio não suportado: {other}"),
    }?;
    stream.play()?;
    Ok(Output {
        _stream: stream,
        rate,
        resampler: None,
    })
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    shared: Arc<Shared>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels().max(1) as usize;
    let state = shared.clone();
    Ok(device.build_output_stream(
        config.into(),
        move |data: &mut [T], _: &_| {
            let mut queue = shared.queue();
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(queue.pop()));
            }
        },
        move |error| {
            if matches!(
                error.kind(),
                ErrorKind::StreamInvalidated | ErrorKind::DeviceNotAvailable
            ) {
                state.lost.store(true, Ordering::Relaxed);
            }
        },
        None,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AacWriter;

    const TONE: f32 = 220.0;

    /// Dois segundos: silêncio e depois um tom.
    fn recording(dir: &Path, name: &str, rate: u32) -> PathBuf {
        let path = dir.join(name);
        let mut writer = AacWriter::create(&path, rate).unwrap();
        let samples: Vec<f32> = (0..2 * rate)
            .map(|i| match i < rate {
                true => 0.0,
                false => (i as f32 * TONE * std::f32::consts::TAU / rate as f32).sin() * 0.3,
            })
            .collect();
        writer.write(&samples).unwrap();
        writer.finish().unwrap();
        path
    }

    fn crossings(samples: &[f32]) -> usize {
        let rises = samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0);
        rises.count()
    }

    #[test]
    fn reads_the_same_from_any_point() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), "audio.aac", 48_000);
        let mut whole = AacFile::open(&path).unwrap();
        let all: Vec<Vec<f32>> = (0..whole.frames.len()).map(|f| whole.decode(f)).collect();
        assert!((1.99..2.2).contains(&whole.seconds()));
        let start = all.concat().iter().position(|s| s.abs() > 0.1).unwrap();
        assert!((48_000..52_000).contains(&start), "{start}");

        let mut file = AacFile::open(&path).unwrap();
        for frame in [70, 60, 61] {
            let difference = all[frame]
                .iter()
                .zip(file.decode(frame))
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max);
            assert!(difference < 0.01, "quadro {frame}: {difference}");
        }

        // Um trecho danificado não desloca o resto.
        let mut bytes = fs::read(&path).unwrap();
        let hole = file.frames[10].start + 20;
        bytes[hole..hole + 40].fill(0x55);
        fs::write(&path, &bytes).unwrap();
        assert_eq!(AacFile::open(&path).unwrap().len(), file.len());

        fs::write(&path, b"isto nao e audio").unwrap();
        assert!(AacFile::open(&path).is_err());
    }

    #[test]
    fn speed_changes_the_length_but_not_the_pitch() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), "audio.aac", 44_100);
        for speed in [0.5, 1.0, 1.5, 3.0] {
            let mut stretch = Stretch::new(AacFile::open(&path).unwrap());
            stretch.seek(44_100 + 4_096); // já no tom
            let mut heard = Vec::new();
            let mut at = 0.0;
            // Antes do silêncio que o gravador põe no fim.
            while at < 80_000.0
                && let Some((samples, from)) = stretch.next(speed)
            {
                assert!(from >= at);
                at = from;
                heard.extend(samples);
            }
            let seconds = heard.len() as f32 / 44_100.0;
            let expected = (80_000.0 - 48_196.0) / 44_100.0 / speed;
            assert!((seconds - expected).abs() < 0.06, "{speed}: {seconds}");
            let tone = crossings(&heard) as f32 / seconds;
            assert!((tone - TONE).abs() < 6.0, "{speed}: {tone} Hz");
            let peak = heard.iter().fold(0.0f32, |p, s| p.max(s.abs()));
            assert!((0.25..0.36).contains(&peak), "{speed}: {peak}");
        }
    }

    #[test]
    fn several_files_are_one_timeline() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            recording(dir.path(), "audio.aac", 48_000),
            recording(dir.path(), "audio-2.aac", 16_000),
        ];
        let mut source = Source::open(&paths).unwrap();
        let second = source.starts[1];
        assert!(source.length > 4.0);
        source.seek(second - 0.05);
        let mut rates = Vec::new();
        let mut last = 0.0;
        while let Some((_, rate, at)) = source.next(1.0) {
            assert!(at >= last && at <= source.length);
            last = at;
            rates.push(rate);
        }
        rates.dedup();
        assert_eq!(rates, [48_000, 16_000]);
        source.seek(second + 0.5);
        assert_eq!(source.current, 1);
        assert!(Source::open(&[]).is_err());
    }

    #[test]
    fn the_queue_knows_what_is_playing() {
        let mut queue = Queue::default();
        queue.chunks.push_back(Chunk {
            samples: vec![0.1; 4],
            used: 0,
            at: 10.0,
            step: 0.5,
        });
        assert_eq!(queue.waiting(), 4);
        (0..3).for_each(|_| assert_eq!(queue.pop(), 0.1));
        assert_eq!((queue.position, queue.waiting()), (11.0, 1));
        queue.pop();
        assert_eq!(queue.pop(), 0.0);
        assert_eq!(queue.position, 11.5);
    }
}
