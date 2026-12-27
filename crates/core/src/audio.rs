//! Microfone → AAC em disco → transcrição, cada etapa na sua thread. Ou só AAC → transcrição,
//! para refazer gravações antigas.
//!
//! O arquivo de áudio nunca espera pela transcrição: se o reconhecimento atrasar, só a
//! fila dele cresce.

use crate::{
    Event, Mode, Setup, Sink,
    call::{self, Computer},
    conversation::{self, Spoken},
    media::{self, Source},
    settings::{Microphone, Settings},
    speech::{Block, Engine, Live, RATE, Review},
    voices::Heard,
    youtube::{self, Video},
};
use anyhow::{Context, Result, anyhow, bail};
use cpal::{
    ErrorKind, FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use fdk_aac::dec::{Decoder, DecoderError, Transport as Input};
use fdk_aac::enc::{AudioObjectType, BitRate, ChannelMode, Encoder, EncoderParams, Transport};
use sherpa_onnx::LinearResampler;
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, channel, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

const AAC_RATES: [u32; 9] = [
    16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200, 96_000,
];

/// Gravação em andamento. Parar (ou descartar) encerra a captura; o que falta chega pelos
/// eventos, terminando em [`Event::Done`].
pub struct Recording {
    signals: Sender<Signal>,
    control: Arc<Control>,
}

/// O que dá para mudar numa transcrição em andamento.
#[derive(Default)]
pub struct Control {
    cancelled: AtomicBool,
    /// Modo pedido; `None` se ele não pode mudar no meio.
    mode: Mutex<Option<Mode>>,
}

impl Control {
    /// Permite [`switch`](Self::switch). Para isso, o áudio inteiro fica na memória.
    pub fn switchable(mode: Mode) -> Self {
        Self {
            mode: Mutex::new(Some(mode)),
            ..Self::default()
        }
    }

    /// Troca o modo. A gravação é ouvida de novo desde o começo, a partir de
    /// [`Event::Restarted`], enquanto o áudio novo continua entrando.
    pub fn switch(&self, mode: Mode) {
        if let Some(wanted) = &mut *self.mode.lock().unwrap_or_else(PoisonError::into_inner) {
            *wanted = mode;
        }
    }

    fn mode(&self) -> Option<Mode> {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

enum Signal {
    Stop,
    /// A captura de número `.0` morreu: o microfone padrão mudou, ou foi desconectado.
    Lost(usize),
}

/// Quanto esperar por outro microfone antes de encerrar a gravação.
const REOPEN_LIMIT: Duration = Duration::from_secs(5);

impl Recording {
    /// Abre o microfone das configurações, ou o padrão, e grava em `path`. Se ele for
    /// desconectado, continua no padrão.
    pub fn start(path: PathBuf, setup: Setup, engine: Arc<Engine>, sink: Sink) -> Result<Self> {
        Self::open(path, setup, engine, sink, false)
    }

    /// Como [`start`](Self::start), mas junta ao microfone o som que sai do computador, para
    /// gravar uma conversa online em qualquer programa.
    pub fn start_call(
        path: PathBuf,
        setup: Setup,
        engine: Arc<Engine>,
        sink: Sink,
    ) -> Result<Self> {
        Self::open(path, setup, engine, sink, true)
    }

    fn open(
        path: PathBuf,
        setup: Setup,
        engine: Arc<Engine>,
        sink: Sink,
        call: bool,
    ) -> Result<Self> {
        let (signals, received) = channel();
        let (ready_tx, ready) = channel();
        let (audio_tx, mut audio) = channel();
        let mut computer = None;
        if call {
            let (sound_tx, sound) = channel();
            let errors = sink.clone();
            computer = Some(Computer::open(sound_tx, move |error| {
                errors(Event::Error(format!("som do computador: {error:#}")));
            })?);
            let (mixed_tx, mixed) = channel();
            let microphone = std::mem::replace(&mut audio, mixed);
            thread::spawn(move || call::mix([microphone, sound], &mixed_tx));
        }
        let (lost, errors) = (signals.clone(), sink.clone());
        // O `Stream` não pode mudar de thread em todas as plataformas, então vive nesta.
        thread::spawn(move || {
            let _computer = computer; // ouvido até o microfone fechar
            let open = |id, rate| {
                let (lost, errors) = (lost.clone(), errors.clone());
                open_microphone(rate, audio_tx.clone(), move |error| match error.kind() {
                    ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {}
                    ErrorKind::StreamInvalidated | ErrorKind::DeviceNotAvailable => {
                        let _ = lost.send(Signal::Lost(id));
                    }
                    _ => errors(Event::Error(format!("microfone: {error}"))),
                })
            };
            let (stream, rate) = match open(0, call.then_some(call::RATE)) {
                Ok(opened) => opened,
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(rate));
            // O arquivo e a transcrição seguem na taxa do primeiro microfone.
            let reopen = |id| open(id, Some(rate)).map(|(stream, _)| stream);
            if let Err(error) = keep_open(stream, &received, REOPEN_LIMIT, reopen) {
                errors(Event::Error(format!("microfone: {error:#}")));
            }
        });
        let rate = ready.recv().context("a captura de áudio não iniciou")??;
        let control = Arc::new(Control::switchable(setup.mode));
        let recording = Self {
            signals,
            control: control.clone(),
        };
        spawn_pipeline(Some(&path), rate, audio, setup, engine, sink, control)?;
        Ok(recording)
    }

    /// Corrige o modo sem parar de gravar; ver [`Control::switch`].
    pub fn switch(&self, mode: Mode) {
        self.control.switch(mode);
    }

    pub fn stop(self) {}
}

impl Drop for Recording {
    fn drop(&mut self) {
        let _ = self.signals.send(Signal::Stop);
    }
}

/// Mantém uma captura viva até [`Signal::Stop`], trocando-a por outra sempre que ela morre.
fn keep_open<S>(
    first: S,
    signals: &Receiver<Signal>,
    limit: Duration,
    mut open: impl FnMut(usize) -> Result<S>,
) -> Result<()> {
    let mut stream = Some(first);
    let mut id = 0;
    loop {
        match signals.recv() {
            Ok(Signal::Lost(lost)) if lost == id => {}
            Ok(Signal::Lost(_)) => continue, // aviso atrasado de uma captura já trocada
            Ok(Signal::Stop) | Err(_) => return Ok(()),
        }
        drop(stream.take());
        let since = Instant::now();
        while stream.is_none() {
            id += 1;
            match open(id) {
                Ok(new) => stream = Some(new),
                Err(error) if since.elapsed() >= limit => return Err(error),
                // Ao desconectar um microfone, o Windows leva um instante para eleger outro.
                Err(_) => {
                    if let Ok(Signal::Stop) = signals.recv_timeout(Duration::from_millis(200)) {
                        return Ok(());
                    }
                }
            }
        }
    }
}

/// Transcrição refeita a partir de gravações salvas. Usa os mesmos eventos de uma gravação.
pub struct Reprocessing {
    control: Arc<Control>,
}

impl Reprocessing {
    /// Trata os arquivos como uma gravação só, para cada pessoa ter um único número.
    pub fn start(
        paths: Vec<PathBuf>,
        setup: Setup,
        engine: Arc<Engine>,
        sink: Sink,
    ) -> Result<Self> {
        let control = Arc::<Control>::default();
        let (audio_tx, audio) = channel();
        let rate = RATE as u32;
        spawn_pipeline(
            None,
            rate,
            audio,
            setup,
            engine,
            sink.clone(),
            control.clone(),
        )?;
        let stop = control.clone();
        thread::spawn(move || {
            for path in paths {
                let read = read_aac(&path, |samples| {
                    audio_tx.send(samples).is_ok() && !stop.is_cancelled()
                });
                if let Err(error) = read {
                    sink(Event::Error(format!("{error:#}")));
                    return;
                }
                // Separa as gravações em parágrafos diferentes.
                let _ = audio_tx.send(vec![0.0; 3 * RATE as usize]);
            }
        });
        Ok(Self { control })
    }

    /// Transcreve áudios de fora do app, em ordem, juntando-os em `into`, como se fossem uma
    /// gravação só. Depois do [`Event::Done`], quem chamou decide se `into` fica.
    pub fn import(
        sources: Vec<Source>,
        into: &Path,
        setup: Setup,
        engine: Arc<Engine>,
        sink: Sink,
    ) -> Result<Self> {
        let control = Arc::<Control>::default();
        // Limitado: decodificar é bem mais rápido que gravar, e o arquivo pode ter horas.
        let (audio_tx, audio) = sync_channel(64);
        let rate = media::RATE;
        spawn_pipeline(
            Some(into),
            rate,
            audio,
            setup,
            engine,
            sink.clone(),
            control.clone(),
        )?;
        let stop = control.clone();
        thread::spawn(move || {
            let mut samples = 0;
            for (i, source) in sources.iter().enumerate() {
                if i > 0 {
                    // Separa os arquivos em parágrafos diferentes.
                    let _ = audio_tx.send(vec![0.0; 3 * rate as usize]);
                }
                let mut each = |block: Vec<f32>| {
                    samples += block.len();
                    audio_tx.send(block).is_ok() && !stop.is_cancelled()
                };
                let read = match source {
                    Source::File(path) => media::read(path, &mut each),
                    Source::YouTube(video) => {
                        read_youtube(video, &sink, &stop.cancelled, &mut each)
                    }
                };
                if let Err(error) = read {
                    sink(Event::Error(format!("{error:#}")));
                    stop.cancel();
                    return;
                }
            }
            sink(Event::Length(samples as f32 / rate as f32));
        });
        Ok(Self { control })
    }

    /// Para assim que possível. [`Event::Done`] ainda chega.
    pub fn cancel(&self) {
        self.control.cancel();
    }
}

/// Baixa o áudio para uma pasta provisória e o entrega como [`media::read`].
fn read_youtube(
    video: &Video,
    sink: &Sink,
    stop: &AtomicBool,
    each: impl FnMut(Vec<f32>) -> bool,
) -> Result<()> {
    let dir = tempfile::tempdir().context("não foi possível criar a pasta provisória")?;
    let progress = |done| sink(Event::Fetching(Some(done)));
    progress(0.0);
    let file = youtube::fetch(video, dir.path(), progress, || stop.load(Ordering::Relaxed))?;
    sink(Event::Fetching(None));
    file.map_or(Ok(()), |file| media::read(&file, each))
}

/// Entrega o arquivo em trechos mono a 16 kHz, até o fim ou até `each` devolver `false`.
fn read_aac(path: &Path, mut each: impl FnMut(Vec<f32>) -> bool) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = fs::read(path).with_context(|| format!("não foi possível abrir {name}"))?;
    let mut decoder = Decoder::new(Input::Adts);
    let mut pcm = vec![0i16; 2048 * 8];
    let mut resampler: Option<(i32, LinearResampler)> = None;
    let mut rest = &bytes[..];
    loop {
        let used = decoder
            .fill(rest)
            .map_err(|e| anyhow!("não foi possível ler {name}: {e}"))?;
        rest = &rest[used..];
        let mut decoded = false;
        let mut damaged = 0;
        loop {
            match decoder.decode_frame(&mut pcm) {
                Ok(()) => {}
                Err(DecoderError::NOT_ENOUGH_BITS | DecoderError::TRANSPORT_SYNC_ERROR) => break,
                // Um quadro danificado não invalida o resto do arquivo.
                Err(_) if damaged < 100 => {
                    damaged += 1;
                    continue;
                }
                Err(_) => break,
            }
            damaged = 0;
            decoded = true;
            let info = decoder.stream_info();
            let (rate, channels) = (info.sampleRate, info.numChannels.max(1) as usize);
            let mono: Vec<f32> = pcm[..decoder.decoded_frame_size()]
                .chunks_exact(channels)
                .map(|f| f.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
                .collect();
            if resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
                resampler = Some((
                    rate,
                    LinearResampler::create(rate, RATE).context("resampler")?,
                ));
            }
            if let Some((_, resampler)) = &resampler
                && !each(resampler.resample(&mono, false))
            {
                return Ok(());
            }
        }
        if rest.is_empty() || (used == 0 && !decoded) {
            break;
        }
    }
    match resampler {
        Some((_, resampler)) => {
            each(resampler.resample(&[], true));
            Ok(())
        }
        None => bail!("{name} não tem áudio legível"),
    }
}

/// Microfones conectados agora.
pub fn microphones() -> Result<Vec<Microphone>> {
    let devices = cpal::default_host()
        .input_devices()
        .context("não foi possível listar os microfones")?;
    let describe = |device: cpal::Device| {
        Some(Microphone {
            id: device.id().ok()?.to_string(),
            name: device.description().ok()?.name().to_owned(),
        })
    };
    Ok(devices.filter_map(describe).collect())
}

/// Abre o microfone escolhido, ou o padrão do momento, e entrega mono na taxa `rate` ou, sem
/// ela, na do aparelho.
fn open_microphone(
    rate: Option<u32>,
    audio: Sender<Vec<f32>>,
    failed: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<(cpal::Stream, u32)> {
    let host = cpal::default_host();
    // O escolhido pode estar desconectado: gravar com o padrão é melhor que não gravar.
    let chosen = Settings::load().unwrap_or_default().microphone;
    let device = chosen
        .and_then(|microphone| host.device_by_id(&microphone.id.parse().ok()?))
        .filter(|device| device.supports_input())
        .or_else(|| host.default_input_device())
        .context("nenhum microfone encontrado")?;
    let config = device
        .default_input_config()
        .context("não foi possível abrir o microfone (confira a permissão de acesso)")?;
    let native = config.sample_rate();
    let rate = rate.unwrap_or(native);
    let resampler = (rate != native)
        .then(|| LinearResampler::create(native as i32, rate as i32).context("resampler"))
        .transpose()?;
    let send = move |mono: Vec<f32>| {
        let _ = audio.send(match &resampler {
            Some(resampler) => resampler.resample(&mono, false),
            None => mono,
        });
    };
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, config, send, failed),
        SampleFormat::I16 => build::<i16>(&device, config, send, failed),
        SampleFormat::I32 => build::<i32>(&device, config, send, failed),
        SampleFormat::U8 => build::<u8>(&device, config, send, failed),
        other => bail!("formato de áudio não suportado: {other}"),
    }?;
    stream.play()?;
    Ok((stream, rate))
}

fn build<T>(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    send: impl Fn(Vec<f32>) + Send + 'static,
    failed: impl FnMut(cpal::Error) + Send + 'static,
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
            send(mono);
        },
        failed,
        None,
    )?)
}

