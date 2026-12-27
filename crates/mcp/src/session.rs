//! O que o app faz pela interface, em chamadas. Uma gravação (ou transcrição refeita) por vez.

use crate::link::{Kind, LEVELS, Live};
use anyhow::{Context, Result, anyhow, bail};
use ars_core::{
    Event, Language, Mode, Setup, Sink,
    audio::{Recording, Reprocessing},
    draft::{Draft, append_background},
    llm::{self, Provider},
    media::Source,
    models::{self, Progress},
    project::{self, Project, Stage},
    settings::Settings,
    speech::Engine,
    voices::{self, Heard},
    youtube::Video,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, channel},
    },
    thread,
    time::{Duration, Instant},
};

const SAVE_EVERY: Duration = Duration::from_secs(5);
/// Limite para terminar de salvar depois que o cliente sai.
const CLOSING: Duration = Duration::from_secs(600);

pub struct Session {
    /// Fixa só nos testes: a pessoa pode trocar a pasta com o servidor aberto.
    root: Option<PathBuf>,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    engine: Option<Arc<Engine>>,
    live_model: Model,
    reviewer: Model,
    speech: Option<Speech>,
    /// Id do projeto sendo lapidado.
    polishing: Option<String>,
    /// Como terminou a última gravação ou transcrição refeita, e a última lapidação.
    last_speech: Option<Outcome>,
    last_polish: Option<Outcome>,
}

type Outcome = Result<String, String>;

#[derive(Default)]
enum Model {
    /// Só carrega quando alguém precisa: ocupa alguns GB.
    #[default]
    Idle,
    Loading(Option<Progress>),
    Ready,
    Failed(String),
}

impl Model {
    fn describe(&self) -> String {
        match self {
            Model::Idle => "ainda não carregado (carrega ao gravar ou refazer)".into(),
            Model::Loading(Some(Progress::Downloading(f))) => format!("baixando, {:.0}%", f * 100.),
            Model::Loading(Some(Progress::Unpacking)) => "descompactando".into(),
            Model::Loading(None) => "carregando".into(),
            Model::Ready => "pronto".into(),
            Model::Failed(error) => format!("falhou: {error}"),
        }
    }
}

struct Speech {
    project: Project,
    setup: Setup,
    job: Job,
    draft: Draft,
    partial: String,
    levels: VecDeque<f32>,
    voices: Vec<Heard>,
    saved: Instant,
    error: Option<String>,
}

enum Job {
    Recording {
        recording: Recording,
        started: Instant,
    },
    /// Microfone fechado, transcrevendo o que falta.
    Finishing,
    /// Áudio salvo sendo transcrito. Nada muda no projeto até terminar bem.
    Redo {
        job: Reprocessing,
        /// Áudio provisório, se for uma importação.
        import: Option<PathBuf>,
        /// Duração do áudio, quando conhecida.
        length: Option<f32>,
        background: String,
        /// Fração já baixada, enquanto o áudio vem da internet.
        fetching: Option<f32>,
        /// Fração do áudio já revisada.
        done: f32,
        cancelled: bool,
    },
}

impl State {
    fn ensure_idle(&self) -> Result<()> {
        match &self.speech {
            None => Ok(()),
            Some(Speech {
                job: Job::Recording { .. },
                ..
            }) => bail!("já há uma gravação em andamento; use `parar` antes"),
            Some(_) => bail!("a transcrição anterior ainda não terminou; acompanhe com `estado`"),
        }
    }

    /// Algo que termina sozinho. Uma gravação só termina com `parar`.
    fn is_working(&self) -> bool {
        let finishing = matches!(&self.speech, Some(s) if !matches!(s.job, Job::Recording { .. }));
        finishing
            || self.polishing.is_some()
            || matches!(self.live_model, Model::Loading(_))
            || matches!(self.reviewer, Model::Loading(_))
    }
}

