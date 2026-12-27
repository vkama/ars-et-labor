//! Vozes conhecidas, entre um projeto e outro.
//!
//! Cada gravação deixa uma *aparição* por pessoa: a impressão vocal, um trecho curto para ouvir
//! e a marcação que ela recebeu no texto. Aparições parecidas formam uma *voz*, que a pessoa pode
//! nomear. O app só sugere: um texto nunca muda sem alguém confirmar.
//!
//! Uma impressão vocal identifica alguém, então tudo fica só neste computador, fora da pasta dos
//! projetos, e pode ser apagado.

use crate::{
    draft::Draft,
    people::Segment,
    settings::{Settings, data_dir},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

const RATE: usize = crate::speech::RATE as usize;
/// Quem falou menos que isso não descreve bem a própria voz.
const MIN_SECONDS: f32 = 3.0;
/// Trecho guardado para ouvir.
pub const SAMPLE_SECONDS: usize = 8;

/// Quanto duas vozes precisam se parecer para o app dizer que são da mesma pessoa.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recognition {
    Cautious,
    #[default]
    Balanced,
    Bold,
}

impl Recognition {
    pub const ALL: [Recognition; 3] = [
        Recognition::Cautious,
        Recognition::Balanced,
        Recognition::Bold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Recognition::Cautious => "Cauteloso",
            Recognition::Balanced => "Equilibrado",
            Recognition::Bold => "Ousado",
        }
    }

    /// Semelhança média mínima, de −1 a 1. Sempre mais exigente que ao separar uma conversa:
    /// aqui há muito mais gente para confundir.
    fn threshold(self) -> f32 {
        match self {
            Recognition::Cautious => 0.6,
            Recognition::Balanced => 0.5,
            Recognition::Bold => 0.4,
        }
    }
}

/// Uma pessoa ouvida numa gravação.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// Como aparece no texto, como "Pessoa 1". `None` se o texto não separa as falas.
    pub label: Option<String>,
    /// Vetor unitário.
    pub embedding: Vec<f32>,
    /// Quanto falou.
    pub seconds: f32,
    /// Um trecho dela, a 16 kHz.
    pub sample: Vec<f32>,
}

