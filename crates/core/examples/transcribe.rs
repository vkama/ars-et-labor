//! Passa um WAV pelo mesmo caminho do microfone, em tempo real ou o mais rápido possível.
//!
//! `cargo run -p ars-core --release --example transcribe -- fala.wav [--live] [--polish]`

use ars_core::{Event, append, audio, llm, models, speech::Engine};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let live = args.iter().any(|a| a == "--live");
    let wave = sherpa_onnx::Wave::read(&args[0]).expect("WAV inválido");

    let started = Instant::now();
    let paths = models::ensure(&models::default_dir()?, |p| eprintln!("{p:?}"))?;
    let engine = Arc::new(Engine::load(&paths)?);
    eprintln!("modelo carregado em {:.1?}", started.elapsed());

    let started = Instant::now();
    let (events_tx, events) = mpsc::channel();
    let (audio_tx, audio_rx) = mpsc::channel();
    let out = std::env::temp_dir().join("transcribe.aac");
    let rate = wave.sample_rate() as u32;
    let sink = Arc::new(move |e| drop(events_tx.send(e)));
    audio::spawn_pipeline(&out, rate, audio_rx, engine, sink)?;
    let samples = wave.samples().to_vec();
    thread::spawn(move || {
        for block in samples.chunks(rate as usize / 50) {
            let _ = audio_tx.send(block.to_vec());
            if live {
                thread::sleep(Duration::from_millis(20));
            }
        }
    });

    let mut text = String::new();
    for event in events {
        match event {
            Event::Level(_) => {}
            Event::Partial(t) => eprintln!("[{:5.1?}] … {t}", started.elapsed()),
            Event::Final { text: t, pause } => {
                eprintln!("[{:5.1?}] ✓ {t} (pausa {pause:.1}s)", started.elapsed());
                append(&mut text, &t, pause);
            }
            Event::Error(e) => eprintln!("erro: {e}"),
            Event::Done { seconds } => {
                eprintln!(
                    "{seconds:.1}s de áudio em {:.1?} → {}",
                    started.elapsed(),
                    out.display()
                );
                break;
            }
        }
    }
    println!("{text}");
    if args.iter().any(|a| a == "--polish") {
        for provider in llm::Provider::ALL {
            println!(
                "\n--- {}\n{:?}",
                provider.label(),
                llm::polish(provider, &text)
            );
        }
    }
    Ok(())
}
