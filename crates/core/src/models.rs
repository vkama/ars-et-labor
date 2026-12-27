//! Modelos de fala: baixados uma vez, conferidos por hash e guardados fora dos projetos.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
};

const BASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
const ASR: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
const ASR_SHA256: &str = "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d";
const REVIEWER: &str = "sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01";
const REVIEWER_SHA256: &str = "bd582588d50685a795dcd2807ab77e11361b8312d96c53884682def45ab4206d";
const SPEAKER: &str = "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
const SPEAKER_SHA256: &str = "53cab20ba8f2eb2f6e2d89ecc18e88ef3222169b61b4419cbc13666744a4574b";
const TURNS: &str = "sherpa-onnx-pyannote-segmentation-3-0";
const TURNS_SHA256: &str = "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488";
const VAD: &str = "silero_vad.onnx";
const VAD_SHA256: &str = "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6";

pub struct ModelPaths {
    pub asr: PathBuf,
    pub vad: PathBuf,
    pub speaker: PathBuf,
    /// Detecta quando uma voz começa e termina.
    pub turns: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    /// Fração baixada, de 0 a 1.
    Downloading(f32),
    Unpacking,
}

pub fn default_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("ARS_ET_LABOR_MODELS") {
        return Ok(dir.into());
    }
    Ok(dirs::data_local_dir()
        .context("pasta de dados do usuário não encontrada")?
        .join("ars-et-labor")
        .join("models"))
}

/// Garante o que é preciso para transcrever ao vivo, baixando o que faltar.
pub fn ensure(dir: &Path, progress: impl Fn(Progress)) -> Result<ModelPaths> {
    fs::create_dir_all(dir)?;
    let vad = ensure_file(dir, "asr-models", VAD, VAD_SHA256)?;
    // "recongition" está escrito assim no endereço original.
    let speaker = ensure_file(dir, "speaker-recongition-models", SPEAKER, SPEAKER_SHA256)?;
    let release = "speaker-segmentation-models";
    let turns = ensure_archive(dir, release, TURNS, TURNS_SHA256, |_| {})?.join("model.onnx");
    let asr = ensure_archive(dir, "asr-models", ASR, ASR_SHA256, progress)?;
    Ok(ModelPaths {
        asr,
        vad,
        speaker,
        turns,
    })
}

/// Garante o modelo de revisão (cerca de 1,7 GB) e devolve a pasta dele.
pub fn ensure_reviewer(dir: &Path, progress: impl Fn(Progress)) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    ensure_archive(dir, "asr-models", REVIEWER, REVIEWER_SHA256, progress)
}

/// Impede que o app e o servidor MCP baixem a mesma coisa ao mesmo tempo, um sobre o outro.
/// Vale até o arquivo devolvido ser descartado.
pub(crate) fn lock(dir: &Path) -> Result<File> {
    let file = File::create(dir.join("download.lock"))?;
    file.lock()?;
    Ok(file)
}

fn ensure_file(dir: &Path, release: &str, name: &str, sha256: &str) -> Result<PathBuf> {
    let target = dir.join(name);
    if target.exists() {
        return Ok(target);
    }
    let _lock = lock(dir)?;
    if !target.exists() {
        let part = dir.join(format!("{name}.part"));
        download(&format!("{BASE}/{release}/{name}"), sha256, &part, |_| {})?;
        fs::rename(part, &target)?;
    }
    Ok(target)
}

fn ensure_archive(
    dir: &Path,
    release: &str,
    name: &str,
    sha256: &str,
    progress: impl Fn(Progress),
) -> Result<PathBuf> {
    let target = dir.join(name);
    if target.exists() {
        return Ok(target);
    }
    let _lock = lock(dir)?;
    if !target.exists() {
        let part = dir.join(format!("{name}.part"));
        let url = format!("{BASE}/{release}/{name}.tar.bz2");
        download(&url, sha256, &part, |f| progress(Progress::Downloading(f)))?;
        progress(Progress::Unpacking);
        // Descompacta ao lado e só então renomeia: a pasta final nunca fica pela metade.
        let unpacked = dir.join(format!("{name}.unpacking"));
        if unpacked.exists() {
            fs::remove_dir_all(&unpacked)?;
        }
        let file = BufReader::new(File::open(&part)?);
        tar::Archive::new(bzip2::read::BzDecoder::new(file)).unpack(&unpacked)?;
        fs::rename(unpacked.join(name), &target)?;
        fs::remove_dir_all(unpacked)?;
        fs::remove_file(part)?;
    }
    Ok(target)
}

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A soma de um arquivo já no disco.
pub(crate) fn sha256_of(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hex(hash))
}

pub(crate) fn download(url: &str, sha256: &str, to: &Path, progress: impl Fn(f32)) -> Result<()> {
    let name = url.rsplit('/').next().unwrap_or(url);
    let response = ureq::get(url)
        .call()
        .with_context(|| format!("não foi possível baixar {name} (confira a internet)"))?;
    let total = response.body().content_length().unwrap_or(0).max(1);
    let mut body = response.into_body().into_reader();
    let mut file = File::create(to)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 18];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = body
            .read(&mut buffer)
            .context("o download foi interrompido")?;
        if n == 0 {
            break;
        }
        file.write_all(&buffer[..n])?;
        hash.update(&buffer[..n]);
        done += n as u64;
        if done - reported > total / 200 {
            reported = done;
            progress((done as f32 / total as f32).min(1.0));
        }
    }
    file.flush()?;
    if hex(hash) != sha256 {
        bail!("o arquivo {name} chegou diferente do esperado; tente de novo");
    }
    Ok(())
}
