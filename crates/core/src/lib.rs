//! Tudo que não é interface: captura, fala, modelos, LLMs e projetos em disco.

pub mod audio;
pub mod llm;
pub mod models;
pub mod project;
pub mod speech;

/// O que acontece durante uma gravação, na ordem em que acontece.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Volume do trecho mais recente, de 0 a 1.
    Level(f32),
    /// Hipótese do trecho que ainda está sendo falado; substitui a anterior.
    Partial(String),
    /// Trecho concluído. `pause` é o silêncio, em segundos, desde o trecho anterior.
    Final { text: String, pause: f32 },
    /// A captura ou a gravação do arquivo falhou.
    Error(String),
    /// Áudio salvo e último trecho transcrito. É sempre o último evento.
    Done { seconds: f32 },
}

pub type Sink = std::sync::Arc<dyn Fn(Event) + Send + Sync>;

/// Junta um trecho ao texto; uma pausa longa abre um novo parágrafo.
pub fn append(text: &mut String, segment: &str, pause: f32) {
    const PARAGRAPH_PAUSE: f32 = 2.0;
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
