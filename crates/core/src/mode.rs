//! Para que serve a gravação. Ditado e conversa pedem escolhas opostas do mesmo motor de fala.

use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// Fala para o app: a prévia é rápida, quem só está por perto fica de fora e o texto sai
    /// logo ao parar.
    #[default]
    Dictation,
    /// Várias pessoas entre si: todas entram no texto, até as distantes do microfone, e as
    /// falas são separadas por pessoa no fim. Na tela, "Conversa"; o nome daqui é o que está
    /// salvo nos projetos.
    Meeting,
}

impl Mode {
    pub const ALL: [Mode; 2] = [Mode::Dictation, Mode::Meeting];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Dictation => "Ditado",
            Mode::Meeting => "Conversa",
        }
    }

    /// Numa conversa, uma voz baixa e nova é um participante longe do microfone, não um vizinho.
    pub(crate) fn filters_background(self) -> bool {
        self == Mode::Dictation
    }

    /// Certeza mínima, de 0 a 1, para um som contar como fala. Com 0,5, frases inteiras de quem
    /// está longe do microfone se perdem.
    pub(crate) fn speech_threshold(self) -> f32 {
        match self {
            Mode::Dictation => 0.5,
            Mode::Meeting => 0.25,
        }
    }

    /// Exige ouvir a gravação inteira de novo ao parar.
    pub(crate) fn separates_people(self) -> bool {
        self == Mode::Meeting
    }

    /// Áudio novo necessário para refazer a prévia. Quem dita acompanha palavra por palavra;
    /// numa conversa longa, é melhor deixar o processador para a revisão.
    pub(crate) fn preview_every(self) -> Duration {
        match self {
            Mode::Dictation => Duration::from_millis(500),
            Mode::Meeting => Duration::from_secs(2),
        }
    }
}
