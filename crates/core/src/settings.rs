//! Preferências da pessoa, em um arquivo só. As chaves de API não ficam aqui: elas vão para o
//! cofre de senhas do sistema (veja [`llm`](crate::llm)).

use crate::{Language, llm::Provider};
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Idioma dos projetos novos.
    pub language: Language,
    /// LLM que já vem escolhida para lapidar.
    pub provider: Provider,
    pub claude: Account,
    pub chatgpt: Account,
    pub gemini: Account,
    /// Guarda as vozes ouvidas, para reconhecê-las depois.
    pub remember_voices: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: Language::default(),
            provider: Provider::default(),
            claude: Account::default(),
            chatgpt: Account::default(),
            gemini: Account {
                access: Access::Key,
                model: None,
            },
            remember_voices: true,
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

    fn save_to(&self, path: &Path) -> Result<()> {
        crate::write_atomic(path, &serde_json::to_vec_pretty(self)?)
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
        assert!(old.remember_voices);
        fs::write(&path, "{").unwrap();
        assert!(Settings::load_from(&path).is_err());
    }
}
