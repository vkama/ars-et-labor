//! Texto de uma gravação enquanto ela acontece, montado a partir dos eventos.

use crate::append;

#[derive(Debug, Clone, Default)]
pub struct Draft {
    /// Texto que já existia no projeto.
    base: String,
    /// Blocos desta gravação, com a pausa antes de cada um.
    blocks: Vec<(String, f32)>,
}

impl Draft {
    pub fn new(base: String) -> Self {
        Self {
            base,
            blocks: Vec::new(),
        }
    }

    /// [`Event::Final`](crate::Event::Final)
    pub fn push(&mut self, text: String, pause: f32) {
        self.blocks.push((text, pause));
    }

    /// [`Event::Reviewed`](crate::Event::Reviewed)
    pub fn review(&mut self, block: usize, text: String) {
        if let Some(slot) = self.blocks.get_mut(block) {
            slot.0 = text;
        }
    }

    /// [`Event::Restarted`](crate::Event::Restarted)
    pub fn restart(&mut self) {
        self.blocks.clear();
    }

    /// [`Event::Conversation`](crate::Event::Conversation)
    pub fn replace_all(&mut self, text: String) {
        let lines = text.split('\n').map(|line| match line.split_once(": ") {
            Some((label, said)) => format!("{}: {said}", self.label(label)),
            None => line.to_owned(),
        });
        let text = lines.collect::<Vec<_>>().join("\n");
        self.blocks = vec![(text, f32::INFINITY)];
    }

    /// Marcação de uma pessoa desta gravação no texto inteiro. A numeração continua a que já
    /// existia, para "Pessoa 1" não ser gente diferente no mesmo projeto.
    pub fn label(&self, label: &str) -> String {
        let number = |label: &str| label.strip_prefix("Pessoa ")?.parse::<u32>().ok();
        let labels = self.base.lines().filter_map(|l| l.split_once(": "));
        let last = labels.filter_map(|(label, _)| number(label)).max();
        match number(label) {
            Some(n) => format!("Pessoa {}", n + last.unwrap_or(0)),
            None => label.to_owned(),
        }
    }

    /// Verdadeiro se nada foi dito nesta gravação.
    pub fn is_silent(&self) -> bool {
        self.blocks.iter().all(|(text, _)| text.is_empty())
    }

    pub fn text(&self) -> String {
        let mut text = self.base.clone();
        for (i, (block, pause)) in self.blocks.iter().enumerate() {
            // Continuar um projeto sempre abre um parágrafo.
            let pause = if i == 0 { f32::INFINITY } else { *pause };
            append(&mut text, block, pause);
        }
        text
    }

    /// O texto com a hipótese do bloco em andamento no fim.
    pub fn text_with(&self, partial: &str) -> String {
        let mut text = self.text();
        append(&mut text, partial, 0.0);
        text
    }
}

/// Acrescenta uma fala de fundo, com o horário em que ela aconteceu.
pub fn append_background(all: &mut String, text: &str, at: f32) {
    let at = at as u32;
    let line = format!("[{:02}:{:02}] {text}", at / 60, at % 60);
    append(all, &line, f32::INFINITY);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_events_of_a_recording() {
        let mut draft = Draft::new("Antes.".into());
        assert!(draft.is_silent());
        draft.push("oi".into(), 0.0);
        draft.push("ruído".into(), 0.5);
        draft.review(0, "Oi.".into());
        draft.review(1, String::new());
        draft.review(9, "não existe".into());
        assert_eq!(draft.text(), "Antes.\n\nOi.");
        assert_eq!(draft.text_with("tudo"), "Antes.\n\nOi. tudo");
        draft.replace_all("Pessoa 1: Oi.".into());
        assert_eq!(draft.text(), "Antes.\n\nPessoa 1: Oi.");
        assert!(!draft.is_silent());

        draft.restart();
        assert!(draft.is_silent());
        draft.push("De novo.".into(), 0.0);
        assert_eq!(draft.text(), "Antes.\n\nDe novo.");

        let mut more = Draft::new("Pessoa 1: Oi.\n\nPessoa 2: Olá.".into());
        more.replace_all("Pessoa 1: E aí?\n\nAna: Tudo.".into());
        assert!(more.text().ends_with("Pessoa 3: E aí?\n\nAna: Tudo."));

        let mut background = String::new();
        append_background(&mut background, "vizinho", 65.4);
        assert_eq!(background, "[01:05] vizinho");
    }
}
