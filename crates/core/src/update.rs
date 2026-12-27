//! Versões novas do app, publicadas no GitHub, e o que mudou em cada uma.
//!
//! A busca é anônima: um pedido à API pública, sem dizer quem pergunta. O instalador só é usado
//! se a soma SHA-256 bater com a que o GitHub calculou ao recebê-lo.

use crate::{models, settings::data_dir};
use anyhow::{Context, Result, bail};
pub use semver::Version;
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const LATEST: &str = "https://api.github.com/repos/vkama/ars-et-labor/releases/latest";
const DOWNLOADS: &str = "https://github.com/vkama/ars-et-labor/releases/download/";
/// Página das versões, para quem prefere instalar por conta própria.
pub const PAGE: &str = "https://github.com/vkama/ars-et-labor/releases";
/// Argumento com que o instalador reabre o app quando não consegue atualizá-lo.
pub const FAILED: &str = "atualizacao-falhou";

const CHANGELOG: &str = include_str!("../../../CHANGELOG.md");
/// A última versão que ainda não guardava qual foi vista.
const FIRST: Version = Version::new(0, 1, 0);

/// A versão deste executável.
pub fn current() -> Version {
    parse_version(env!("CARGO_PKG_VERSION")).expect("a versão do Cargo.toml é válida")
}

fn parse_version(text: &str) -> Option<Version> {
    Version::parse(text.strip_prefix('v').unwrap_or(text)).ok()
}

// --- Buscar e instalar ----------------------------------------------------------------------

/// Uma versão mais nova que a atual, pronta para baixar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    url: String,
    sha256: String,
}

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

/// A versão publicada, se for mais nova que esta.
pub fn check() -> Result<Option<Release>> {
    let json = ureq::get(LATEST)
        .header("Accept", "application/vnd.github+json")
        .config()
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .call()
        .context("não foi possível procurar atualizações (confira a internet)")?
        .into_body()
        .read_to_string()?;
    newer(&json, &current())
}

fn newer(json: &str, current: &Version) -> Result<Option<Release>> {
    let published: Published =
        serde_json::from_str(json).context("o GitHub respondeu algo inesperado")?;
    let version = parse_version(&published.tag_name)
        .with_context(|| format!("versão desconhecida: {}", published.tag_name))?;
    if version <= *current {
        return Ok(None);
    }
    let name = installer_name(&version);
    let asset = published.assets.into_iter().find(|a| a.name == name);
    let asset = asset.with_context(|| format!("a versão {version} veio sem instalador"))?;
    let digest = asset.digest.unwrap_or_default();
    let sha256 = digest.strip_prefix("sha256:").unwrap_or_default();
    if sha256.len() != 64 || !asset.browser_download_url.starts_with(DOWNLOADS) {
        bail!("não dá para conferir o instalador da versão {version}");
    }
    Ok(Some(Release {
        version,
        url: asset.browser_download_url,
        sha256: sha256.to_ascii_lowercase(),
    }))
}

/// O mesmo nome que `installer/build.ps1` dá ao arquivo.
fn installer_name(version: &Version) -> String {
    format!("ars-et-labor-{version}-windows-x64.exe")
}

fn downloads_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("atualizacoes"))
}

impl Release {
    /// Baixa e confere o instalador. `progress` recebe a fração já baixada, de 0 a 1.
    pub fn download(&self, progress: impl Fn(f32)) -> Result<PathBuf> {
        let dir = downloads_dir()?;
        fs::create_dir_all(&dir)?;
        let _lock = models::lock(&dir)?;
        let target = dir.join(installer_name(&self.version));
        // Já baixado numa outra vez em que o app esteve aberto.
        if models::sha256_of(&target).is_ok_and(|sum| sum == self.sha256) {
            return Ok(target);
        }
        let part = target.with_extension("part");
        models::download(&self.url, &self.sha256, &part, progress)?;
        fs::rename(part, &target)?;
        Ok(target)
    }
}

/// Apaga instaladores que já cumpriram o seu papel.
pub fn clean_up() {
    if let Ok(dir) = downloads_dir() {
        clean_up_in(&dir, &current());
    }
}

