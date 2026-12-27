//! Ligação entre a janela do app e os processos MCP que os clientes abrem.
//!
//! Tudo passa por uma pasta: o arquivo `ligado` é o botão do app, e cada processo mantém um
//! `<pid>.json` dizendo quem está conectado e o que faz. Sem portas nem rede.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    time::{Duration, SystemTime},
};

/// De quanto em quanto tempo uma conexão renova seu arquivo.
pub(crate) const BEAT: Duration = Duration::from_secs(3);
/// Sem renovação por este tempo, o processo morreu sem se despedir.
const STALE: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Client {
    pub name: String,
    /// O que está fazendo agora, como "gravando".
    pub doing: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Link {
    dir: PathBuf,
}

impl Link {
    pub fn open() -> Result<Self> {
        let base = dirs::data_local_dir().context("pasta de dados do usuário não encontrada")?;
        Ok(Self::at(base.join("ars-et-labor").join("mcp")))
    }

    pub(crate) fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn is_on(&self) -> bool {
        self.dir.join("ligado").exists()
    }

    /// Vale na hora, inclusive para quem já está conectado.
    pub fn set_on(&self, on: bool) -> Result<()> {
        let flag = self.dir.join("ligado");
        let done = if on {
            fs::create_dir_all(&self.dir).and_then(|()| fs::write(flag, ""))
        } else {
            match fs::remove_file(flag) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        };
        done.context("não foi possível mudar o MCP")
    }

    /// Quem está conectado agora.
    pub fn clients(&self) -> Vec<Client> {
        let mut clients: Vec<Client> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
            .filter_map(|entry| {
                let written = entry.metadata().ok()?.modified().ok()?;
                let age = SystemTime::now()
                    .duration_since(written)
                    .unwrap_or_default();
                if age > STALE {
                    // Se o processo só estava suspenso, ele cria o arquivo de novo.
                    let _ = fs::remove_file(entry.path());
                    return None;
                }
                serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()
            })
            .collect();
        // Quem está fazendo algo vem primeiro.
        clients.sort_by(|a, b| (a.doing.is_none(), &a.name).cmp(&(b.doing.is_none(), &b.name)));
        clients
    }

    fn own_file(&self) -> PathBuf {
        self.dir.join(format!("{}.json", std::process::id()))
    }

    pub(crate) fn announce(&self, client: &Client) -> Result<()> {
        // Escreve ao lado e troca, para o app nunca ler um arquivo pela metade.
        let partial = self.own_file().with_extension("tmp");
        fs::write(&partial, serde_json::to_vec(client)?)?;
        fs::rename(&partial, self.own_file())?;
        Ok(())
    }

    pub(crate) fn leave(&self) {
        let _ = fs::remove_file(self.own_file());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_on_and_off_and_shows_who_is_connected() {
        let root = tempfile::tempdir().unwrap();
        let link = Link::at(root.path().join("mcp"));
        assert!(!link.is_on() && link.clients().is_empty());
        link.set_on(false).unwrap();
        link.set_on(true).unwrap();
        assert!(link.is_on());

        let client = Client {
            name: "Claude Code".into(),
            doing: Some("gravando".into()),
        };
        link.announce(&client).unwrap();
        assert_eq!(link.clients(), std::slice::from_ref(&client));

        let old = SystemTime::now() - STALE * 2;
        let file = fs::File::options()
            .write(true)
            .open(link.own_file())
            .unwrap();
        file.set_modified(old).unwrap();
        drop(file);
        assert!(link.clients().is_empty());

        link.announce(&client).unwrap();
        link.leave();
        assert!(link.clients().is_empty());
        link.set_on(false).unwrap();
        assert!(!link.is_on());
    }
}