impl Session {
    pub fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    /// Espera enquanto `busy`, até o limite.
    fn wait_while(&self, limit: Duration, busy: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        self.changed
            .wait_timeout_while(self.lock(), limit, |state| busy(state))
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn root(&self) -> Result<PathBuf> {
        self.root.clone().map_or_else(project::default_root, Ok)
    }

    fn project(&self, id: &str) -> Result<Project> {
        project::find(&self.root()?, id)
            .with_context(|| format!("projeto \"{id}\" não encontrado; veja `listar_projetos`"))
    }

    // --- Projetos ---------------------------------------------------------------------------

    pub fn list(&self) -> Result<String> {
        let projects = project::list(&self.root()?);
        if projects.is_empty() {
            return Ok("Nenhum projeto ainda. Use `gravar` para começar um.".into());
        }
        let lines = projects.iter().map(|p| {
            let stages: Vec<_> = Stage::ALL
                .into_iter()
                .filter(|&s| p.has(s))
                .map(Stage::label)
                .collect();
            let stages = if stages.is_empty() {
                "sem texto".into()
            } else {
                stages.join(", ")
            };
            format!(
                "- id \"{}\": {} ({}) [modo: {}; idioma: {}; {stages}; gravações: {}]",
                p.id(),
                p.title(),
                p.subtitle(),
                p.mode().label(),
                p.setup().language.label(),
                p.audios().len()
            )
        });
        Ok(lines.collect::<Vec<_>>().join("\n"))
    }

    pub fn read(&self, id: &str, stage: Option<Stage>) -> Result<String> {
        let project = self.project(id)?;
        if let Some(stage) = stage {
            let text = project.read(stage)?;
            if text.trim().is_empty() {
                bail!("\"{}\" não tem o texto {}", project.id(), stage.label());
            }
            return Ok(text);
        }
        let mut all = format!(
            "# {}\n\nPasta: {}",
            project.title(),
            project.dir().display()
        );
        for stage in Stage::ALL.into_iter().filter(|&s| project.has(s)) {
            all += &format!("\n\n## {}\n\n{}", stage.label(), project.read(stage)?);
        }
        Ok(all)
    }

    pub fn write(&self, id: &str, stage: Stage, text: &str) -> Result<String> {
        let project = self.project(id)?;
        // Segurar o estado impede que uma gravação comece no meio da escrita.
        let state = self.lock();
        if matches!(&state.speech, Some(s) if s.project.dir() == project.dir()) {
            bail!("este projeto está sendo transcrito; espere terminar para editar");
        }
        project.replace(stage, text)?;
        Ok(format!(
            "Texto salvo em \"{1}\": {0}.",
            stage.label(),
            project.id()
        ))
    }

    pub fn open_folder(&self, id: &str) -> Result<String> {
        let project = self.project(id)?;
        let program = if cfg!(windows) {
            "explorer.exe"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        // Sem herdar o stdio: ele é do protocolo.
        Command::new(program)
            .arg(project.dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("não foi possível abrir a pasta")?;
        Ok(format!("Pasta aberta: {}", project.dir().display()))
    }

    // --- Modelos ----------------------------------------------------------------------------

    /// Carrega em segundo plano o que faltar, tentando de novo o que falhou.
    fn load_models(self: &Arc<Self>) {
        let mut state = self.lock();
        let missing = |model: &Model| matches!(model, Model::Idle | Model::Failed(_));
        let loading = matches!(state.live_model, Model::Loading(_));
        if loading || !(missing(&state.live_model) || missing(&state.reviewer)) {
            return;
        }
        let engine = state.engine.clone();
        if engine.is_none() {
            state.live_model = Model::Loading(None);
        }
        state.reviewer = Model::Loading(None);
        drop(state);

        let session = self.clone();
        thread::spawn(move || {
            let loaded = engine.map_or_else(|| session.load_live(), Ok);
            let engine = match loaded {
                Ok(engine) => engine,
                Err(error) => {
                    return session.update(|state| {
                        state.live_model = Model::Failed(format!("{error:#}"));
                        state.reviewer = Model::Idle;
                    });
                }
            };
            session.update(|state| {
                state.engine = Some(engine.clone());
                state.live_model = Model::Ready;
            });
            let reviewer = models::default_dir()
                .and_then(|dir| {
                    models::ensure_reviewer(&dir, |p| {
                        session.update(|state| state.reviewer = Model::Loading(Some(p)))
                    })
                })
                .and_then(|dir| {
                    session.update(|state| state.reviewer = Model::Loading(None));
                    engine.load_reviewer(&dir)
                });
            session.update(|state| {
                state.reviewer = match reviewer {
                    Ok(()) => Model::Ready,
                    Err(error) => Model::Failed(format!("{error:#}")),
                }
            });
        });
    }

    fn load_live(&self) -> Result<Arc<Engine>> {
        let paths = models::ensure(&models::default_dir()?, |p| {
            self.update(|state| state.live_model = Model::Loading(Some(p)))
        })?;
        self.update(|state| state.live_model = Model::Loading(None));
        Engine::load(&paths).map(Arc::new)
    }

    // --- Fala -------------------------------------------------------------------------------

    pub fn record(
        self: &Arc<Self>,
        id: Option<&str>,
        asked: Asked,
        limit: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        let existing = id.map(|id| self.project(id)).transpose()?;
        self.lock().ensure_idle()?;
        self.load_models();
        let mut state = self.wait_while(limit, |s| matches!(s.live_model, Model::Loading(_)));
        let Some(engine) = state.engine.clone() else {
            bail!(
                "o microfone não foi aberto: modelo de fala {}. Acompanhe com `estado` e chame \
                 `gravar` de novo quando ele estiver pronto",
                state.live_model.describe()
            );
        };
        if cancelled() {
            bail!("cancelado; o microfone não foi aberto");
        }
        state.ensure_idle()?;
        let setup = asked.over(existing.as_ref());
        let project = existing.map_or_else(
            || self.root().and_then(|root| Project::create(&root, setup)),
            Ok,
        )?;
        let base = project.read(Stage::Transcript)?;
        let (sink, events) = events();
        let recording = match Recording::start(project.next_audio(), setup, engine, sink) {
            Ok(recording) => recording,
            Err(error) => {
                project.remove_if_empty();
                return Err(error);
            }
        };
        let answer = format!(
            "Gravando no projeto \"{}\", modo {}, idioma {}. Use `parar` quando terminar.",
            project.id(),
            setup.mode.label(),
            setup.language.label()
        );
        let job = Job::Recording {
            recording,
            started: Instant::now(),
        };
        self.follow(&mut state, project, setup, job, base, events);
        Ok(answer)
    }

    pub fn reprocess(self: &Arc<Self>, id: &str, asked: Asked, limit: Duration) -> Result<String> {
        let deadline = Instant::now() + limit;
        let project = self.project(id)?;
        let audios = project.audios();
        if audios.is_empty() {
            bail!("\"{}\" não tem gravação", project.id());
        }
        self.lock().ensure_idle()?;
        self.load_models();
        // Só com a revisão pronta: sem ela, o resultado poderia ser pior que o atual.
        let mut state = self.wait_while(limit, |s| {
            matches!(s.live_model, Model::Loading(_)) || matches!(s.reviewer, Model::Loading(_))
        });
        let engine = match &state.engine {
            Some(engine) if engine.can_review() => engine.clone(),
            _ => bail!(
                "nada foi refeito: modelo de fala {}; modelo de revisão {}. Acompanhe com \
                 `estado` e tente de novo quando os dois estiverem prontos",
                state.live_model.describe(),
                state.reviewer.describe()
            ),
        };
        state.ensure_idle()?;
        if state.polishing.is_some() {
            bail!("há uma lapidação em andamento; espere ela terminar");
        }
        let setup = asked.over(Some(&project));
        let (sink, events) = events();
        let job = Job::Redo {
            job: Reprocessing::start(audios, setup, engine, sink)?,
            import: None,
            fetching: None,
            length: Some(project.seconds()),
            background: String::new(),
            done: 0.0,
            cancelled: false,
        };
        self.follow(&mut state, project, setup, job, String::new(), events);
        drop(state);
        self.speech_outcome(deadline.saturating_duration_since(Instant::now()))
    }

    /// Transcreve arquivos de áudio ou vídeos do YouTube, num projeto novo ou continuando um existente.
    pub fn import(
        self: &Arc<Self>,
        id: Option<&str>,
        files: &[String],
        asked: Asked,
        limit: Duration,
        cancelled: impl Fn() -> bool,
    ) -> Result<String> {
        let deadline = Instant::now() + limit;
        let existing = id.map(|id| self.project(id)).transpose()?;
        if files.is_empty() {
            bail!("informe ao menos um arquivo");
        }
        let files = files
            .iter()
            .map(|f| source(f))
            .collect::<Result<Vec<_>>>()?;
        self.lock().ensure_idle()?;
        self.load_models();
        let mut state = self.wait_while(limit, |s| {
            matches!(s.live_model, Model::Loading(_)) || matches!(s.reviewer, Model::Loading(_))
        });
        let engine = match &state.engine {
            Some(engine) if !matches!(state.reviewer, Model::Loading(_)) => engine.clone(),
            _ => bail!(
                "nada foi importado: modelo de fala {}; modelo de revisão {}. Acompanhe com \
                 `estado` e tente de novo quando os dois estiverem prontos",
                state.live_model.describe(),
                state.reviewer.describe()
            ),
        };
        if cancelled() {
            bail!("cancelado; nada foi importado");
        }
        state.ensure_idle()?;
        let setup = asked.over(existing.as_ref());
        let project = existing.map_or_else(
            || self.root().and_then(|root| Project::create(&root, setup)),
            Ok,
        )?;
        let base = project.read(Stage::Transcript)?;
        let file = project.import_file();
        let (sink, events) = events();
        let job = match Reprocessing::import(files, &file, setup, engine, sink) {
            Ok(job) => job,
            Err(error) => {
                project.discard_import(&file);
                return Err(error);
            }
        };
        let job = Job::Redo {
            job,
            import: Some(file),
            fetching: None,
            length: None,
            background: String::new(),
            done: 0.0,
            cancelled: false,
        };
        self.follow(&mut state, project, setup, job, base, events);
        drop(state);
        self.speech_outcome(deadline.saturating_duration_since(Instant::now()))
    }

    pub fn stop(&self, limit: Duration) -> Result<String> {
        self.request_stop()?;
        self.speech_outcome(limit)
    }

    /// Alguém pediu para gravar, importar ou refazer, e o modelo de fala ainda está carregando.
    pub fn is_preparing(&self) -> bool {
        matches!(self.lock().live_model, Model::Loading(_))
    }

    /// O que está em andamento, para a janela do app.
    pub fn live(&self) -> Option<Live> {
        let state = self.lock();
        let Some(speech) = &state.speech else {
            return state.polishing.clone().map(|project| Live {
                project,
                kind: Kind::Polishing,
                text: String::new(),
                partial: String::new(),
                levels: Vec::new(),
                seconds: 0,
                done: 0.0,
            });
        };
        let (kind, seconds, done) = match &speech.job {
            Job::Recording { started, .. } => (Kind::Recording, started.elapsed().as_secs(), 0.0),
            Job::Finishing => (Kind::Finishing, 0, 0.0),
            Job::Redo {
                fetching: Some(done),
                ..
            } => (Kind::Fetching, 0, *done),
            Job::Redo {
                import: Some(_),
                done,
                ..
            } => (Kind::Importing, 0, *done),
            Job::Redo { done, .. } => (Kind::Reprocessing, 0, *done),
        };
        Some(Live {
            project: speech.project.id(),
            kind,
            text: speech.draft.text(),
            partial: speech.partial.clone(),
            // Só uma gravação tem volume que faça sentido na tela.
            levels: match kind {
                Kind::Recording => speech.levels.iter().copied().collect(),
                _ => Vec::new(),
            },
            seconds,
            done,
        })
    }

    /// Fecha o microfone, salvando o que foi dito, ou cancela o que estiver sendo refeito.
    pub fn request_stop(&self) -> Result<()> {
        let mut state = self.lock();
        let Some(speech) = &mut state.speech else {
            bail!("não há gravação em andamento");
        };
        match &mut speech.job {
            Job::Redo { job, cancelled, .. } => {
                job.cancel();
                *cancelled = true;
            }
            job => {
                if let Job::Recording { recording, .. } = std::mem::replace(job, Job::Finishing) {
                    recording.stop();
                }
            }
        }
        Ok(())
    }

    fn speech_outcome(&self, limit: Duration) -> Result<String> {
        let state = self.wait_while(limit, |s| s.speech.is_some());
        match (&state.speech, &state.last_speech) {
            (None, Some(outcome)) => outcome.clone().map_err(|e| anyhow!(e)),
            _ => Ok("Ainda transcrevendo. Chame `estado` com `esperar_segundos`.".into()),
        }
    }

    fn follow(
        self: &Arc<Self>,
        state: &mut State,
        project: Project,
        setup: Setup,
        job: Job,
        base: String,
        events: Receiver<Event>,
    ) {
        state.last_speech = None;
        state.speech = Some(Speech {
            project,
            setup,
            job,
            draft: Draft::new(base),
            partial: String::new(),
            levels: VecDeque::new(),
            voices: Vec::new(),
            saved: Instant::now(),
            error: None,
        });
        let session = self.clone();
        thread::spawn(move || {
            let mut seconds = None;
            for event in events {
                if let Event::Done { seconds: total } = event {
                    seconds = Some(total);
                    break;
                }
                if let Some(speech) = &mut session.lock().speech {
                    speech.on_event(event);
                }
            }
            session.update(|state| {
                state.last_speech = state.speech.take().map(|speech| match seconds {
                    Some(seconds) => speech.finish(seconds).map_err(|e| format!("{e:#}")),
                    None => Err("a transcrição foi interrompida; o áudio está salvo".into()),
                });
            });
        });
    }

    // --- LLM --------------------------------------------------------------------------------

    /// Lapida a transcrição original, nunca uma versão já lapidada.
    pub fn polish(
        self: &Arc<Self>,
        id: &str,
        provider: Provider,
        limit: Duration,
    ) -> Result<String> {
        let mut project = self.project(id)?;
        let mut state = self.lock();
        state.ensure_idle()?;
        if state.polishing.is_some() {
            bail!("já há uma lapidação em andamento; acompanhe com `estado`");
        }
        let transcript = project.read(Stage::Transcript)?;
        if transcript.trim().is_empty() {
            bail!("\"{}\" não tem transcrição para lapidar", project.id());
        }
        state.polishing = Some(project.id());
        state.last_polish = None;
        drop(state);

        let session = self.clone();
        thread::spawn(move || {
            let result = llm::polish(provider, project.mode(), &transcript).and_then(|polished| {
                project.replace(Stage::Polished, &polished.text)?;
                if let Some(title) = &polished.title {
                    project.set_title(title)?;
                }
                Ok(format!(
                    "Lapidado em \"{}\".\n\n# {}\n\n{}",
                    project.id(),
                    project.title(),
                    polished.text
                ))
            });
            session.update(|state| {
                state.polishing = None;
                state.last_polish = Some(result.map_err(|e| format!("{e:#}")));
            });
        });

        let state = self.wait_while(limit, |s| s.polishing.is_some());
        match (&state.polishing, &state.last_polish) {
            (None, Some(outcome)) => outcome.clone().map_err(|e| anyhow!(e)),
            _ => Ok("Ainda lapidando. Chame `estado` com `esperar_segundos`.".into()),
        }
    }

    // --- Estado -----------------------------------------------------------------------------

    pub fn status(&self, limit: Duration) -> String {
        let state = self.wait_while(limit, State::is_working);
        let mut lines = Vec::new();
        if let Some(speech) = &state.speech {
            let id = speech.project.id();
            lines.push(match &speech.job {
                Job::Recording { started, .. } => {
                    let s = started.elapsed().as_secs();
                    format!("Gravando em \"{id}\" há {:02}:{:02}.", s / 60, s % 60)
                }
                Job::Finishing => format!("Microfone fechado; revisando o texto de \"{id}\"."),
                Job::Redo {
                    cancelled: true, ..
                } => format!("Cancelando em \"{id}\"."),
                Job::Redo {
                    fetching: Some(done),
                    ..
                } => format!("Baixando áudio para \"{id}\": {:.0}%.", done * 100.),
                Job::Redo {
                    import: Some(_),
                    done,
                    ..
                } => format!("Importando áudio para \"{id}\": {:.0}%.", done * 100.),
                Job::Redo { done, .. } => {
                    format!("Refazendo a transcrição de \"{id}\": {:.0}%.", done * 100.)
                }
            });
            let text = speech.draft.text_with(&speech.partial);
            if !text.is_empty() {
                lines.push(format!("Texto até agora:\n\n{text}\n"));
            }
        }
        if let Some(id) = &state.polishing {
            lines.push(format!("Lapidando \"{id}\"."));
        }
        if lines.is_empty() {
            lines.push("Nada em andamento.".into());
        }
        lines.push(format!("Modelo de fala: {}.", state.live_model.describe()));
        lines.push(format!("Modelo de revisão: {}.", state.reviewer.describe()));
        for (name, outcome) in [
            ("Última transcrição", &state.last_speech),
            ("Última lapidação", &state.last_polish),
        ] {
            match outcome {
                Some(Ok(text)) => lines.push(format!("\n{name}: {text}")),
                Some(Err(error)) => lines.push(format!("\n{name} falhou: {error}")),
                None => {}
            }
        }
        lines.join("\n")
    }

    /// Fecha o microfone e espera o que ainda precisa ser salvo.
    pub fn close(&self) {
        let _ = self.request_stop();
        drop(self.wait_while(CLOSING, |s| s.speech.is_some() || s.polishing.is_some()));
    }
}

/// O que foi pedido numa chamada; o resto vem do projeto.
#[derive(Clone, Copy, Default)]
pub struct Asked {
    pub mode: Option<Mode>,
    pub language: Option<Language>,
}

impl Asked {
    fn over(self, project: Option<&Project>) -> Setup {
        let base = project.map_or_else(
            || Settings::load().unwrap_or_default().setup(),
            Project::setup,
        );
        Setup {
            mode: self.mode.unwrap_or(base.mode),
            language: self.language.unwrap_or(base.language),
        }
    }
}

/// Caminho absoluto como este sistema entende. No Windows, aceita também os do WSL, onde o
/// cliente MCP pode estar rodando.
/// Um link do YouTube ou um arquivo deste computador.
fn source(from: &str) -> Result<Source> {
    match Video::parse(from) {
        Some(video) => Ok(Source::YouTube(video)),
        None if from.trim().starts_with("http") => {
            bail!("\"{from}\" não é o link de um vídeo do YouTube")
        }
        None => local_file(from).map(Source::File),
    }
}

fn local_file(path: &str) -> Result<PathBuf> {
    let local = if cfg!(windows) && path.starts_with('/') {
        let output = Command::new("wsl.exe")
            .args(["-e", "wslpath", "-w", path])
            .stdin(Stdio::null())
            .output()
            .context("não foi possível consultar o WSL")?;
        PathBuf::from(String::from_utf8_lossy(&output.stdout).trim())
    } else {
        PathBuf::from(path)
    };
    if !local.is_absolute() {
        bail!("\"{path}\" não foi encontrado; use o caminho completo do arquivo");
    }
    if !local.is_file() {
        bail!("arquivo não encontrado: {path}");
    }
    Ok(local)
}

fn events() -> (Sink, Receiver<Event>) {
    let (tx, rx) = channel();
    (Arc::new(move |event| drop(tx.send(event))), rx)
}

impl Speech {
    fn save(&mut self, text: &str) {
        if matches!(self.job, Job::Redo { .. }) {
            return;
        }
        self.saved = Instant::now();
        let saved = self.project.write(Stage::Transcript, text);
        self.note(saved);
    }

    /// Guarda o primeiro erro; os seguintes costumam ser consequência dele.
    fn note(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.error.get_or_insert(format!("{error:#}"));
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            // Por aqui, o modo de uma gravação não muda no meio.
            Event::Done { .. } | Event::Restarted => {}
            Event::Voices(voices) => self.voices = voices,
            Event::Level(level) => {
                if self.levels.len() == LEVELS {
                    self.levels.pop_front();
                }
                self.levels.push_back(level);
            }
            Event::Partial(text) => {
                self.partial = text;
                // Um bloco pode durar bastante; não deixa muita fala só na memória.
                if self.saved.elapsed() > SAVE_EVERY {
                    self.save(&self.draft.text_with(&self.partial));
                }
            }
            Event::Final { text, pause } => {
                self.partial.clear();
                self.draft.push(text, pause);
                self.save(&self.draft.text());
            }
            Event::Reviewed { block, text } => {
                self.draft.review(block, text);
                self.save(&self.draft.text());
            }
            Event::Conversation(text) => {
                self.draft.replace_all(text);
                self.save(&self.draft.text());
            }
            Event::Background { text, at } => {
                if let Job::Redo { background, .. } = &mut self.job {
                    append_background(background, &text, at);
                } else {
                    let saved = self.project.read(Stage::Background).and_then(|mut all| {
                        append_background(&mut all, &text, at);
                        self.project.write(Stage::Background, &all)
                    });
                    self.note(saved);
                }
            }
            Event::Processed(seconds) => {
                if let Job::Redo {
                    done,
                    length: Some(length),
                    ..
                } = &mut self.job
                {
                    *done = (seconds / length.max(1.0)).min(1.0);
                }
            }
            Event::Fetching(done) => {
                if let Job::Redo { fetching, .. } = &mut self.job {
                    *fetching = done;
                }
            }
            Event::Length(seconds) => {
                if let Job::Redo { length, .. } = &mut self.job {
                    *length = Some(seconds);
                }
            }
            Event::Error(error) => {
                self.error.get_or_insert(error);
                match &mut self.job {
                    Job::Redo { job, .. } => job.cancel(),
                    job => *job = Job::Finishing, // descarta a captura
                }
            }
        }
    }

    /// Reconhecer vozes é um extra: uma falha aqui não estraga a transcrição.
    fn remember_voices(&mut self, replace: bool) {
        let heard = std::mem::take(&mut self.voices);
        if !heard.is_empty() {
            let _ = voices::remember(&self.project.id(), heard, &self.draft, replace);
        }
    }

    fn finish(mut self, seconds: f32) -> Result<String> {
        let text = self.draft.text();
        let id = self.project.id();
        if let Job::Redo {
            import: Some(file),
            background,
            cancelled,
            ..
        } = &self.job
        {
            if *cancelled || self.error.is_some() {
                self.project.discard_import(file);
                return match &self.error {
                    Some(error) => Err(anyhow!("{error}. Nada foi importado")),
                    None => Ok("Importação cancelada. Nada mudou.".into()),
                };
            }
            self.project
                .commit_import(file, &text, background, seconds)?;
            self.project.set_setup(self.setup)?;
            self.remember_voices(false);
            return Ok(if self.draft.is_silent() {
                format!("Nenhuma fala ouvida. O áudio foi guardado em \"{id}\" mesmo assim.")
            } else {
                format!("Áudio importado para \"{id}\".\n\n{text}")
            });
        }
        if let Job::Redo {
            background,
            cancelled,
            ..
        } = &self.job
        {
            const KEPT: &str = "a transcrição continua como estava";
            if let Some(error) = &self.error {
                bail!("{error}; {KEPT}");
            }
            if *cancelled {
                return Ok(format!("Cancelado em \"{id}\"; {KEPT}."));
            }
            if text.is_empty() {
                return Ok(format!("Nenhuma fala ouvida em \"{id}\"; {KEPT}."));
            }
            self.project.replace(Stage::Transcript, &text)?;
            self.project.replace(Stage::Background, background)?;
            self.project.set_setup(self.setup)?;
            self.remember_voices(true);
            return Ok(format!(
                "Transcrição refeita em \"{id}\". A versão anterior está na pasta do projeto.\n\n{text}"
            ));
        }

        self.remember_voices(false);
        let counted = self.project.add_seconds(seconds);
        self.note(counted);
        let kept = self.project.set_setup(self.setup);
        self.note(kept);
        if !text.is_empty() {
            self.save(&text);
            if !self.project.has_title() {
                let titled = self.project.set_title(&project::title_from(&text));
                self.note(titled);
            }
        }
        if let Some(error) = &self.error {
            bail!("a gravação em \"{id}\" terminou com erro: {error}\n\nTexto obtido:\n\n{text}");
        }
        if self.draft.is_silent() {
            return Ok(format!(
                "Nenhuma fala ouvida em \"{id}\". O áudio foi salvo mesmo assim."
            ));
        }
        Ok(format!("Gravação salva em \"{id}\".\n\n{text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> (tempfile::TempDir, Arc<Session>) {
        let root = tempfile::tempdir().unwrap();
        let session = Arc::new(Session::new(Some(root.path().into())));
        (root, session)
    }

    fn speech(project: &Project, job: Job) -> Speech {
        Speech {
            project: project.clone(),
            setup: Setup {
                mode: Mode::Meeting,
                language: Language::English,
            },
            job,
            draft: Draft::new(project.read(Stage::Transcript).unwrap()),
            partial: String::new(),
            levels: VecDeque::new(),
            voices: Vec::new(),
            saved: Instant::now(),
            error: None,
        }
    }

    #[test]
    fn reads_and_writes_projects() {
        let (root, session) = session();
        assert!(session.list().unwrap().contains("Nenhum projeto"));
        let id = Project::create(root.path(), Mode::Dictation).unwrap().id();
        assert!(session.read(&id, Some(Stage::Transcript)).is_err());
        session.write(&id, Stage::Transcript, "um").unwrap();
        session.write(&id, Stage::Transcript, "dois").unwrap();
        assert_eq!(session.read(&id, Some(Stage::Transcript)).unwrap(), "dois");
        let backup = root.path().join(&id).join("transcricao.anterior.md");
        assert_eq!(std::fs::read_to_string(backup).unwrap(), "um");
        assert!(session.list().unwrap().contains(&id));
        assert!(session.read("../fora", None).is_err());
        assert!(session.stop(Duration::ZERO).is_err());
        assert!(
            session
                .reprocess(&id, Asked::default(), Duration::ZERO)
                .is_err()
        );
    }

    #[test]
    fn a_recording_is_saved_titled_and_protected() {
        let (root, session) = session();
        let project = Project::create(root.path(), Mode::Dictation).unwrap();
        let mut speech = speech(&project, Job::Finishing);
        speech.on_event(Event::Final {
            text: "pinte de azul".into(),
            pause: 0.0,
        });
        speech.on_event(Event::Reviewed {
            block: 0,
            text: "Pinte de azul.".into(),
        });
        assert_eq!(project.read(Stage::Transcript).unwrap(), "Pinte de azul.");

        assert!(session.live().is_none());
        speech.on_event(Event::Partial("e".into()));
        session.lock().speech = Some(speech);
        let id = project.id();
        let live = session.live().unwrap();
        assert_eq!((&live.project, live.kind), (&id, Kind::Finishing));
        assert_eq!((&*live.text, &*live.partial), ("Pinte de azul.", "e"));
        assert!(session.write(&id, Stage::Transcript, "x").is_err());
        assert!(
            session
                .polish(&id, Provider::Claude, Duration::ZERO)
                .is_err()
        );
        assert!(session.status(Duration::ZERO).contains("Pinte de azul."));

        let speech = session.lock().speech.take().unwrap();
        assert!(speech.finish(2.0).unwrap().contains("Pinte de azul."));
        let saved = session.project(&id).unwrap();
        assert_eq!((saved.title(), saved.seconds()), ("Pinte de azul", 2.0));
        assert_eq!(saved.mode(), Mode::Meeting);
        assert_eq!(Asked::default().over(Some(&saved)), saved.setup());
        let dictation = Asked {
            mode: Some(Mode::Dictation),
            language: None,
        };
        let setup = dictation.over(Some(&saved));
        assert_eq!(setup.mode, Mode::Dictation);
        assert_eq!(setup.language, Language::English);
    }

    #[test]
    fn only_existing_absolute_files_are_imported() {
        let (root, session) = session();
        assert!(local_file("audio.mp3").is_err());
        let file = root.path().join("fala.mp3");
        assert!(local_file(file.to_str().unwrap()).is_err());
        std::fs::write(&file, "").unwrap();
        assert_eq!(local_file(file.to_str().unwrap()).unwrap(), file);
        assert!(matches!(
            source("https://youtu.be/AUk90dyOtjs"),
            Ok(Source::YouTube(_))
        ));
        assert!(source("https://exemplo.com/fala.mp3").is_err());
        assert!(
            session
                .import(None, &[], Asked::default(), Duration::ZERO, || false)
                .is_err()
        );
        assert!(session.list().unwrap().contains("Nenhum projeto"));
    }

    #[test]
    fn errors_are_reported_with_the_text() {
        let (root, _) = session();
        let project = Project::create(root.path(), Mode::Dictation).unwrap();
        let mut speech = speech(&project, Job::Finishing);
        speech.on_event(Event::Final {
            text: "Oi.".into(),
            pause: 0.0,
        });
        speech.on_event(Event::Error("microfone sumiu".into()));
        let error = speech.finish(1.0).unwrap_err().to_string();
        assert!(error.contains("microfone sumiu") && error.contains("Oi."));
    }
}