/// Transcreve blocos mono até `audio` fechar e, se houver `path`, grava ao mesmo tempo.
pub fn spawn_pipeline(
    path: Option<&Path>,
    rate: u32,
    audio: Receiver<Vec<f32>>,
    setup: Setup,
    engine: Arc<Engine>,
    sink: Sink,
    control: Arc<Control>,
) -> Result<()> {
    let mut writer = path.map(|p| AacWriter::create(p, rate)).transpose()?;
    let to_speech = (rate != RATE as u32)
        .then(|| LinearResampler::create(rate as i32, RATE).context("resampler"))
        .transpose()?;
    let (speech_tx, speech) = channel::<Vec<f32>>();

    let events = sink.clone();
    let writing = thread::spawn(move || {
        let mut samples = 0usize;
        let failed = |error| {
            events(Event::Error(format!(
                "não foi possível salvar o áudio: {error}"
            )))
        };
        for block in audio {
            samples += block.len();
            if let Some(open) = &mut writer {
                events(Event::Level(level(&block)));
                if let Err(error) = open.write(&block) {
                    writer = None;
                    failed(error);
                }
            }
            let _ = speech_tx.send(match &to_speech {
                Some(resampler) => resampler.resample(&block, false),
                None => block,
            });
        }
        if let Some(resampler) = &to_speech {
            let _ = speech_tx.send(resampler.resample(&[], true));
        }
        if let Some(Err(error)) = writer.map(AacWriter::finish) {
            failed(error);
        }
        samples as f32 / rate as f32
    });

    // Cada troca de modo começa uma rodada, e o que sobrou da anterior é descartado. Quem revisa
    // só avisa com a rodada travada, para nada dela chegar depois do recomeço.
    let round = Arc::new(Mutex::new(0usize));
    let (review_tx, to_review) = channel::<(usize, Block)>();
    let reviewing = thread::spawn({
        let (engine, sink, control) = (engine.clone(), sink.clone(), control.clone());
        let (round, language) = (round.clone(), setup.language);
        move || {
            let mut spoken = Vec::new();
            for (from, block) in to_review {
                let current = || round.lock().unwrap_or_else(PoisonError::into_inner);
                if control.is_cancelled() || *current() != from {
                    continue;
                }
                sink(Event::Processed(block.at));
                let mut keep = |text: &str| {
                    let said = Spoken {
                        text: text.to_owned(),
                        heard: block.heard.clone(),
                        pause: block.pause,
                    };
                    spoken.push((from, said))
                };
                if block.reviewed {
                    keep(&block.text);
                    continue;
                }
                let review = engine.review(&block, language);
                let current = current();
                if *current != from {
                    continue;
                }
                let text = match review {
                    Review::Keep => {
                        keep(&block.text);
                        continue;
                    }
                    Review::Replace(text) => text,
                    Review::Doubt => {
                        sink(Event::Background {
                            text: block.text,
                            at: block.at,
                        });
                        String::new()
                    }
                };
                keep(&text);
                sink(Event::Reviewed {
                    block: block.index,
                    text,
                });
            }
            spoken
        }
    });

    thread::spawn(move || {
        let mut setup = setup;
        let mut now = 0; // a rodada atual
        // A separação por pessoa e a troca de modo precisam da gravação inteira; nos outros
        // casos, o que já foi ouvido sai da memória.
        let mut whole: Vec<f32> = Vec::new();
        let mut fed = 0;
        let mut voices = Vec::new();
        'round: loop {
            let mut live = match Live::new(&engine, setup, sink.clone()) {
                Ok(live) => live,
                Err(error) => {
                    sink(Event::Error(error.to_string()));
                    break;
                }
            };
            loop {
                if control.is_cancelled() {
                    break 'round;
                }
                if let Some(mode) = control.mode().filter(|&mode| mode != setup.mode) {
                    setup.mode = mode;
                    fed = 0;
                    let mut round = round.lock().unwrap_or_else(PoisonError::into_inner);
                    *round += 1;
                    now = *round;
                    sink(Event::Restarted);
                    continue 'round;
                }
                while let Ok(samples) = speech.try_recv() {
                    whole.extend(samples);
                }
                if fed == whole.len() {
                    live.refresh_partial();
                    match speech.recv() {
                        Ok(samples) => whole.extend(samples),
                        // O modo pode ter mudado logo antes de parar.
                        Err(_) if control.mode().is_some_and(|mode| mode != setup.mode) => continue,
                        Err(_) => break,
                    }
                }
                // Aos poucos, para uma troca de modo ou um cancelamento não esperar muito.
                let end = whole.len().min(fed + RATE as usize);
                for block in live.push(&whole[fed..end]) {
                    let _ = review_tx.send((now, block));
                }
                fed = end;
                if control.mode().is_none() && !setup.mode.separates_people() {
                    whole.drain(..std::mem::take(&mut fed));
                }
            }
            for block in live.finish() {
                let _ = review_tx.send((now, block));
            }
            voices = live.voices();
            break;
        }
        drop(review_tx);
        let spoken = reviewing.join().unwrap_or_default().into_iter();
        let spoken: Vec<_> = spoken
            .filter(|(from, _)| *from == now)
            .map(|s| s.1)
            .collect();
        if setup.mode.separates_people() && !spoken.is_empty() && !control.is_cancelled() {
            let (turns, genders, heard) = engine.turns(&whole);
            voices = heard;
            match conversation::write(&spoken, &turns, &genders) {
                Some((text, labels)) => {
                    for (person, label) in labels {
                        voices[person].label = Some(label);
                    }
                    // Quem não aparece no texto era só um ruído.
                    voices.retain(|voice| voice.label.is_some());
                    sink(Event::Conversation(text));
                }
                None => keep_main(&mut voices),
            }
        }
        if !voices.is_empty() && !control.is_cancelled() {
            sink(Event::Voices(voices));
        }
        let seconds = writing.join().unwrap_or_default();
        sink(Event::Done { seconds });
    });
    Ok(())
}

