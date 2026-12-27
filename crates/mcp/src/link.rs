//! Ligação entre a janela do app e os processos MCP que os clientes abrem.
//!
//! Tudo passa por uma pasta: o arquivo `ligado` é o botão do app, e cada processo mantém um
//! `<pid>.json` dizendo quem está conectado e o que faz, inclusive o texto chegando, para a
//! janela mostrar ao vivo. Sem portas nem rede.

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
/// Quantos volumes recentes acompanham uma gravação.
pub(crate) const LEVELS: usize = 36;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Client {
    pub name: String,
    /// O que está fazendo agora, como "gravando".
    pub doing: Option<String>,
    /// O trabalho em andamento num projeto.
    #[serde(default)]
    pub live: Option<Live>,
}

/// Trabalho em andamento, com o que a janela precisa para mostrá-lo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Live {
    /// Id do projeto.
    pub project: String,
    pub kind: Kind,
    /// Texto até agora e, à parte, a hipótese do bloco em andamento.
    pub text: String,
    pub partial: String,
    /// Volumes mais recentes da gravação, de 0 a 1.
    pub levels: Vec<f32>,
    /// Duração da gravação até agora.
    pub seconds: u64,
    /// Fração já feita de um download, importação ou transcrição refeita.
    pub done: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Recording,
    Finishing,
    /// Baixando o áudio que será importado.
    Fetching,
    Importing,
    Reprocessing,
    Polishing,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Recording => "gravando",
            Kind::Finishing => "revisando",
            Kind::Fetching => "baixando áudio",
            Kind::Importing => "importando áudio",
            Kind::Reprocessing => "refazendo a transcrição",
            Kind::Polishing => "lapidando",
        }
    }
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

    /// Diz aos servidores que a janela está aberta, enquanto o arquivo devolvido existir. O
    /// sistema solta a trava mesmo se o app travar ou for encerrado à força.
    pub fn hold_window(&self) -> Result<fs::File> {
        fs::create_dir_all(&self.dir)?;
        let file = self.window_file()?;
        // Compartilhada: pode haver mais de uma janela.
        file.lock_shared()?;
        Ok(file)
    }

    pub(crate) fn has_window(&self) -> bool {
        // Na dúvida, há: encerrar à toa seria pior que esperar a próxima checagem.
        self.window_file().map_or_else(
            |error| error.kind() != io::ErrorKind::NotFound,
            |file| file.try_lock().is_err(),
        )
    }

    fn window_file(&self) -> io::Result<fs::File> {
        let mut options = fs::File::options();
        options.read(true).write(true).create(true).truncate(false);
        options.open(self.dir.join("janela"))
    }

    /// Os clientes só podem usar o app com a janela aberta e o botão ligado.
    pub(crate) fn is_available(&self) -> bool {
        self.is_on() && self.has_window()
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
            live: Some(Live {
                project: "2026-12-27 10h00m00".into(),
                kind: Kind::Recording,
                text: "Olá.".into(),
                partial: "tudo".into(),
                levels: vec![0.5],
                seconds: 3,
                done: 0.0,
            }),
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

        assert!(!link.has_window() && !link.is_available());
        let window = link.hold_window().unwrap();
        let other = link.hold_window().unwrap();
        assert!(link.is_available());
        drop(window);
        assert!(link.has_window());
        drop(other);
        assert!(!link.has_window());

        link.set_on(false).unwrap();
        assert!(!link.is_on());
    }
}
