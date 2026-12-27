//! Preferências da pessoa, em um arquivo só. As chaves de API não ficam aqui: elas vão para o
//! cofre de senhas do sistema (veja [`llm`](crate::llm)).

use crate::{Language, Mode, Setup, llm::Provider, voices::Recognition};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Como o app fala com uma LLM.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Pela assinatura da pessoa, no CLI oficial já logado.
    #[default]
    Cli,
    /// Pela API, com uma chave da pessoa.
    Key,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub access: Access,
    /// Modelo usado pela API.
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Light, Appearance::Dark];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::System => "Do sistema",
            Appearance::Light => "Claro",
            Appearance::Dark => "Escuro",
        }
    }
}

/// Aparelho de gravação. O nome fica junto para mostrar mesmo quando ele está desconectado.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Idioma dos projetos novos.
    pub language: Language,
    /// Modo dos projetos novos.
    pub mode: Mode,
    /// Sem isso, vale o padrão do sistema.
    pub microphone: Option<Microphone>,
    /// Pasta dos projetos. Sem isso, `Documentos/Ars et Labor`.
    pub folder: Option<PathBuf>,
    /// LLM que já vem escolhida para lapidar.
    pub provider: Provider,
    pub claude: Account,
    pub chatgpt: Account,
    pub gemini: Account,
    /// Guarda as vozes ouvidas, para reconhecê-las depois.
    pub remember_voices: bool,
    pub recognition: Recognition,
    /// Nomes e termos que a LLM deve escrever certo ao lapidar.
    pub vocabulary: String,
    /// Preferências de estilo ao lapidar.
    pub instructions: String,
    /// Lapida sozinho ao parar uma gravação no app.
    pub polish_on_stop: bool,
    /// Clientes MCP podem gravar.
    pub mcp_microphone: bool,
    pub appearance: Appearance,
    /// Procura e baixa versões novas sozinho. Instalar depende sempre de um clique.
    pub check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            mode: Mode::default(),
            microphone: None,
            folder: None,
            provider: Provider::default(),
            claude: Account::default(),
            chatgpt: Account::default(),
            gemini: Account {
                access: Access::Key,
                model: None,
            },
            remember_voices: true,
            recognition: Recognition::default(),
            vocabulary: String::new(),
            instructions: String::new(),
            polish_on_stop: false,
            mcp_microphone: true,
            appearance: Appearance::default(),
            check_updates: true,
        }
    }
}

/// Onde ficam as preferências e as vozes: dados deste computador, fora da pasta dos projetos,
/// que pode ser sincronizada com a nuvem.
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ARS_ET_LABOR_DATA") {
        return Ok(dir.into());
    }
    let base = dirs::data_local_dir().context("pasta de dados do usuário não encontrada")?;
    Ok(base.join("ars-et-labor"))
}

impl Settings {
    pub fn load() -> Result<Self> {
        Self::load_from(&data_dir()?.join("config.json"))
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&data_dir()?.join("config.json"))
    }

    fn load_from(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .context("as configurações estão ilegíveis; valem as de fábrica"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).context("não foi possível ler as configurações"),
        }
    }

    /// Um arquivo ilegível é copiado para `config-ilegivel.json` antes de ser substituído. Se a
    /// cópia falhar, nada é sobrescrito.
    fn save_to(&self, path: &Path) -> Result<()> {
        if let Ok(bytes) = fs::read(path)
            && serde_json::from_slice::<Self>(&bytes).is_err()
        {
            crate::write_atomic(&path.with_file_name("config-ilegivel.json"), &bytes)?;
        }
        crate::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Como começa um projeto novo.
    pub fn setup(&self) -> Setup {
        Setup {
            mode: self.mode,
            language: self.language,
        }
    }

    pub fn account(&self, provider: Provider) -> &Account {
        match provider {
            Provider::Claude => &self.claude,
            Provider::ChatGpt => &self.chatgpt,
            Provider::Gemini => &self.gemini,
        }
    }

    pub fn account_mut(&mut self, provider: Provider) -> &mut Account {
        match provider {
            Provider::Claude => &mut self.claude,
            Provider::ChatGpt => &mut self.chatgpt,
            Provider::Gemini => &mut self.gemini,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survives_missing_and_partial_files() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("dados").join("config.json");
        let mut settings = Settings::load_from(&path).unwrap();
        assert_eq!(settings, Settings::default());
        assert_eq!(settings.gemini.access, Access::Key);

        settings.language = Language::Spanish;
        settings.account_mut(Provider::Claude).model = Some("modelo".into());
        settings.save_to(&path).unwrap();
        assert_eq!(Settings::load_from(&path).unwrap(), settings);

        // De uma versão mais antiga: o que falta vem de fábrica.
        fs::write(&path, r#"{"language":"en"}"#).unwrap();
        let old = Settings::load_from(&path).unwrap();
        assert_eq!(old.language, Language::English);
        assert!(old.remember_voices && old.mcp_microphone && !old.polish_on_stop);
        assert!(old.check_updates);
        fs::write(&path, "{").unwrap();
        assert!(Settings::load_from(&path).is_err());

        // O ilegível fica guardado, e salvar de novo não mexe na cópia.
        let copy = path.with_file_name("config-ilegivel.json");
        assert!(!copy.exists());
        settings.save_to(&path).unwrap();
        settings.save_to(&path).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), b"{");
        assert_eq!(Settings::load_from(&path).unwrap(), settings);
    }
}