/// Se o texto é de uma pessoa só, vale a voz que mais falou.
fn keep_main(voices: &mut Vec<Heard>) {
    voices.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    voices.truncate(1);
}

/// Quem fala em gravações já salvas, sem transcrever de novo.
pub fn listen_for_voices(paths: &[PathBuf], engine: &Engine) -> Result<Vec<Heard>> {
    let mut whole = Vec::new();
    for path in paths {
        read_aac(path, |samples| {
            whole.extend(samples);
            true
        })?;
        whole.extend(vec![0.0; 3 * RATE as usize]);
    }
    Ok(engine.turns(&whole).2)
}

/// Áudio tocando. Descartar interrompe.
pub struct Playback {
    stop: Sender<()>,
    playing: Arc<AtomicBool>,
}

impl Playback {
    /// Toca um arquivo curto na saída padrão.
    pub fn start(path: &Path) -> Result<Self> {
        let mut samples = Vec::new();
        media::read(path, |block| {
            samples.extend(block);
            true
        })?;
        let (stop, stopped) = channel::<()>();
        let (ready_tx, ready) = channel();
        let playing = Arc::new(AtomicBool::new(true));
        let done = playing.clone();
        thread::spawn(move || {
            let length = Duration::from_secs_f32(samples.len() as f32 / media::RATE as f32);
            match open_speaker(samples) {
                Ok(_stream) => {
                    let _ = ready_tx.send(Ok(()));
                    // Uma folga para o fim da fala sair do aparelho.
                    let _ = stopped.recv_timeout(length + Duration::from_millis(300));
                }
                Err(error) => drop(ready_tx.send(Err(error))),
            }
            done.store(false, Ordering::Relaxed);
        });
        ready.recv().context("o áudio não iniciou")??;
        Ok(Self { stop, playing })
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

fn open_speaker(samples: Vec<f32>) -> Result<cpal::Stream> {
    let device = cpal::default_host()
        .default_output_device()
        .context("nenhuma saída de áudio encontrada")?;
    let config = device
        .default_output_config()
        .context("não foi possível abrir a saída de áudio")?;
    let rate = config.sample_rate();
    let samples = match rate == media::RATE {
        true => samples,
        false => LinearResampler::create(media::RATE as i32, rate as i32)
            .context("resampler")?
            .resample(&samples, true),
    };
    let stream = match config.sample_format() {
        SampleFormat::F32 => play::<f32>(&device, config, samples),
        SampleFormat::I16 => play::<i16>(&device, config, samples),
        SampleFormat::I32 => play::<i32>(&device, config, samples),
        other => bail!("formato de áudio não suportado: {other}"),
    }?;
    stream.play()?;
    Ok(stream)
}

fn play<T>(
    device: &cpal::Device,
    config: cpal::SupportedStreamConfig,
    samples: Vec<f32>,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels().max(1) as usize;
    let mut samples = samples.into_iter();
    Ok(device.build_output_stream(
        config.into(),
        move |data: &mut [T], _: &_| {
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(samples.next().unwrap_or(0.0)));
            }
        },
        |_| {},
        None,
    )?)
}

