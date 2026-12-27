//! Mostra quando cada palavra da transcrição de um projeto é dita, sem mudar o texto.
//!
//! `cargo run -p ars-core --release --example timing -- "pasta do projeto" [--play velocidade]`

use ars_core::{conversation::Word, models, player::Player, speech::Engine, timing};
use std::{path::PathBuf, thread, time::Duration, time::Instant};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(&args[0]);
    let audios: Vec<PathBuf> = (1..)
        .map(|n| match n {
            1 => dir.join("audio.aac"),
            n => dir.join(format!("audio-{n}.aac")),
        })
        .take_while(|path| path.exists())
        .collect();
    let player = Player::open(&audios)?;
    let engine = Engine::load(&models::ensure(&models::default_dir()?, |_| {})?)?;

    let started = Instant::now();
    let mut heard: Vec<Word> = Vec::new();
    for (audio, start) in audios.iter().zip(player.starts()) {
        let words = timing::listen(audio, Some(&engine), |_, _| true)?.unwrap_or_default();
        heard.extend(words.into_iter().map(|w| Word {
            at: w.at + *start as f32,
            ..w
        }));
    }
    eprintln!(
        "{:.1} s de áudio ouvidos em {:.1?}",
        player.length(),
        started.elapsed()
    );
    for name in ["transcricao.md", "lapidado.md"] {
        let text = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let spots = timing::locate(&text, &heard);
        println!("\n{name}: {} palavras com horário", spots.len());
        for spot in &spots {
            print!("{}[{:.1}] ", &text[spot.range.clone()], spot.at);
        }
        println!();
    }

    if let Some(speed) = args.iter().skip_while(|a| *a != "--play").nth(1) {
        player.set_speed(speed.parse()?);
        let started = Instant::now();
        player.play();
        while player.is_playing() {
            thread::sleep(Duration::from_millis(500));
            eprintln!("{:.1?} → {:.2} s", started.elapsed(), player.position());
        }
        if let Some(error) = player.take_error() {
            eprintln!("erro: {error}");
        }
    }
    Ok(())
}