/// Resume os trechos de cada pessoa. `sample` devolve o áudio de um trecho.
pub fn gather(
    segments: &[Segment],
    people: &[usize],
    sample: impl Fn(usize) -> Vec<f32>,
) -> Vec<Heard> {
    let count = people.iter().max().map_or(0, |last| last + 1);
    (0..count)
        .map(|person| {
            let own = || (0..segments.len()).filter(|&i| people[i] == person);
            let mut sum: Vec<f32> = Vec::new();
            for i in own() {
                let Some(voice) = &segments[i].voice else {
                    continue;
                };
                sum.resize(voice.len(), 0.0);
                let weighted = sum.iter_mut().zip(voice);
                weighted.for_each(|(s, v)| *s += v * segments[i].seconds);
            }
            let norm = sum.iter().map(|x| x * x).sum::<f32>().sqrt();
            sum.iter_mut().for_each(|x| *x /= norm.max(f32::EPSILON));
            let longest =
                own().max_by(|&a, &b| segments[a].seconds.total_cmp(&segments[b].seconds));
            let mut sample = longest.map(&sample).unwrap_or_default();
            sample.truncate(SAMPLE_SECONDS * RATE);
            Heard {
                label: None,
                embedding: sum,
                seconds: own().map(|i| segments[i].seconds).sum(),
                sample,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Appearance {
    pub id: u32,
    /// Id do projeto.
    pub project: String,
    pub label: Option<String>,
    pub seconds: f32,
    embedding: Vec<f32>,
    /// A pessoa já decidiu manter a marcação deste texto.
    #[serde(default)]
    settled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub id: u32,
    pub name: Option<String>,
    pub appearances: Vec<Appearance>,
}

impl Appearance {
    /// Vale perguntar de quem é a voz `voice`, desta aparição: ela não tem nome, tem falas
    /// separadas no texto ou já apareceu em outro projeto, e a pessoa não dispensou a pergunta.
    pub fn is_unknown(&self, voice: &Voice) -> bool {
        voice.name.is_none() && !self.settled && (self.label.is_some() || voice.is_recurring())
    }
}

impl Voice {
    /// Quanto a voz se parece com a de uma aparição, de −1 a 1.
    pub fn resembles(&self, appearance: &Appearance) -> f32 {
        self.likeness(&appearance.embedding)
    }

    pub fn title(&self) -> String {
        let unnamed = || format!("Voz {}", self.id);
        self.name.clone().unwrap_or_else(unnamed)
    }

    /// Projetos em que aparece, sem repetir.
    pub fn projects(&self) -> BTreeSet<&str> {
        self.appearances.iter().map(|a| &*a.project).collect()
    }

    /// Sem nome e em mais de um projeto: vale a pena perguntar quem é.
    pub fn is_recurring(&self) -> bool {
        self.name.is_none() && self.projects().len() >= 2
    }

    /// Nome que a própria conversa revelou, se houver.
    pub fn suggested_name(&self) -> Option<&str> {
        let labels = self.appearances.iter().filter_map(|a| a.label.as_deref());
        labels.into_iter().find(|label| !is_number(label))
    }

    /// Aparições cujo texto ainda usa outra marcação.
    pub fn outdated(&self) -> impl Iterator<Item = &Appearance> {
        self.appearances.iter().filter(|a| {
            let label = a.label.as_ref();
            !a.settled && self.name.is_some() && label.is_some() && label != self.name.as_ref()
        })
    }

    fn likeness(&self, embedding: &[f32]) -> f32 {
        let all = self.appearances.iter();
        let same = |a: &Appearance| -> f32 {
            let pairs = a.embedding.iter().zip(embedding);
            pairs.map(|(x, y)| x * y).sum()
        };
        all.map(same).sum::<f32>() / self.appearances.len().max(1) as f32
    }
}

/// Verdadeiro para "Pessoa 1", a marcação de quem ainda não tem nome.
pub fn is_number(label: &str) -> bool {
    let number = label.strip_prefix("Pessoa ");
    number.is_some_and(|n| n.parse::<u32>().is_ok())
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    last_id: u32,
    voices: Vec<Voice>,
}

impl Data {
    fn next_id(&mut self) -> u32 {
        self.last_id += 1;
        self.last_id
    }

    fn voice(&mut self, id: u32) -> Result<&mut Voice> {
        let mut voices = self.voices.iter_mut();
        voices
            .find(|v| v.id == id)
            .context("esta voz não existe mais")
    }

    fn appearance(&mut self, id: u32) -> Result<&mut Appearance> {
        let mut all = self.voices.iter_mut().flat_map(|v| &mut v.appearances);
        all.find(|a| a.id == id)
            .context("esta aparição não existe mais")
    }

    /// Voz de cada pessoa de uma gravação. Duas pessoas da mesma conversa nunca são a mesma voz.
    fn matches(&self, heard: &[Heard], how: Recognition) -> Vec<Option<u32>> {
        let mut pairs: Vec<(f32, usize, u32)> = Vec::new();
        for (i, person) in heard.iter().enumerate() {
            for voice in &self.voices {
                pairs.push((voice.likeness(&person.embedding), i, voice.id));
            }
        }
        pairs.retain(|(score, ..)| *score >= how.threshold());
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut found = vec![None; heard.len()];
        for (_, i, id) in pairs {
            if found[i].is_none() && !found.contains(&Some(id)) {
                found[i] = Some(id);
            }
        }
        found
    }
}

/// As vozes guardadas em disco. O app e o servidor MCP podem mexer nelas ao mesmo tempo.
#[derive(Debug, Clone)]
pub struct Library {
    dir: PathBuf,
}

impl Library {
    pub fn open() -> Result<Self> {
        Ok(Self::at(data_dir()?.join("vozes")))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("vozes.json")
    }

    /// Muda sempre que as vozes mudam.
    pub fn stamp(&self) -> Option<SystemTime> {
        fs::metadata(self.file()).ok()?.modified().ok()
    }

    pub fn voices(&self) -> Result<Vec<Voice>> {
        Ok(self.load()?.voices)
    }

    /// Trecho de uma aparição, para ouvir.
    pub fn sample(&self, appearance: u32) -> PathBuf {
        self.dir.join(format!("{appearance}.wav"))
    }

    fn load(&self) -> Result<Data> {
        match fs::read(self.file()) {
            Ok(bytes) => serde_json::from_slice(&bytes).context("a lista de vozes está ilegível"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Data::default()),
            Err(error) => Err(error).context("não foi possível ler as vozes"),
        }
    }

    fn change<T>(&self, change: impl FnOnce(&mut Data) -> Result<T>) -> Result<T> {
        fs::create_dir_all(&self.dir)?;
        let lock = fs::File::create(self.dir.join("trava"))?;
        lock.lock()?;
        let mut data = self.load()?;
        let result = change(&mut data)?;
        data.voices.retain(|v| !v.appearances.is_empty());
        crate::write_atomic(&self.file(), &serde_json::to_vec(&data)?)?;
        Ok(result)
    }

    /// Guarda quem foi ouvido num projeto. Com `replace`, a gravação foi refeita, e as aparições
    /// anteriores dele saem.
    pub fn record(
        &self,
        project: &str,
        heard: &[Heard],
        replace: bool,
        how: Recognition,
    ) -> Result<()> {
        let usable = |h: &&Heard| h.seconds >= MIN_SECONDS && !h.embedding.is_empty();
        let heard: Vec<Heard> = heard.iter().filter(usable).cloned().collect();
        if heard.is_empty() && !replace {
            return Ok(());
        }
        let removed = self.change(|data| {
            // Compara antes de remover: refazer uma gravação não pode fazer a voz perder o nome.
            let found = data.matches(&heard, how);
            let mut removed = Vec::new();
            for voice in data.voices.iter_mut().filter(|_| replace) {
                voice.appearances.retain(|a| {
                    let keep = a.project != project;
                    if !keep {
                        removed.push(a.id);
                    }
                    keep
                });
            }
            for (person, voice) in heard.iter().zip(found) {
                let id = data.next_id();
                write_wav(&self.sample(id), &person.sample)?;
                let appearance = Appearance {
                    id,
                    project: project.to_owned(),
                    label: person.label.clone(),
                    seconds: person.seconds,
                    embedding: person.embedding.clone(),
                    settled: false,
                };
                match voice {
                    Some(voice) => data.voice(voice)?.appearances.push(appearance),
                    None => data.voices.push(Voice {
                        id,
                        name: None,
                        appearances: vec![appearance],
                    }),
                }
            }
            Ok(removed)
        })?;
        self.remove_samples(&removed);
        Ok(())
    }

    /// Dá nome a uma voz. Se já houver outra com esse nome, as duas viram uma só. Devolve a voz
    /// que ficou.
    pub fn name(&self, voice: u32, name: &str) -> Result<u32> {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() || name.contains(':') || is_number(&name) {
            bail!("escolha um nome sem dois-pontos e diferente de \"Pessoa 1\"");
        }
        self.change(|data| {
            data.voice(voice)?;
            let lower = name.to_lowercase();
            let same = |v: &&Voice| {
                let other = v.name.as_ref().map(|n| n.to_lowercase());
                v.id != voice && other.as_ref() == Some(&lower)
            };
            let Some(other) = data.voices.iter().find(same).map(|v| v.id) else {
                let voice = data.voice(voice)?;
                voice.name = Some(name);
                voice.appearances.iter_mut().for_each(|a| a.settled = false);
                return Ok(voice.id);
            };
            let mut moved = std::mem::take(&mut data.voice(voice)?.appearances);
            moved.iter_mut().for_each(|a| a.settled = false);
            data.voice(other)?.appearances.append(&mut moved);
            Ok(other)
        })
    }

    /// A aparição não era desta voz: vira uma voz própria, sem nome.
    pub fn separate(&self, appearance: u32) -> Result<()> {
        self.change(|data| {
            let mut alone = data.appearance(appearance)?.clone();
            for voice in &mut data.voices {
                voice.appearances.retain(|a| a.id != appearance);
            }
            alone.settled = false;
            let id = data.next_id();
            data.voices.push(Voice {
                id,
                name: None,
                appearances: vec![alone],
            });
            Ok(())
        })
    }

    /// A marcação no texto passou a ser `label`.
    pub fn relabel(&self, appearance: u32, label: &str) -> Result<()> {
        self.change(|data| {
            data.appearance(appearance)?.label = Some(label.to_owned());
            Ok(())
        })
    }

    /// Mantém o texto como está e não pergunta de novo.
    pub fn settle(&self, appearance: u32) -> Result<()> {
        self.change(|data| {
            data.appearance(appearance)?.settled = true;
            Ok(())
        })
    }

    /// Apaga a voz, os trechos e a impressão vocal.
    pub fn forget(&self, voice: u32) -> Result<()> {
        let removed = self.change(|data| {
            let gone = std::mem::take(&mut data.voice(voice)?.appearances);
            Ok(gone.iter().map(|a| a.id).collect::<Vec<_>>())
        })?;
        self.remove_samples(&removed);
        Ok(())
    }

    fn remove_samples(&self, appearances: &[u32]) {
        for &id in appearances {
            let _ = fs::remove_file(self.sample(id));
        }
    }
}

/// Guarda quem foi ouvido numa gravação que terminou bem, se a pessoa quiser que o app lembre.
/// `draft` diz como cada marcação ficou no texto do projeto.
pub fn remember(project: &str, mut heard: Vec<Heard>, draft: &Draft, replace: bool) -> Result<()> {
    let settings = Settings::load()?;
    if !settings.remember_voices {
        return Ok(());
    }
    for person in &mut heard {
        person.label = person.label.take().map(|label| draft.label(&label));
    }
    Library::open()?.record(project, &heard, replace, settings.recognition)
}

/// WAV mono de 16 bits a 16 kHz.
fn write_wav(path: &Path, samples: &[f32]) -> Result<()> {
    let size = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend((RATE as u32).to_le_bytes());
    wav.extend((RATE as u32 * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    let pcm = samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16);
    wav.extend(pcm.flat_map(i16::to_le_bytes));
    fs::write(path, wav).context("não foi possível guardar o trecho da voz")
}

#[cfg(test)]
mod tests {
    use super::*;

    const USUAL: Recognition = Recognition::Balanced;

    fn heard(label: &str, x: f32, y: f32) -> Heard {
        let norm = x.hypot(y);
        Heard {
            label: Some(label.into()),
            embedding: vec![x / norm, y / norm],
            seconds: 9.0,
            sample: vec![0.1; RATE],
        }
    }

    fn library() -> (tempfile::TempDir, Library) {
        let root = tempfile::tempdir().unwrap();
        let library = Library::at(root.path().join("vozes"));
        (root, library)
    }

    #[test]
    fn gathers_the_segments_of_each_person() {
        let segment = |seconds, voice| Segment {
            seconds,
            voice,
            tone: None,
        };
        let segments = [
            segment(1.0, Some(vec![1.0, 0.0])),
            segment(3.0, Some(vec![1.0, 0.0])),
            segment(2.0, Some(vec![0.0, 1.0])),
            segment(0.1, None),
        ];
        let all = gather(&segments, &[0, 0, 1, 1], |i| vec![i as f32]);
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].seconds, &*all[0].embedding), (4.0, &[1.0, 0.0][..]));
        assert_eq!((&*all[0].sample, &*all[1].sample), (&[1.0][..], &[2.0][..]));
        assert!(gather(&[], &[], |_| Vec::new()).is_empty());
    }

    #[test]
    fn a_voice_heard_twice_is_recognized_and_named() {
        let (_root, library) = library();
        assert!(library.voices().unwrap().is_empty() && library.stamp().is_none());
        let first = [heard("Pessoa 1", 1.0, 0.0), heard("Pessoa 2", 0.0, 1.0)];
        library.record("a", &first, false, USUAL).unwrap();
        assert!(library.voices().unwrap().iter().all(|v| !v.is_recurring()));
        library
            .record("b", &[heard("Pessoa 1", 0.1, 1.0)], false, USUAL)
            .unwrap();
        let voices = library.voices().unwrap();
        assert_eq!(voices.len(), 2);
        let twice = voices.iter().find(|v| v.is_recurring()).unwrap();
        assert_eq!(twice.projects().len(), 2);
        assert_eq!(twice.outdated().count(), 0, "sem nome, nada a trocar");
        let (new, again) = (&voices[0], &twice.appearances[0]);
        assert!(new.appearances[0].is_unknown(new) && again.is_unknown(twice));
        assert!(twice.resembles(again) > new.resembles(again));
        library.settle(again.id).unwrap();
        let settled = &library.voices().unwrap()[1];
        assert!(!settled.appearances[0].is_unknown(settled));
        assert!(library.sample(twice.appearances[0].id).exists());

        assert!(library.name(twice.id, " Pessoa 3").is_err());
        library.name(twice.id, " Ana  Lima ").unwrap();
        let ana = library.voices().unwrap().remove(1);
        assert_eq!(ana.title(), "Ana Lima");
        let pending: Vec<_> = ana.outdated().collect();
        assert_eq!(pending.len(), 2);
        assert!(!pending[0].is_unknown(&ana));
        library.relabel(pending[0].id, "Ana Lima").unwrap();
        library.settle(pending[1].id).unwrap();
        assert_eq!(library.voices().unwrap()[1].outdated().count(), 0);
    }

    #[test]
    fn people_in_one_recording_are_different_voices() {
        let (_root, library) = library();
        library
            .record("a", &[heard("Pessoa 1", 1.0, 0.0)], false, USUAL)
            .unwrap();
        let alike = [heard("Pessoa 1", 1.0, 0.2), heard("Pessoa 2", 1.0, 0.0)];
        library.record("b", &alike, false, USUAL).unwrap();
        let voices = library.voices().unwrap();
        assert_eq!(voices.len(), 2);
        let last = voices[0].appearances.last().unwrap();
        // Fica com a mais parecida das duas.
        assert_eq!(last.label.as_deref(), Some("Pessoa 2"));
    }

    #[test]
    fn redoing_replaces_and_forgetting_erases() {
        let (_root, library) = library();
        library
            .record("a", &[heard("Pessoa 1", 1.0, 0.0)], false, USUAL)
            .unwrap();
        let old = library.voices().unwrap().remove(0);
        library.name(old.id, "Ana").unwrap();
        library
            .record("a", &[heard("Pessoa 2", 1.0, 0.1)], true, USUAL)
            .unwrap();
        let voices = library.voices().unwrap();
        assert_eq!((voices.len(), voices[0].appearances.len()), (1, 1));
        assert_eq!(voices[0].name.as_deref(), Some("Ana"));
        assert!(!library.sample(old.appearances[0].id).exists());

        // Dar um nome que já existe junta as duas vozes, e dá para separar de novo.
        library
            .record("b", &[heard("João", 0.0, 1.0)], false, USUAL)
            .unwrap();
        let other = library.voices().unwrap().remove(1);
        assert_eq!(other.suggested_name(), Some("João"));
        assert_eq!(library.name(other.id, "ana").unwrap(), old.id);
        let joined = library.voices().unwrap();
        assert_eq!((joined.len(), joined[0].appearances.len()), (1, 2));
        library.separate(joined[0].appearances[1].id).unwrap();
        assert_eq!(library.voices().unwrap().len(), 2);

        let sample = library.sample(joined[0].appearances[0].id);
        assert!(sample.exists());
        library.forget(old.id).unwrap();
        assert!(!sample.exists());
        assert_eq!(library.voices().unwrap().len(), 1);
        assert!(library.forget(old.id).is_err());
    }

    #[test]
    fn caution_decides_who_is_the_same() {
        for (how, voices) in [
            (Recognition::Cautious, 2),
            (Recognition::Balanced, 2),
            (Recognition::Bold, 1),
        ] {
            let (_root, library) = library();
            for (project, y) in [("a", 0.0), ("b", 2.0)] {
                // Semelhança de 0,45 entre as duas.
                let heard = [heard("Pessoa 1", 1.0, y)];
                library.record(project, &heard, false, how).unwrap();
            }
            assert_eq!(library.voices().unwrap().len(), voices, "{how:?}");
        }
    }

    #[test]
    fn too_little_speech_is_not_kept() {
        let (_root, library) = library();
        let mut short = heard("Pessoa 1", 1.0, 0.0);
        short.seconds = 1.0;
        library.record("a", &[short], false, USUAL).unwrap();
        assert!(library.voices().unwrap().is_empty());
    }
}
