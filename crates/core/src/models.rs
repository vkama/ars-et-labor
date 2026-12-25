//! Modelos de fala: baixados uma vez, conferidos por hash e guardados fora dos projetos.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Path, PathBuf},
};

const BASE: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models";
const ASR: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
const ASR_SHA256: &str = "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d";
const VAD: &str = "silero_vad.onnx";
const VAD_SHA256: &str = "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6";

pub struct ModelPaths {
    pub asr: PathBuf,
    pub vad: PathBuf,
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

/// Garante que os modelos estão em `dir`, baixando o que faltar.
pub fn ensure(dir: &Path, progress: impl Fn(Progress)) -> Result<ModelPaths> {
    let paths = ModelPaths {
        asr: dir.join(ASR),
        vad: dir.join(VAD),
    };
    fs::create_dir_all(dir)?;
    if !paths.vad.exists() {
        let part = dir.join("vad.part");
        download(VAD, VAD_SHA256, &part, |_| {})?;
        fs::rename(part, &paths.vad)?;
    }
    if !paths.asr.exists() {
        let part = dir.join("asr.part");
        download(&format!("{ASR}.tar.bz2"), ASR_SHA256, &part, |f| {
            progress(Progress::Downloading(f))
        })?;
        progress(Progress::Unpacking);
        // Descompacta ao lado e só então renomeia: a pasta final nunca fica pela metade.
        let unpacked = dir.join("asr.unpacking");
        if unpacked.exists() {
            fs::remove_dir_all(&unpacked)?;
        }
        let file = BufReader::new(File::open(&part)?);
        tar::Archive::new(bzip2::read::BzDecoder::new(file)).unpack(&unpacked)?;
        fs::rename(unpacked.join(ASR), &paths.asr)?;
        fs::remove_dir_all(unpacked)?;
        fs::remove_file(part)?;
    }
    Ok(paths)
}

fn download(name: &str, sha256: &str, to: &Path, progress: impl Fn(f32)) -> Result<()> {
    let response = ureq::get(format!("{BASE}/{name}"))
        .call()
        .context("não foi possível baixar o modelo de fala (confira a internet)")?;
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
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual != sha256 {
        bail!("o arquivo {name} chegou diferente do esperado; tente de novo");
    }
    Ok(())
}
