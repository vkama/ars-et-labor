//! Só o áudio de um vídeo do YouTube, sem baixar a imagem.
//!
//! Quem baixa é o yt-dlp, que precisa do Deno para o YouTube. Os dois são baixados no primeiro
//! uso e ficam na pasta de dados do app; nada é instalado no sistema.

use crate::models::{download, lock};
use anyhow::{Context, Result, anyhow, bail};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{RecvTimeoutError, channel},
    thread,
    time::Duration,
};

/// O YouTube muda sempre, e só a versão mais nova do yt-dlp acompanha. Por isso ela não é fixa:
/// a soma vem publicada junto.
const YT_DLP: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const DENO: &str =
    "https://github.com/denoland/deno/releases/download/v2.9.10/deno-x86_64-pc-windows-msvc.zip";
const DENO_SHA256: &str = "a450f28de01bcad49005eb4a1963883e871c19a0a1f642292882e5d079f3482d";
/// Idade a partir da qual uma falha pode ser culpa de um yt-dlp antigo.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);

/// Um vídeo do YouTube, pelo identificador de 11 caracteres.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video(String);

impl Video {
    /// Reconhece os endereços de vídeo do YouTube. Canais e playlists não servem.
    pub fn parse(link: &str) -> Option<Self> {
        let link = link.trim();
        let link = link
            .strip_prefix("https://")
            .or_else(|| link.strip_prefix("http://"))
            .unwrap_or(link);
        let (host, rest) = link.split_once('/')?;
        let host = host.to_ascii_lowercase();
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let id = match host.as_str() {
            "youtu.be" => path,
            "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => {
                match path.trim_end_matches('/').split_once('/') {
                    Some(("shorts" | "live" | "embed", id)) => id,
                    None if path.trim_end_matches('/') == "watch" => {
                        query.split('&').find_map(|pair| pair.strip_prefix("v="))?
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        let id = id.split(['/', '#']).next()?;
        let valid = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        (id.len() == 11 && id.bytes().all(valid)).then(|| Self(id.to_owned()))
    }

    fn url(&self) -> String {
        format!("https://www.youtube.com/watch?v={}", self.0)
    }
}

/// Baixa o áudio para `dir` e devolve o arquivo, ou `None` se `cancelled` passar a valer.
/// `progress` recebe a fração de cada download, de 0 a 1.
pub fn fetch(
    video: &Video,
    dir: &Path,
    progress: impl Fn(f32),
    cancelled: impl Fn() -> bool,
) -> Result<Option<PathBuf>> {
    let tools = Tools::ensure(&progress)?;
    if cancelled() {
        return Ok(None);
    }
    match tools.run(video, dir, &progress, &cancelled) {
        Err(_) if !cancelled() && tools.is_stale() => {
            tools.update(&progress)?;
            tools.run(video, dir, &progress, &cancelled)
        }
        result => result,
    }
    .context("não foi possível baixar o áudio do YouTube")
}

struct Tools {
    dir: PathBuf,
    yt_dlp: PathBuf,
    deno: PathBuf,
}

impl Tools {
    fn ensure(progress: &impl Fn(f32)) -> Result<Self> {
        if !cfg!(all(windows, target_arch = "x86_64")) {
            bail!("importar do YouTube, por enquanto, só funciona no Windows de 64 bits");
        }
        let dir = dirs::data_local_dir()
            .context("pasta de dados do usuário não encontrada")?
            .join("ars-et-labor")
            .join("youtube");
        fs::create_dir_all(&dir)?;
        let tools = Self {
            yt_dlp: dir.join("yt-dlp.exe"),
            deno: dir.join("deno.exe"),
            dir,
        };
        if !tools.deno.exists() {
            let _lock = lock(&tools.dir)?;
            if !tools.deno.exists() {
                let zip = tools.dir.join("deno.zip.part");
                download(DENO, DENO_SHA256, &zip, progress)?;
                let part = tools.dir.join("deno.exe.part");
                zip::ZipArchive::new(fs::File::open(&zip)?)
                    .and_then(|mut archive| {
                        let mut from = archive.by_name("deno.exe")?;
                        Ok(std::io::copy(&mut from, &mut fs::File::create(&part)?)?)
                    })
                    .context("não foi possível descompactar o Deno")?;
                fs::rename(part, &tools.deno)?;
                fs::remove_file(zip)?;
            }
        }
        if !tools.yt_dlp.exists() {
            tools.update(progress)?;
        }
        Ok(tools)
    }

    fn is_stale(&self) -> bool {
        let modified = fs::metadata(&self.yt_dlp).and_then(|m| m.modified());
        modified.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > STALE))
    }

    /// Troca o yt-dlp pela versão mais nova.
    fn update(&self, progress: &impl Fn(f32)) -> Result<()> {
        let _lock = lock(&self.dir)?;
        // Outro processo pode ter acabado de fazer isto.
        if self.yt_dlp.exists() && !self.is_stale() {
            return Ok(());
        }
        let sums = ureq::get(format!("{YT_DLP}/SHA2-256SUMS"))
            .call()
            .context("não foi possível baixar o yt-dlp (confira a internet)")?
            .into_body()
            .read_to_string()?;
        let sum = sha256_of(&sums, "yt-dlp.exe").context("o yt-dlp veio sem a soma publicada")?;
        let part = self.dir.join("yt-dlp.exe.part");
        download(&format!("{YT_DLP}/yt-dlp.exe"), sum, &part, progress)?;
        fs::rename(part, &self.yt_dlp).context("o yt-dlp está em uso; tente de novo")
    }

    fn run(
        &self,
        video: &Video,
        dir: &Path,
        progress: &impl Fn(f32),
        cancelled: &impl Fn() -> bool,
    ) -> Result<Option<PathBuf>> {
        let mut command = Command::new(&self.yt_dlp);
        command
            .args(["--ignore-config", "--no-playlist", "--encoding", "utf-8"])
            .args(["--quiet", "--no-warnings", "--no-simulate", "--newline"])
            // Um vídeo ao vivo não tem fim.
            .args(["--match-filters", "!is_live"])
            // "ba" só casa com faixas sem imagem: sem nenhuma, falha em vez de baixar o vídeo.
            // O app lê M4A e WebM como vêm, então não é preciso consertar nem converter.
            .args(["--format", "ba[ext=m4a]/ba", "--fixup", "never"])
            .args(["--progress", "--progress-template"])
            .arg("download:%(progress.downloaded_bytes)s/%(progress.total_bytes,progress.total_bytes_estimate)s")
            .args(["--print", "after_move:arquivo %(filepath)s"])
            .args(["--output", "audio.%(ext)s", "--paths"])
            .arg(dir)
            .arg("--js-runtimes")
            .arg(format!("deno:{}", self.deno.display()))
            .args(["--", &video.url()])
            .current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut command);
        let mut child = command.spawn().context("o yt-dlp não abriu")?;

        let mut stderr = child.stderr.take().context("sem saída de erro")?;
        let errors = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let stdout = BufReader::new(child.stdout.take().context("sem saída")?);
        let (tx, lines) = channel();
        thread::spawn(move || {
            for line in stdout.split(b'\n').map_while(Result::ok) {
                if tx
                    .send(String::from_utf8_lossy(&line).trim().to_owned())
                    .is_err()
                {
                    break;
                }
            }
        });

        let mut file = None;
        loop {
            if cancelled() {
                kill(&mut child);
                return Ok(None);
            }
            match lines.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => match line.strip_prefix("arquivo ") {
                    Some(path) => file = Some(PathBuf::from(path)),
                    None => {
                        if let Some(done) = fraction(&line) {
                            progress(done);
                        }
                    }
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        let status = child.wait()?;
        let errors = errors.join().unwrap_or_default();
        if !status.success() {
            return Err(explain(&errors));
        }
        let file = file.context("o vídeo está ao vivo; tente quando a transmissão terminar")?;
        Ok(Some(file))
    }
}

/// A soma de `name` numa lista de "soma  nome".
fn sha256_of<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim() == name)
        .map(|(sum, _)| sum)
}

