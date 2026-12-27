//! Tudo que não é interface: captura, fala, modelos, LLMs e projetos em disco.

pub mod audio;
mod call;
pub mod conversation;
pub mod cut;
pub mod draft;
pub mod language;
pub mod llm;
mod m4a;
pub mod media;
pub mod mode;
pub mod models;
pub mod names;
pub mod people;
pub mod player;
pub mod project;
pub mod settings;
pub mod speakers;
pub mod speech;
pub mod timing;
pub mod update;
pub mod voices;
pub mod youtube;

/// A data de hoje, como se escreve no Brasil.
pub fn today() -> String {
    chrono::Local::now().format("%d/%m/%Y").to_string()
}

/// O que acontece durante uma gravação, na ordem em que acontece.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Volume do trecho mais recente, de 0 a 1.
    Level(f32),
    /// Hipótese do bloco em andamento; substitui a anterior.
    Partial(String),
    /// Bloco concluído. `pause` é o silêncio, em segundos, desde o bloco anterior.
    Final { text: String, pause: f32 },
    /// Versão mais precisa do bloco `block`, contando os `Final` a partir de zero.
    /// Vazia quando o bloco era só ruído e foi para [`Event::Background`].
    Reviewed { block: usize, text: String },
    /// Fala de alguém que não parece estar falando com o app, `at` segundos após o início.
    Background { text: String, at: f32 },
    /// A revisão chegou a este ponto do áudio, em segundos.
    Processed(f32),
    /// Fração já baixada do que vem da internet; `None` quando o download termina.
    Fetching(Option<f32>),
    /// Duração, em segundos, do que está sendo importado, assim que conhecida.
    Length(f32),
    /// O modo mudou no meio da gravação, e ela será ouvida de novo desde o começo: o que veio
    /// antes, inclusive em [`Event::Background`], não vale mais.
    Restarted,
    /// Texto da gravação inteira com as falas separadas por pessoa; substitui todos os blocos.
    /// Só acontece em conversas, quando mais de uma pessoa falou.
    Conversation(String),
    /// Quem falou na gravação, para reconhecer depois. Vem no fim, se alguém falou.
    Voices(Vec<voices::Heard>),
    /// A captura ou a gravação do arquivo falhou.
    Error(String),
    /// Áudio salvo e último trecho transcrito. É sempre o último evento.
    Done { seconds: f32 },
}

pub use language::Language;
pub use mode::Mode;

/// O que muda na forma de ouvir, escolhido em cada projeto.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Setup {
    pub mode: Mode,
    pub language: Language,
}

impl From<Mode> for Setup {
    fn from(mode: Mode) -> Self {
        Self {
            mode,
            ..Self::default()
        }
    }
}

/// Escreve ao lado e troca, para ninguém ler um arquivo pela metade.
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use anyhow::Context as _;
    let temp = path.with_extension("tmp");
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&temp, bytes))
        .and_then(|_| std::fs::rename(&temp, path))
        .with_context(|| format!("não foi possível salvar {}", path.display()))
}

pub type Sink = std::sync::Arc<dyn Fn(Event) + Send + Sync>;

/// Silêncio, em segundos, que separa parágrafos.
pub const PARAGRAPH_PAUSE: f32 = 2.0;

/// Junta um trecho ao texto; uma pausa longa abre um novo parágrafo.
pub fn append(text: &mut String, segment: &str, pause: f32) {
    if segment.trim().is_empty() {
        return;
    }
    if !text.is_empty() {
        text.push_str(if pause >= PARAGRAPH_PAUSE {
            "\n\n"
        } else {
            " "
        });
    }
    text.push_str(segment.trim());
}

#[cfg(test)]
mod tests {
    #[test]
    fn long_pause_starts_a_paragraph() {
        let mut text = String::new();
        super::append(&mut text, " Oi. ", 9.0);
        super::append(&mut text, "Tudo bem?", 0.6);
        super::append(&mut text, "Outra ideia.", 3.0);
        assert_eq!(text, "Oi. Tudo bem?\n\nOutra ideia.");
    }
}
