//! Um projeto é uma pasta comum, legível sem o app:
//!
//! ```text
//! Documentos/Ars et Labor/2026-12-25 14h12m07/
//!   projeto.json      título, data e duração
//!   audio.aac         gravação original (audio-2.aac, ... se continuar depois)
//!   transcricao.md    o que foi dito
//!   lapidado.md       versão corrigida pela LLM
//!   *.anterior.md     versões guardadas antes de refazer uma etapa
//!   ao-fundo.md       conversas próximas, separadas da transcrição
//! ```

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Etapas de um projeto, em ordem. Uma etapa nova começa por uma variante aqui.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Transcript,
    Polished,
    /// Fala de quem não estava falando com o app.
    Background,
}

impl Stage {
    pub const ALL: [Stage; 3] = [Stage::Transcript, Stage::Polished, Stage::Background];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Transcript => "Transcrição",
            Stage::Polished => "Lapidado",
            Stage::Background => "Ao fundo",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Stage::Transcript => "transcricao.md",
            Stage::Polished => "lapidado.md",
            Stage::Background => "ao-fundo.md",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Meta {
    title: String,
    created: chrono::DateTime<chrono::Local>,
    #[serde(default)]
    seconds: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    dir: PathBuf,
    meta: Meta,
}

pub fn default_root() -> Result<PathBuf> {
    if let Some(root) = std::env::var_os("ARS_ET_LABOR_HOME") {
        return Ok(root.into());
    }
    let base = dirs::document_dir().or_else(dirs::home_dir);
    Ok(base
        .context("pasta Documentos não encontrada")?
        .join("Ars et Labor"))
}

/// Projetos em `root`, do mais novo para o mais antigo.
pub fn list(root: &Path) -> Vec<Project> {
    let mut projects: Vec<Project> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Project::open(entry.path()).ok())
        .collect();
    projects.sort_by_key(|p| std::cmp::Reverse(p.meta.created));
    projects
}

impl Project {
    pub fn create(root: &Path) -> Result<Self> {
        let created = chrono::Local::now();
        let name = created.format("%Y-%m-%d %Hh%Mm%S").to_string();
        fs::create_dir_all(root)?;
        let mut dir = root.join(&name);
        let mut n = 2;
        while let Err(error) = fs::create_dir(&dir) {
            if error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error).context("não foi possível criar a pasta do projeto");
            }
            dir = root.join(format!("{name} ({n})"));
            n += 1;
        }
        let project = Self {
            dir,
            meta: Meta {
                title: String::new(),
                created,
                seconds: 0.0,
            },
        };
        project.save_meta()?;
        Ok(project)
    }

    fn open(dir: PathBuf) -> Result<Self> {
        let meta = serde_json::from_slice(&fs::read(dir.join("projeto.json"))?)?;
        Ok(Self { dir, meta })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn title(&self) -> &str {
        if self.meta.title.is_empty() {
            "Sem título"
        } else {
            &self.meta.title
        }
    }

    /// "25/12 14:12 · 3 min"
    pub fn subtitle(&self) -> String {
        let when = self.meta.created.format("%d/%m %H:%M");
        match self.meta.seconds {
            s if s <= 0.0 => when.to_string(),
            s if s < 60.0 => format!("{when} · {s:.0} s"),
            s => format!("{when} · {:.0} min", s / 60.0),
        }
    }

    pub fn has_title(&self) -> bool {
        !self.meta.title.is_empty()
    }

    pub fn set_title(&mut self, title: &str) -> Result<()> {
        self.meta.title = title.trim().to_owned();
        self.save_meta()
    }

    pub fn add_seconds(&mut self, seconds: f32) -> Result<()> {
        self.meta.seconds += seconds;
        self.save_meta()
    }

    /// Caminho livre para a próxima gravação.
    pub fn next_audio(&self) -> PathBuf {
        numbered(&self.dir, "audio", "aac")
            .find(|path| !path.exists())
            .expect("a sequência não termina")
    }

    /// Gravações do projeto, em ordem.
    pub fn audios(&self) -> Vec<PathBuf> {
        numbered(&self.dir, "audio", "aac")
            .take_while(|path| path.exists())
            .collect()
    }

    /// Duração somada das gravações.
    pub fn seconds(&self) -> f32 {
        self.meta.seconds
    }

    pub fn has(&self, stage: Stage) -> bool {
        self.dir.join(stage.file()).exists()
    }

    /// Texto da etapa; vazio se ela ainda não existe.
    pub fn read(&self, stage: Stage) -> Result<String> {
        match fs::read_to_string(self.dir.join(stage.file())) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
            other => other.with_context(|| format!("não foi possível ler {}", stage.file())),
        }
    }

    pub fn write(&self, stage: Stage, text: &str) -> Result<()> {
        write_atomic(&self.dir.join(stage.file()), text.as_bytes())
    }

    /// Troca o texto de uma etapa refeita. A versão atual fica guardada em
    /// `<nome>.anterior.md`, `<nome>.anterior-2.md`..., sem nunca substituir uma mais antiga.
    pub fn replace(&self, stage: Stage, text: &str) -> Result<()> {
        let old = self.read(stage)?;
        if old == text {
            return Ok(());
        }
        let path = self.dir.join(stage.file());
        if !old.trim().is_empty() {
            let name = format!("{}.anterior", stage.file().trim_end_matches(".md"));
            let free = numbered(&self.dir, &name, "md")
                .find(|path| !path.exists())
                .expect("a sequência não termina");
            fs::copy(&path, free).context("não foi possível guardar a versão anterior")?;
        }
        if text.trim().is_empty() {
            return fs::remove_file(path).context("não foi possível atualizar o projeto");
        }
        self.write(stage, text)
    }

    /// Remove a pasta se ela só tem o `projeto.json`. Devolve se removeu.
    pub fn remove_if_empty(&self) -> bool {
        let only_meta = fs::read_dir(&self.dir).is_ok_and(|entries| entries.count() == 1);
        only_meta
            && fs::remove_file(self.dir.join("projeto.json")).is_ok()
            && fs::remove_dir(&self.dir).is_ok()
    }

    fn save_meta(&self) -> Result<()> {
        write_atomic(
            &self.dir.join("projeto.json"),
            &serde_json::to_vec_pretty(&self.meta)?,
        )
    }
}

