//! Passa um WAV pelo mesmo caminho do microfone, em tempo real ou o mais rápido possível.
//!
//! Com um `.aac`, refaz a transcrição como o botão do app.
//!
//! `cargo run -p ars-core --release --example transcribe -- fala.wav [--meeting | --switch] [--live] [--polish] [--no-review]`

use ars_core::{Event, Mode, Setup, append, audio, llm, models, speech::Engine};
use std::{
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = if args.iter().any(|a| a == "--meeting") {
        Mode::Meeting
    } else {
        Mode::Dictation
    };
    // Começa como ditado e vira conversa na metade, como quem escolheu o modo errado.
    let switch = args.iter().any(|a| a == "--switch");
    let setup = Setup::from(mode);
    let live = args.iter().any(|a| a == "--live");

    let started = Instant::now();
    let paths = models::ensure(&models::default_dir()?, |p| eprintln!("{p:?}"))?;
    let engine = Arc::new(Engine::load(&paths)?);
    if !args.iter().any(|a| a == "--no-review") {
        engine.load_reviewer(&models::ensure_reviewer(&models::default_dir()?, |p| {
            eprintln!("{p:?}")
        })?)?;
    }
    eprintln!("modelo carregado em {:.1?}", started.elapsed());

    let started = Instant::now();
    let (events_tx, events) = mpsc::channel();
    let out = std::env::temp_dir().join("transcribe.aac");
    let sink = Arc::new(move |e| drop(events_tx.send(e)));
    let files: Vec<_> = args.iter().filter(|a| a.ends_with(".aac")).collect();
    if files.is_empty() {
        let wave = sherpa_onnx::Wave::read(&args[0]).expect("WAV inválido");
        let rate = wave.sample_rate() as u32;
        let samples = wave.samples().to_vec();
        let (audio_tx, audio_rx) = mpsc::channel();
        let control = Arc::new(audio::Control::switchable(mode));
        audio::spawn_pipeline(
            Some(&out),
            rate,
            audio_rx,
            setup,
            engine,
            sink,
            control.clone(),
        )?;
        thread::spawn(move || {
            let half = samples.len() / 2;
            for (i, block) in samples.chunks(rate as usize / 50).enumerate() {
                if switch && i * (rate as usize / 50) >= half {
                    control.switch(Mode::Meeting);
                }
                let _ = audio_tx.send(block.to_vec());
                if live {
                    thread::sleep(Duration::from_millis(20));
                }
            }
        });
    } else {
        let paths = files.into_iter().map(Into::into).collect();
        audio::Reprocessing::start(paths, setup, engine, sink)?;
    }

    let mut blocks: Vec<(String, f32)> = Vec::new();
    for event in events {
        match event {
            Event::Level(_) | Event::Processed(_) | Event::Length(_) | Event::Fetching(_) => {}
            Event::Partial(t) => eprintln!("[{:5.1?}] … {t}", started.elapsed()),
            Event::Final { text: t, pause } => {
                eprintln!("[{:5.1?}] ✓ {t} (pausa {pause:.1}s)", started.elapsed());
                blocks.push((t, pause));
            }
            Event::Reviewed { block, text } => {
                eprintln!("[{:5.1?}] ★ {text}", started.elapsed());
                blocks[block].0 = text;
            }
            Event::Background { text, at } => {
                eprintln!("[{:5.1?}] ◌ ao fundo, {at:.1}s: {text}", started.elapsed())
            }
            Event::Restarted => {
                eprintln!("[{:5.1?}] ouvindo de novo em outro modo", started.elapsed());
                blocks.clear();
            }
            Event::Conversation(text) => {
                eprintln!("[{:5.1?}] falas separadas por pessoa", started.elapsed());
                blocks = vec![(text, 0.0)];
            }
            Event::Voices(voices) => {
                for voice in voices {
                    eprintln!("voz {:?}: {:.1}s", voice.label, voice.seconds);
                }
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
    let mut text = String::new();
    for (t, pause) in &blocks {
        append(&mut text, t, *pause);
    }
    println!("{text}");
    if args.iter().any(|a| a == "--polish") {
        for provider in llm::Provider::ALL {
            println!(
                "\n--- {}\n{:?}",
                provider.label(),
                llm::polish(provider, mode, &text)
            );
        }
    }
    Ok(())
}
