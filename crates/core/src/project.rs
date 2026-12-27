//! Um projeto é uma pasta comum, legível sem o app:
//!
//! ```text
//! Documentos/Ars et Labor/2026-12-25 14h12m07/
//!   projeto.json      título, data, duração, modo e idioma
//!   audio.aac         gravação original (audio-2.aac, ... se continuar depois)
//!   audio.tempos.json quando cada palavra é dita, criado ao ouvir (audio-2.tempos.json, ...)
//!   transcricao.md    o que foi dito
//!   lapidado.md       versão corrigida pela LLM
//!   *.anterior.md     versões guardadas antes de refazer uma etapa
//!   ao-fundo.md       conversas próximas, separadas da transcrição
//! ```

use crate::{Language, Mode, Setup, settings::Settings, write_atomic};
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
    /// Ausente em projetos de antes de os modos existirem.
    #[serde(default)]
    mode: Option<Mode>,
    #[serde(default)]
    language: Language,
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
    if let Some(folder) = Settings::load().unwrap_or_default().folder {
        return Ok(folder);
    }
    usual_root()
}

/// A pasta dos projetos quando a pessoa não escolheu outra.
pub fn usual_root() -> Result<PathBuf> {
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

/// Projeto pelo nome da pasta. Só encontra o que [`list`] mostra, nunca um caminho qualquer.
pub fn find(root: &Path, id: &str) -> Option<Project> {
    list(root).into_iter().find(|p| p.id() == id)
}

impl Project {
    pub fn create(root: &Path, setup: impl Into<Setup>) -> Result<Self> {
        let setup = setup.into();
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
                mode: Some(setup.mode),
                language: setup.language,
            },
        };
        project.save_meta()?;
        Ok(project)
    }

    fn open(dir: PathBuf) -> Result<Self> {
        let meta = serde_json::from_slice(&fs::read(dir.join("projeto.json"))?)?;
        let mut project = Self { dir, meta };
        if project.meta.mode.is_none() {
            // Antes dos modos, toda gravação com mais de uma pessoa saía marcada.
            let transcript = project.read(Stage::Transcript).unwrap_or_default();
            let marked = transcript.lines().any(|l| l.starts_with("Pessoa 1: "));
            project.meta.mode = Some(if marked {
                Mode::Meeting
            } else {
                Mode::Dictation
            });
        }
        Ok(project)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Nome da pasta, único entre os projetos.
    pub fn id(&self) -> String {
        let name = self.dir.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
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
        self.reload_meta();
        self.meta.title = title.trim().to_owned();
        self.save_meta()
    }

    /// Como a próxima gravação, ou a transcrição refeita, trata as vozes.
    pub fn mode(&self) -> Mode {
        self.meta.mode.unwrap_or_default()
    }

    pub fn setup(&self) -> Setup {
        Setup {
            mode: self.mode(),
            language: self.meta.language,
        }
    }

    pub fn set_setup(&mut self, setup: Setup) -> Result<()> {
        self.reload_meta();
        self.meta.mode = Some(setup.mode);
        self.meta.language = setup.language;
        self.save_meta()
    }

    pub fn add_seconds(&mut self, seconds: f32) -> Result<()> {
        self.reload_meta();
        self.meta.seconds += seconds;
        self.save_meta()
    }

    /// O app e o servidor MCP podem estar abertos juntos: vale o que está em disco.
    fn reload_meta(&mut self) {
        if let Ok(fresh) = Self::open(self.dir.clone()) {
            self.meta = fresh.meta;
        }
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

    /// Onde fica o áudio de uma importação até ela terminar bem.
    pub fn import_file(&self) -> PathBuf {
        self.dir
            .join(format!("importando-{}.tmp", std::process::id()))
    }

    /// Conclui uma importação: o áudio vira mais uma gravação do projeto. `transcript` é o texto
    /// inteiro, com o que já existia; `background` é só o que há de novo.
    pub fn commit_import(
        &mut self,
        file: &Path,
        transcript: &str,
        background: &str,
        seconds: f32,
    ) -> Result<()> {
        fs::rename(file, self.next_audio()).context("não foi possível guardar o áudio")?;
        self.add_seconds(seconds)?;
        if !transcript.trim().is_empty() {
            self.write(Stage::Transcript, transcript)?;
            if !self.has_title() {
                self.set_title(&title_from(transcript))?;
            }
        }
        if !background.trim().is_empty() {
            let mut all = self.read(Stage::Background)?;
            crate::append(&mut all, background, f32::INFINITY);
            self.write(Stage::Background, &all)?;
        }
        Ok(())
    }

    /// Desiste de uma importação. Devolve se o projeto, que só existia para ela, foi removido.
    pub fn discard_import(&self, file: &Path) -> bool {
        let _ = fs::remove_file(file);
        self.remove_if_empty()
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
        if old == text || (text.trim().is_empty() && !self.has(stage)) {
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

    /// Desfaz o que uma gravação escreveu numa etapa, sem guardar versão: `text` é o que havia.
    pub fn restore(&self, stage: Stage, text: &str) -> Result<()> {
        if !text.is_empty() {
            return self.write(stage, text);
        }
        match fs::remove_file(self.dir.join(stage.file())) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(error).context("não foi possível atualizar o projeto")
            }
            _ => Ok(()),
        }
    }

    /// Troca a marcação de quem fala, como "Pessoa 1", na transcrição e na versão lapidada. As
    /// versões atuais ficam guardadas. Devolve quantas falas mudaram.
    pub fn rename_speaker(&self, from: &str, to: &str) -> Result<usize> {
        let mut changed = 0;
        for stage in [Stage::Transcript, Stage::Polished] {
            let (text, count) = rename_labels(&self.read(stage)?, from, to);
            if count > 0 {
                self.replace(stage, &text)?;
                changed += count;
            }
        }
        Ok(changed)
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

/// Só no começo da linha: "Pessoa 1" no meio de uma frase é conversa, não marcação. As LLMs às
/// vezes põem a marcação em negrito.
fn rename_labels(text: &str, from: &str, to: &str) -> (String, usize) {
    let mut count = 0;
    let lines = text.split('\n').map(|line| {
        for (open, close) in [("", ":"), ("**", ":**"), ("**", "**:")] {
            let label = format!("{open}{from}{close}");
            if let Some(said) = line.strip_prefix(&label) {
                count += 1;
                return format!("{open}{to}{close}{said}");
            }
        }
        line.to_owned()
    });
    let text = lines.collect::<Vec<_>>().join("\n");
    (text, count)
}

/// Título provisório: a primeira frase, ou só o começo dela.
pub fn title_from(text: &str) -> String {
    const WORDS: usize = 7;
    let sentence = text
        .split_inclusive(['.', '?', '!', '\n'])
        .next()
        .unwrap_or_default();
    let sentence = match sentence.split_once(": ") {
        Some((label, said)) if crate::names::is_label(label) => said,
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
    fn restoring_leaves_no_trace_of_the_recording() {
        let root = tempfile::tempdir().unwrap();
        let project = Project::create(root.path(), Mode::Dictation).unwrap();
        project.restore(Stage::Background, "").unwrap();
        project.write(Stage::Background, "vizinho").unwrap();
        project.restore(Stage::Background, "").unwrap();
        assert!(!project.has(Stage::Background));
        project.write(Stage::Background, "antes, vizinho").unwrap();
        project.restore(Stage::Background, "antes").unwrap();
        assert_eq!(project.read(Stage::Background).unwrap(), "antes");
    }

    #[test]
    fn round_trip() {
        let root = tempfile::tempdir().unwrap();
        let mut a = Project::create(root.path(), Mode::Dictation).unwrap();
        let b = Project::create(root.path(), Mode::Dictation).unwrap();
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

        // Outra cópia do mesmo projeto não desfaz a mudança da primeira.
        let mut stale = find(root.path(), &a.id()).unwrap();
        a.set_title("Novo").unwrap();
        stale.add_seconds(3.0).unwrap();
        assert_eq!(stale.title(), "Novo");
        assert!(find(root.path(), "..").is_none());
        a.replace(Stage::Background, "  ").unwrap();
        assert!(!a.has(Stage::Background));

        assert!(!a.remove_if_empty());
        assert!(b.remove_if_empty());
        assert_eq!(list(root.path()).len(), 1);
    }

    #[test]
    fn imports_are_all_or_nothing() {
        let root = tempfile::tempdir().unwrap();
        let mut project = Project::create(root.path(), Mode::Dictation).unwrap();
        let file = project.import_file();
        fs::write(&file, b"aac").unwrap();
        assert!(project.audios().is_empty());
        project
            .commit_import(&file, "Oi, tudo bem?", "", 4.0)
            .unwrap();
        assert!(!file.exists());
        assert_eq!(project.audios().len(), 1);
        assert_eq!((project.title(), project.seconds()), ("Oi, tudo bem?", 4.0));
        assert!(!project.has(Stage::Background));

        fs::write(&file, b"aac").unwrap();
        assert!(!project.discard_import(&file));
        assert_eq!(project.audios().len(), 1);

        let new = Project::create(root.path(), Mode::Dictation).unwrap();
        fs::write(new.import_file(), b"aac").unwrap();
        assert!(new.discard_import(&new.import_file()));
        assert!(!new.dir().exists());
    }

    #[test]
    fn mode_is_kept_and_guessed_for_old_projects() {
        let root = tempfile::tempdir().unwrap();
        let reopen = |p: &Project| find(root.path(), &p.id()).unwrap();
        let mut project = Project::create(root.path(), Mode::Meeting).unwrap();
        assert_eq!(reopen(&project).mode(), Mode::Meeting);
        let setup = Setup {
            mode: Mode::Dictation,
            language: Language::Spanish,
        };
        project.set_setup(setup).unwrap();
        assert_eq!(list(root.path())[0].setup(), setup);
        assert_eq!(reopen(&project).mode(), Mode::Dictation);

        let old = r#"{"title":"","created":"2026-12-25T14:12:07-03:00","seconds":3.0}"#;
        fs::write(project.dir().join("projeto.json"), old).unwrap();
        project
            .write(Stage::Transcript, "Oi. Pessoa 1: não é marcação.")
            .unwrap();
        assert_eq!(reopen(&project).mode(), Mode::Dictation);
        project
            .write(
                Stage::Transcript,
                "Antes.\n\nPessoa 1: Oi.\n\nPessoa 2: Olá.",
            )
            .unwrap();
        assert_eq!(reopen(&project).mode(), Mode::Meeting);
    }

    #[test]
    fn renames_who_is_speaking() {
        let root = tempfile::tempdir().unwrap();
        let project = Project::create(root.path(), Mode::Meeting).unwrap();
        let text = "Pessoa 1: Oi, Pessoa 1: tudo?\n\nPessoa 12: Tudo.\n\nPessoa 1: Bom.";
        project.write(Stage::Transcript, text).unwrap();
        project
            .write(Stage::Polished, "**Pessoa 1:** Oi.\n\n**Pessoa 12**: Tudo.")
            .unwrap();
        assert_eq!(project.rename_speaker("Pessoa 1", "Ana").unwrap(), 3);
        assert_eq!(
            project.read(Stage::Transcript).unwrap(),
            "Ana: Oi, Pessoa 1: tudo?\n\nPessoa 12: Tudo.\n\nAna: Bom."
        );
        assert_eq!(
            project.read(Stage::Polished).unwrap(),
            "**Ana:** Oi.\n\n**Pessoa 12**: Tudo."
        );
        assert_eq!(project.rename_speaker("Pessoa 9", "Ana").unwrap(), 0);
        let backup = project.dir().join("transcricao.anterior.md");
        assert_eq!(fs::read_to_string(backup).unwrap(), text);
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