/// `nome.ext`, `nome-2.ext`, `nome-3.ext`...
fn numbered(dir: &Path, name: &str, extension: &str) -> impl Iterator<Item = PathBuf> {
    (1..).map(move |n| match n {
        1 => dir.join(format!("{name}.{extension}")),
        n => dir.join(format!("{name}-{n}.{extension}")),
    })
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes)
        .and_then(|_| fs::rename(&temp, path))
        .with_context(|| format!("não foi possível salvar {}", path.display()))
}

/// Título provisório: a primeira frase, ou só o começo dela.
pub fn title_from(text: &str) -> String {
    const WORDS: usize = 7;
    let sentence = text
        .split_inclusive(['.', '?', '!', '\n'])
        .next()
        .unwrap_or_default();
    let sentence = match sentence.split_once(": ") {
        Some((label, said)) if label.starts_with("Pessoa ") => said,
        _ => sentence,
    };
    let mut words = sentence.split_whitespace();
    let mut title = words.by_ref().take(WORDS).collect::<Vec<_>>().join(" ");
    title.truncate(title.trim_end_matches(['.', ',', ';', ':']).len());
    if words.next().is_some() {
        title.push('…');
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let root = tempfile::tempdir().unwrap();
        let mut a = Project::create(root.path()).unwrap();
        let b = Project::create(root.path()).unwrap();
        assert_ne!(a.dir(), b.dir());
        assert_eq!(a.read(Stage::Polished).unwrap(), "");
        a.write(Stage::Transcript, "olá, ação").unwrap();
        a.write(Stage::Transcript, "olá de novo").unwrap();
        a.set_title(" Teste ").unwrap();
        fs::write(a.next_audio(), b"").unwrap();
        assert!(a.next_audio().ends_with("audio-2.aac"));

        a.write(Stage::Polished, "v1").unwrap();
        a.replace(Stage::Polished, "segunda").unwrap();
        a.replace(Stage::Polished, "segunda").unwrap(); // igual: não gera cópia
        a.replace(Stage::Polished, "terceira").unwrap();
        assert_eq!(a.read(Stage::Polished).unwrap(), "terceira");
        let second = a.dir().join("lapidado.anterior-2.md");
        assert_eq!(fs::read_to_string(second).unwrap(), "segunda");
        assert!(!a.dir().join("lapidado.anterior-3.md").exists());
        let backup = a.dir().join("lapidado.anterior.md");
        assert_eq!(fs::read_to_string(backup).unwrap(), "v1");

        let listed = list(root.path());
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0], b);
        assert_eq!(listed[1].title(), "Teste");
        assert_eq!(listed[1].read(Stage::Transcript).unwrap(), "olá de novo");

        assert!(!a.remove_if_empty());
        assert!(b.remove_if_empty());
        assert_eq!(list(root.path()).len(), 1);
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_from("Pinte de amarelo. E depois?"),
            "Pinte de amarelo"
        );
        assert_eq!(
            title_from("um dois três quatro cinco seis sete, oito"),
            "um dois três quatro cinco seis sete…"
        );
        assert_eq!(
            title_from("Pessoa 1: Vai passar por onde?"),
            "Vai passar por onde?"
        );
        assert_eq!(title_from("  "), "");
    }
}