/// "512/2048" → 0,25.
fn fraction(line: &str) -> Option<f32> {
    let (done, total) = line.split_once('/')?;
    let (done, total): (f32, f32) = (done.parse().ok()?, total.parse().ok()?);
    (total > 0.0).then(|| (done / total).min(1.0))
}

/// Os casos comuns em português; o resto, como o yt-dlp disse.
fn explain(errors: &str) -> anyhow::Error {
    let error = errors
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("ERROR: "))
        .unwrap_or("o yt-dlp falhou sem dizer por quê");
    let known = [
        ("Private video", "o vídeo é privado"),
        ("confirm your age", "o vídeo tem restrição de idade"),
        ("not a bot", "o YouTube recusou o pedido; tente mais tarde"),
        ("unavailable", "o vídeo não está disponível"),
        ("Failed to resolve", "confira a internet"),
    ];
    match known.iter().find(|(hint, _)| error.contains(hint)) {
        Some((_, message)) => anyhow!("{message}"),
        None => anyhow!("{error}"),
    }
}

fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = command;
}

/// O yt-dlp.exe abre outro processo, que é quem baixa: encerrar só o primeiro não basta.
fn kill(child: &mut Child) {
    let mut taskkill = Command::new("taskkill");
    taskkill
        .args(["/T", "/F", "/PID", &child.id().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    hide_window(&mut taskkill);
    let _ = taskkill.status();
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_video_links_are_recognized() {
        let video = Some(Video("AUk90dyOtjs".into()));
        for link in [
            "https://www.youtube.com/watch?v=AUk90dyOtjs",
            " http://youtube.com/watch?app=desktop&v=AUk90dyOtjs&t=10s ",
            "https://m.youtube.com/watch?v=AUk90dyOtjs#t=3",
            "https://music.youtube.com/watch?v=AUk90dyOtjs&list=RD1",
            "youtu.be/AUk90dyOtjs?si=abc",
            "https://www.youtube.com/shorts/AUk90dyOtjs",
            "https://YouTube.com/live/AUk90dyOtjs?feature=share",
        ] {
            assert_eq!(Video::parse(link), video, "{link}");
        }
        for link in [
            "",
            "AUk90dyOtjs",
            "https://www.youtube.com/@canal",
            "https://www.youtube.com/playlist?list=PL123",
            "https://www.youtube.com/watch?v=curto",
            "https://www.youtube.com/watch?v=AUk90dyOt&s",
            "https://youtube.com.exemplo.com/watch?v=AUk90dyOtjs",
            "https://exemplo.com/?u=https://youtu.be/AUk90dyOtjs",
        ] {
            assert_eq!(Video::parse(link), None, "{link}");
        }
    }

    #[test]
    fn reads_what_yt_dlp_says() {
        assert_eq!(fraction("512/2048"), Some(0.25));
        assert_eq!(fraction("512/NA"), None);
        let sums = "aa  yt-dlp\nbb  yt-dlp.exe\ncc  yt-dlp_x86.exe\n";
        assert_eq!(sha256_of(sums, "yt-dlp.exe"), Some("bb"));
        let error = |text| explain(text).to_string();
        let gone = "WARNING: x\nERROR: [youtube] AAAAAAAAAAA: This video is unavailable\n";
        assert_eq!(error(gone), "o vídeo não está disponível");
        assert_eq!(error("ERROR: algo novo"), "algo novo");
    }

    /// Usa a internet: `cargo test -p ars-core youtube -- --ignored`.
    #[test]
    #[ignore = "usa a internet"]
    fn downloads_only_the_audio() {
        let dir = tempfile::tempdir().unwrap();
        let video = Video::parse("https://youtu.be/AUk90dyOtjs").unwrap();
        let file = fetch(&video, dir.path(), |_| {}, || false)
            .unwrap()
            .unwrap();
        let mut samples = 0;
        crate::media::read(&file, |block| {
            samples += block.len();
            true
        })
        .unwrap();
        let seconds = samples as f32 / crate::media::RATE as f32;
        assert!((121.0..123.0).contains(&seconds), "{seconds}");

        let gone = Video::parse("https://youtu.be/AAAAAAAAAAA").unwrap();
        assert!(fetch(&gone, dir.path(), |_| {}, || false).is_err());

        let started = std::time::Instant::now();
        let late = || started.elapsed() > Duration::from_millis(700);
        assert_eq!(fetch(&video, dir.path(), |_| {}, late).unwrap(), None);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
