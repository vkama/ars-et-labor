//! Conversa online: o som do computador (os outros) e o microfone (quem usa o app) viram uma
//! gravação só. Serve para qualquer programa, porque ouve o que o Windows toca, não o programa.

use anyhow::Result;
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

/// Taxa das duas fontes e da gravação.
pub(crate) const RATE: u32 = 48_000;

/// Áudio que uma fonte acumula antes de entrar na mistura: absorve atrasos na entrega.
const CUSHION: usize = RATE as usize / 10;

/// Som de todos os programas, menos este. Descartar interrompe.
pub(crate) struct Computer {
    stop: Arc<AtomicBool>,
}

impl Drop for Computer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Computer {
    /// Só volta depois de a captura abrir. `failed` recebe o erro se ela morrer no meio.
    #[cfg(windows)]
    pub(crate) fn open(
        audio: Sender<Vec<f32>>,
        failed: impl FnOnce(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        use anyhow::Context as _;
        let stop = Arc::<AtomicBool>::default();
        let stopped = stop.clone();
        let (ready_tx, ready) = std::sync::mpsc::channel();
        // Os objetos de áudio do Windows ficam na thread que os criou.
        thread::spawn(move || {
            let capture = match windows::Capture::open() {
                Ok(capture) => capture,
                Err(error) => return drop(ready_tx.send(Err(error))),
            };
            let _ = ready_tx.send(Ok(()));
            if let Err(error) = capture.run(&audio, &stopped) {
                failed(error);
            }
        });
        ready
            .recv()
            .context("a captura do som do computador não iniciou")?
            .context("não foi possível ouvir o som do computador (requer o Windows 10 2004 ou mais novo)")?;
        Ok(Self { stop })
    }

    #[cfg(not(windows))]
    pub(crate) fn open(
        _: Sender<Vec<f32>>,
        _: impl FnOnce(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        anyhow::bail!("gravar conversas online só funciona no Windows, por enquanto")
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use wasapi::{
        AudioCaptureClient, AudioClient, Direction, Handle, SampleType, StreamMode, WaveFormat,
    };

    pub(super) struct Capture {
        client: AudioClient,
        reader: AudioCaptureClient,
        event: Handle,
    }

    impl Capture {
        /// Ouve os programas, não um aparelho: trocar de fone ou baixar o volume no meio da
        /// conversa não interrompe nada. Excluir este processo deixa de fora o player do app.
        pub(super) fn open() -> Result<Self> {
            wasapi::initialize_mta().ok()?;
            let mut client =
                AudioClient::new_application_loopback_client(std::process::id(), false)?;
            let format = WaveFormat::new(32, 32, SampleType::Float, RATE as usize, 1, None);
            let mode = StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: 0,
            };
            client.initialize_client(&format, Direction::Capture, mode, None)?;
            let event = client.set_get_eventhandle()?;
            let reader = client.get_audiocaptureclient()?;
            client.start_stream()?;
            Ok(Self {
                client,
                reader,
                event,
            })
        }

        pub(super) fn run(self, audio: &Sender<Vec<f32>>, stop: &AtomicBool) -> Result<()> {
            let mut bytes = VecDeque::new();
            while !stop.load(Ordering::Relaxed) {
                // Sem nada tocando, o aviso pode não vir; o misturador completa com silêncio.
                let _ = self.event.wait_for_event(200);
                while self.reader.get_next_packet_size()?.unwrap_or(0) > 0 {
                    self.reader.read_from_device_to_deque(&mut bytes)?;
                }
                let samples: Vec<f32> = bytes
                    .make_contiguous()
                    .as_chunks()
                    .0
                    .iter()
                    .map(|&sample| f32::from_le_bytes(sample))
                    .collect();
                bytes.clear();
                if !samples.is_empty() && audio.send(samples).is_err() {
                    break;
                }
            }
            self.client.stop_stream()?;
            Ok(())
        }
    }
}

/// Soma as fontes no ritmo do relógio até todas fecharem. Uma fonte parada, como um microfone
/// sendo trocado, vira silêncio e não segura a outra.
pub(crate) fn mix(sources: [Receiver<Vec<f32>>; 2], out: &Sender<Vec<f32>>) {
    let mut tracks = [Track::default(), Track::default()];
    let started = Instant::now();
    let mut sent = 0;
    loop {
        thread::sleep(Duration::from_millis(20));
        let mut open = false;
        for (track, source) in tracks.iter_mut().zip(&sources) {
            open |= loop {
                match source.try_recv() {
                    Ok(samples) => track.push(&samples),
                    Err(TryRecvError::Empty) => break true,
                    Err(TryRecvError::Disconnected) => break false,
                }
            };
        }
        let queued = tracks.iter().map(|t| t.queue.len()).max().unwrap_or(0);
        if !open {
            tracks.iter_mut().for_each(|track| track.flowing = true);
            let _ = out.send(sum(&mut tracks, queued));
            return;
        }
        let now = (started.elapsed().as_secs_f64() * RATE as f64) as usize;
        // O computador pode ter dormido: isso não vira horas de silêncio na gravação.
        let due = (now - sent).min(queued.max(RATE as usize));
        sent = now;
        if out.send(sum(&mut tracks, due)).is_err() {
            return;
        }
    }
}

fn sum(tracks: &mut [Track; 2], count: usize) -> Vec<f32> {
    let mut mixed = vec![0.0; count];
    for track in tracks {
        track.add_to(&mut mixed);
    }
    mixed.iter_mut().for_each(|s| *s = s.clamp(-1.0, 1.0));
    mixed
}

#[derive(Default)]
struct Track {
    queue: VecDeque<f32>,
    /// Já juntou a folga inicial. Volta a juntar sempre que esvazia.
    flowing: bool,
}

impl Track {
    fn push(&mut self, samples: &[f32]) {
        // Os relógios dos aparelhos não batem exatamente. Numa conversa longa, o atraso que
        // sobraria sai nas pausas, sem cortar a fala.
        let quiet = samples.iter().all(|s| s.abs() < 0.003);
        if self.queue.len() < 3 * CUSHION || !quiet {
            self.queue.extend(samples);
        }
    }

    fn add_to(&mut self, mixed: &mut [f32]) {
        self.flowing |= self.queue.len() >= CUSHION;
        if !self.flowing {
            return;
        }
        self.flowing = self.queue.len() >= mixed.len();
        let count = mixed.len().min(self.queue.len());
        for (out, sample) in mixed.iter_mut().zip(self.queue.drain(..count)) {
            *out += sample;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_silent_source_does_not_hold_the_other() {
        let (mic, mic_rx) = channel();
        let (computer, computer_rx) = channel::<Vec<f32>>();
        let (out, mixed) = channel();
        let mixing = thread::spawn(move || mix([mic_rx, computer_rx], &out));
        mic.send(vec![0.25; 2 * CUSHION]).unwrap();
        thread::sleep(Duration::from_millis(400));
        computer.send(vec![0.5; CUSHION / 2]).unwrap();
        drop((mic, computer));
        mixing.join().unwrap();
        let all: Vec<f32> = mixed.iter().flatten().collect();
        // Nada se perde, nem o fim que ainda não tinha juntado a folga.
        assert_eq!(all.iter().filter(|&&s| s == 0.25).count(), 2 * CUSHION);
        assert_eq!(all.iter().filter(|&&s| s == 0.5).count(), CUSHION / 2);
    }

    #[test]
    fn sources_overlap_without_overflowing() {
        let mut tracks = [Track::default(), Track::default()];
        tracks[0].push(&[0.75; CUSHION]);
        tracks[1].push(&[0.75; CUSHION]);
        assert_eq!(sum(&mut tracks, 10), [1.0; 10]);
        tracks[1].queue.clear();
        assert_eq!(sum(&mut tracks, 10), [0.75; 10]);
    }

    #[test]
    fn delay_is_shed_only_in_silence() {
        let mut track = Track::default();
        track.push(&[0.5; 3 * CUSHION]);
        track.push(&[0.0; 480]);
        assert_eq!(track.queue.len(), 3 * CUSHION);
        track.push(&[0.5; 480]);
        assert_eq!(track.queue.len(), 3 * CUSHION + 480);
    }

    /// Precisa de outro programa tocando som. Confere que ele é ouvido sem gravar o microfone.
    #[test]
    #[ignore = "ouve o som do computador por 12 segundos"]
    fn hears_other_programs() {
        let (tx, rx) = channel();
        let computer = Computer::open(tx, |error| panic!("{error:#}")).unwrap();
        thread::sleep(Duration::from_secs(12));
        drop(computer);
        let all: Vec<f32> = rx.iter().flatten().collect();
        let peak = all.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        println!("{:.1} s, pico {peak:.3}", all.len() as f32 / RATE as f32);
        if let Some(path) = std::env::var_os("ARS_TEST_WAV") {
            let path = path.to_string_lossy();
            assert!(sherpa_onnx::write(&path, &all, RATE as i32));
        }
        assert!(peak > 0.01, "nada foi ouvido");
    }
}