fn clean_up_in(dir: &Path, current: &Version) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let version = name
            .strip_prefix("ars-et-labor-")
            .and_then(|rest| rest.split_once("-windows-x64."))
            .and_then(|(version, _)| parse_version(version));
        if version.is_some_and(|version| version <= *current) {
            // Se ainda estiver em uso, fica para a próxima vez.
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// A pasta desta cópia, se foi o instalador que a pôs lá. Um executável compilado à mão ou
/// copiado não se atualiza sozinho.
fn installed_dir() -> Option<PathBuf> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return None;
    }
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    dir.join("unins000.exe").exists().then_some(dir)
}

pub fn can_install() -> bool {
    installed_dir().is_some()
}

/// Abre o instalador, que espera o app fechar, troca os arquivos e o abre de novo. Quem chama
/// deve encerrar o app logo depois.
pub fn install(installer: &Path) -> Result<()> {
    let dir = installed_dir().context("esta cópia do app não foi instalada pelo instalador")?;
    let mut target = std::ffi::OsString::from("/DIR=");
    target.push(dir);
    let mut log = std::ffi::OsString::from("/LOG=");
    log.push(installer.with_file_name("instalacao.log"));
    Command::new(installer)
        .args(["/SILENT", "/NORESTART", "/NOCANCEL", "/atualizar=1"])
        .args([target, log])
        .spawn()
        .context("o instalador da versão nova não abriu")?;
    Ok(())
}

// --- Novidades ------------------------------------------------------------------------------

/// O que mudou numa versão, em Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notes {
    pub version: Version,
    /// Versão e data, como "0.1.0 (27/12/2026)".
    pub title: &'static str,
    pub text: &'static str,
}

/// Todas as versões até esta, da mais nova para a mais antiga.
pub fn all_notes() -> Vec<Notes> {
    parse_notes(CHANGELOG)
}

fn parse_notes(changelog: &'static str) -> Vec<Notes> {
    let sections = changelog.split("\n## ").skip(1);
    sections
        .filter_map(|section| {
            let (title, text) = section.split_once('\n')?;
            Some(Notes {
                version: parse_version(title.split_whitespace().next()?)?,
                title: title.trim(),
                text: text.trim(),
            })
        })
        .collect()
}

/// O que mudou desde a última vez que o app abriu neste computador; vazio se ele não foi
/// atualizado. Só devolve cada novidade uma vez. `is_new` diz se é a primeira vez que a pessoa
/// usa o app: para ela, nada mudou.
pub fn unseen_notes(is_new: bool) -> Vec<Notes> {
    data_dir().map_or(Vec::new(), |dir| {
        unseen_in(&dir.join("versao.txt"), is_new, &current(), all_notes())
    })
}