/// Volume em escala perceptual: −60 dB vira 0, 0 dB vira 1.
fn level(block: &[f32]) -> f32 {
    let power = block.iter().map(|s| s * s).sum::<f32>() / block.len().max(1) as f32;
    ((10.0 * power.max(1e-9).log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// AAC-LC em ADTS: cada quadro é independente, então uma queda não corrompe o que já foi salvo.
pub(crate) struct AacWriter {
    encoder: Encoder,
    resampler: Option<LinearResampler>,
    file: BufWriter<File>,
    buffer: Vec<u8>,
}

impl AacWriter {
    pub(crate) fn create(path: &Path, rate: u32) -> Result<Self> {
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

    /// Amostras que saem antes da primeira que entrou.
    pub(crate) fn delay(&self) -> Result<usize> {
        let info = self.encoder.info();
        let info = info.map_err(|e| anyhow!("codificador AAC: {e:?}"))?;
        Ok(info.nDelay as usize)
    }

    pub(crate) fn write(&mut self, samples: &[f32]) -> Result<()> {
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

    pub(crate) fn finish(mut self) -> Result<()> {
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
    fn reads_back_what_it_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.aac");
        let mut writer = AacWriter::create(&path, 48_000).unwrap();
        let tone: Vec<f32> = (0..96_000)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.3)
            .collect();
        writer.write(&tone).unwrap();
        writer.finish().unwrap();
        let read = |path: &Path| {
            let mut all = Vec::new();
            read_aac(path, |s| {
                all.extend(s);
                true
            })
            .map(|_| all)
        };
        let all = read(&path).unwrap();
        assert!((32_000..34_500).contains(&all.len()), "{}", all.len());
        let middle = &all[8_000..24_000];
        let power = middle.iter().map(|s| s * s).sum::<f32>() / middle.len() as f32;
        assert!((power - 0.045).abs() < 0.005, "{power}");

        // Danificado no meio e cortado no fim: o que sobrou ainda serve.
        let mut bytes = fs::read(&path).unwrap();
        bytes.truncate(bytes.len() * 3 / 4);
        let half = bytes.len() / 2;
        bytes[half..half + 300].fill(0x55);
        fs::write(&path, &bytes).unwrap();
        assert!(read(&path).unwrap().len() > 12_000);

        fs::write(&path, b"isto nao e audio").unwrap();
        assert!(read(&path).is_err());
        assert!(read(&dir.path().join("nada.aac")).is_err());
    }

    #[test]
    fn only_a_recording_can_switch_modes() {
        let recording = Control::switchable(Mode::Dictation);
        recording.switch(Mode::Meeting);
        assert_eq!(recording.mode(), Some(Mode::Meeting));
        let import = Control::default();
        import.switch(Mode::Meeting);
        assert_eq!(import.mode(), None);
    }

    #[test]
    fn a_lost_microphone_is_replaced() {
        let (tx, rx) = channel();
        tx.send(Signal::Lost(0)).unwrap();
        tx.send(Signal::Lost(0)).unwrap(); // repetido: não reabre de novo
        let mut opened = Vec::new();
        keep_open((), &rx, REOPEN_LIMIT, |id| {
            opened.push(id);
            if id == 1 {
                bail!("ainda sem microfone");
            }
            tx.send(Signal::Stop).unwrap();
            Ok(())
        })
        .unwrap();
        assert_eq!(opened, [1, 2]);

        tx.send(Signal::Lost(0)).unwrap();
        assert!(keep_open((), &rx, Duration::ZERO, |_| bail!("nenhum")).is_err());
    }

    #[test]
    fn level_is_bounded() {
        assert_eq!(level(&[]), 0.0);
        assert_eq!(level(&[0.0; 64]), 0.0);
        assert_eq!(level(&[1.0; 64]), 1.0);
    }
}