fn unseen_in(file: &Path, is_new: bool, current: &Version, notes: Vec<Notes>) -> Vec<Notes> {
    let seen = fs::read_to_string(file)
        .ok()
        .and_then(|text| parse_version(text.trim()));
    if seen.as_ref() != Some(current)
        && crate::write_atomic(file, current.to_string().as_bytes()).is_err()
    {
        return Vec::new(); // sem ter como lembrar, apareceria toda vez
    }
    let seen = match seen {
        Some(seen) => seen,
        None if is_new => return Vec::new(),
        None => FIRST,
    };
    notes
        .into_iter()
        .filter(|n| n.version > seen && n.version <= *current)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        parse_version(text).unwrap()
    }

    fn published(tag: &str, name: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","body":"x","assets":[
                {{"name":"outro.zip","browser_download_url":"x","digest":null}},
                {{"name":"{name}","browser_download_url":"{url}","digest":{digest}}}]}}"#
        )
    }

    #[test]
    fn only_a_newer_and_verifiable_release_counts() {
        let name = "ars-et-labor-0.10.0-windows-x64.exe";
        let url = format!("{DOWNLOADS}v0.10.0/{name}");
        let digest = format!(r#""sha256:{}""#, "AB".repeat(32));
        let good = published("v0.10.0", name, &url, &digest);

        // 0.10 vem depois de 0.9: não é ordem alfabética.
        let release = newer(&good, &v("0.9.0")).unwrap().unwrap();
        assert_eq!(release.version, v("0.10.0"));
        assert_eq!(release.sha256, "ab".repeat(32));
        assert_eq!(newer(&good, &v("0.10.0")).unwrap(), None);
        assert_eq!(newer(&good, &v("1.0.0")).unwrap(), None);

        let old = v("0.9.0");
        let elsewhere = published("v0.10.0", name, "https://exemplo.com/a.exe", &digest);
        assert!(newer(&elsewhere, &old).is_err());
        assert!(newer(&published("v0.10.0", name, &url, "null"), &old).is_err());
        assert!(newer(&published("v0.10.0", "a.exe", &url, &digest), &old).is_err());
        assert!(newer(&published("ontem", name, &url, &digest), &old).is_err());
        assert!(newer("<html>", &old).is_err());
    }

    #[test]
    fn used_installers_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name);
        let old = path("ars-et-labor-0.2.0-windows-x64.exe");
        let part = path("ars-et-labor-0.1.0-windows-x64.part");
        let next = path("ars-et-labor-0.3.0-windows-x64.exe");
        let log = path("instalacao.log");
        for file in [&old, &part, &next, &log] {
            fs::write(file, "").unwrap();
        }
        clean_up_in(dir.path(), &v("0.2.0"));
        assert!(!old.exists() && !part.exists());
        assert!(next.exists() && log.exists());
    }

    #[test]
    fn the_changelog_covers_this_version() {
        let notes = all_notes();
        assert_eq!(notes[0].version, current());
        assert!(notes.iter().all(|n| !n.text.is_empty()));
        assert!(notes.is_sorted_by(|a, b| a.version > b.version));
        // Uma seção que não foi entendida sumiria sem aviso.
        assert_eq!(notes.len(), CHANGELOG.matches("\n## ").count());
    }

    #[test]
    fn news_appear_once_and_include_skipped_versions() {
        const TEXT: &str = "# Novidades\n\nx\n\n## 0.3.0 (c)\n\n- três\n\n## 0.2.0 (b)\n\n- dois\n- mais\n\n## 0.1.0 (a)\n\n- um\n";
        let dir = tempfile::tempdir().unwrap();
        let see = |file: &str, is_new, current| -> Vec<&str> {
            let notes = parse_notes(TEXT);
            let unseen = unseen_in(&dir.path().join(file), is_new, &v(current), notes);
            unseen.into_iter().map(|n| n.title).collect()
        };
        // Quem vem da 0.1.0, que não guardava a versão.
        assert_eq!(see("a", false, "0.3.0"), ["0.3.0 (c)", "0.2.0 (b)"]);
        assert!(see("a", false, "0.3.0").is_empty());
        // Quem acabou de instalar só vê o que vier depois.
        assert!(see("b", true, "0.2.0").is_empty());
        assert_eq!(see("b", false, "0.3.0"), ["0.3.0 (c)"]);
        // Voltar uma versão não mostra nada.
        assert!(see("b", false, "0.2.0").is_empty());
        assert_eq!(parse_notes(TEXT)[1].text, "- dois\n- mais");
    }

    /// Usa a internet: `cargo test -p ars-core update -- --ignored`.
    #[test]
    #[ignore = "usa a internet"]
    fn finds_and_downloads_the_published_release() {
        assert!(check().is_ok());
        let json = ureq::get(LATEST).call().unwrap().into_body();
        let json = json.into_reader();
        let json = std::io::read_to_string(json).unwrap();
        let release = newer(&json, &v("0.0.1")).unwrap().unwrap();
        let file = tempfile::tempdir().unwrap();
        let file = file.path().join("instalador.exe");
        models::download(&release.url, &release.sha256, &file, |_| {}).unwrap();
        assert_eq!(models::sha256_of(&file).unwrap(), release.sha256);
    }
}
